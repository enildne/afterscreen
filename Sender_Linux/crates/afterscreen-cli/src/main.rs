use afterscreen_discovery as disc;
use afterscreen_protocol::framing::{Frame, MessageType};
use afterscreen_protocol::messages::{encode_json, Bye};
use afterscreen_sender::session::{self, ConnectOptions};
use afterscreen_sender::stream::{self, PathChoice, StreamOptions};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use afterscreen_sender::store::PairingStore;
use std::io::{BufRead, Write};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

static SIGNALLED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) { SIGNALLED.store(true, Ordering::Relaxed); }

/// SIGINT / SIGTERM end a stream cleanly (the receiver gets a Bye) instead of killing the process.
fn install_signal_handlers() {
    unsafe {
        libc::signal(libc::SIGINT, on_signal as *const () as usize);
        libc::signal(libc::SIGTERM, on_signal as *const () as usize);
    }
}

const USAGE: &str = "usage:
  afterscreen discover [seconds]
  afterscreen pair <host> <port> [--code 123456] [--peer <receiver-id>]
  afterscreen probe <host> <port> [--peer <receiver-id>]
  afterscreen stream <host> <port> [--peer <id>] [--connector eDP-1|virtual:2880x1620] [--fps 60] [--path auto|tile|hybrid] [--gpu on|off] [--record file] [--input hotkey|hotkey-only [--input-only] [--input-reverse-scroll on|off (default on)]] [--remote-input on] [--brightness on] [--brightness-file f] [--sound on] [--sound-file f] [--language korean|english|off] [--seconds N]   (Enter stops)
  afterscreen pairs
  afterscreen replay <recording> [--png-every N] [--out dir]   (composite a --record file like the receiver; checks the protocol rules)
  afterscreen run [--name receiver | --id receiver-id] [--addr ip] [--connector eDP-1|virtual:2880x1620] [--fps 60] [--path auto|tile|hybrid] [--gpu on|off] [--sound on] [--brightness on] [--language korean|english|off]
      finds a receiver, connects, streams, and reconnects when the link drops (Enter or Ctrl-C ends it)
  afterscreen tray [--open]
      tray icon: starts the web page's server when none runs, shows state, start/stop, opens the page (a second one just opens the page)
  afterscreen ui [--port N]
      local web page (127.0.0.1, behind a token kept in the config folder): receivers, connect, statistics, pairing code, settings
  afterscreen vq-encode [--qp N | --mbps N] [--frames N] [--step PX]   (video quality test on a real screen frame)
  afterscreen vq-compare [W H]   (after ffmpeg decoded out/vq.h265 to out/vq.p010)
  afterscreen gpu-diff-test [connector] [seconds]   (GPU change detection against the CPU one, on live frames)
  afterscreen gpu-bench   (GPU copy and diff speed by memory type, no capture)
  afterscreen gpu-test [connector]   (import the capture DMA-BUF into Vulkan and check it against the CPU copy)
  afterscreen bench-hybrid [connector] [seconds]   (where the CPU goes, no network; try Meta-0 for the virtual monitor)
  afterscreen vaapi-info   (Intel VA-API encode capabilities)
  afterscreen cursor-test [connector] [seconds]   (print cursor updates; move the mouse)
  afterscreen bench-live [connector] [seconds] [bc7|bc1] [lz4]   (encode live frames, no network; play a video meanwhile)
  afterscreen bench-tiles [connector]   (full-frame encode speed on a live capture)
  afterscreen capture [connector] [seconds]   (writes out/frame.ppm)";

fn main() {
    // Name the worker threads so the CPU breakdown can tell them apart.
    let _ = rayon::ThreadPoolBuilder::new().thread_name(|i| format!("as-rayon-{i}")).build_global();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("discover") => discover(args.get(1).and_then(|s| s.parse().ok()).unwrap_or(4)),
        Some("pair") => connect(&args[1..], Mode::Pair),
        Some("probe") => connect(&args[1..], Mode::Probe),
        Some("stream") => connect(&args[1..], Mode::Stream),
        Some("pairs") => pairs(),
        Some("run") => auto(&args[1..]),
        Some("ui") => ui(&args[1..]),
        Some("tray") => afterscreen_tray::run(args.iter().any(|a| a == "--open")),
        Some("replay") => replay(&args[1..]),
        Some("gpu-test") => gpu_test(&args[1..]),
        Some("gpu-bench") => gpu_bench(),
        Some("gpu-diff-test") => gpu_diff_test(&args[1..]),
        Some("bench-hybrid") => bench_hybrid(&args[1..]),
        Some("vaapi-info") => vaapi_info(),
        Some("vq-encode") => vq_encode(&args[1..]),
        Some("vq-compare") => vq_compare(&args[1..]),
        Some("cursor-test") => cursor_test(&args[1..]),
        Some("bench-live") => bench_live(&args[1..]),
        Some("bench-tiles") => bench_tiles(&args[1..]),
        Some("capture") => capture(&args[1..]),
        _ => Err(USAGE.to_string()),
    };
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn discover(secs: u64) -> Result<(), String> {
    let found = disc::browse(Duration::from_secs(secs))?;
    if found.is_empty() {
        println!("no receivers found");
    }
    for r in found {
        println!("{}  host={} port={} id={} model={} panel={}", r.name, r.host, r.port,
            r.id.as_deref().unwrap_or("-"), r.model.as_deref().unwrap_or("-"), r.panel.as_deref().unwrap_or("-"));
        for a in &r.addrs {
            println!("    {a}");
        }
    }
    Ok(())
}

fn pairs() -> Result<(), String> {
    let store = PairingStore::open(PairingStore::default_dir()).map_err(|e| e.to_string())?;
    for (id, name) in store.pairs() {
        println!("{name}  {id}");
    }
    Ok(())
}

/// `--input off|hotkey|hotkey-only`, `--input-hotkey alt+z`, `--input-reverse-scroll on|off` (default on): keyboard and mouse
/// sharing; `--input-file F` lets a front end change them while streaming (one line, `mode side hotkey [reverse]`).
/// The edge mode needs the pointer's position, which a Wayland client is never given, so it is not offered here, and
/// the side (which only an edge mode uses) is always `right`.
/// `--remote-input on` (or `AFTERSCREEN_REMOTE_INPUT=1`) advertises Hello.remoteInput and plays
/// Receiver→Sender inputEvent on this PC (alone, or with sharing). `--remote-input-file F` (`on`/`off`) lets a front
/// end stop it at once while streaming.
fn remote_input_on(args: &[String]) -> bool {
    matches!(flag(args, "--remote-input").as_deref(), Some("on") | Some("1") | Some("true"))
        || std::env::var_os("AFTERSCREEN_REMOTE_INPUT").as_deref() == Some(std::ffi::OsStr::new("1"))
}

fn input_hook(args: &[String]) -> Result<Option<stream::InputHook>, String> {
    use afterscreen_input::{InputSettings, RemoteInputPlayer};
    let file: Option<std::path::PathBuf> = flag(args, "--input-file").map(Into::into);
    let mode = flag(args, "--input");
    let accept_remote = remote_input_on(args);
    if mode.is_none() && file.is_none() && !accept_remote {
        return Ok(None);
    }
    let mut settings = InputSettings::parse(mode.as_deref().unwrap_or("off"), "right", flag(args, "--input-hotkey").as_deref())?;
    // On unless asked otherwise: the Windows sender sends the same signs by default
    settings.reverse_scroll = !matches!(flag(args, "--input-reverse-scroll").as_deref(), Some("off"));
    let start: stream::CaptureStarter = std::sync::Arc::new(|session| {
        afterscreen_evdev::start(session).map(|c| Box::new(c) as Box<dyn std::any::Any + Send>)
    });
    let remote = accept_remote.then(|| {
        std::sync::Arc::new(|| {
            afterscreen_evdev::RemoteInputInjector::create()
                .map(|i| Box::new(i) as Box<dyn RemoteInputPlayer>)
        }) as stream::RemotePlayerStarter
    });
    Ok(Some(stream::InputHook {
        settings,
        platform: std::sync::Arc::new(afterscreen_evdev::EvdevPlatform),
        start,
        file,
        accept_remote,
        remote,
        remote_file: flag(args, "--remote-input-file").map(Into::into),
    }))
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

#[derive(PartialEq, Clone, Copy)]
enum Mode { Pair, Probe, Stream }

/// Stop flag set by Enter, SIGINT or SIGTERM (one set of watchers for the whole run).
fn make_stop() -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    install_signal_handlers();
    let s3 = stop.clone();
    std::thread::spawn(move || loop {
        if SIGNALLED.load(Ordering::Relaxed) { s3.store(true, Ordering::Relaxed); break; }
        std::thread::sleep(Duration::from_millis(100));
    });
    // A front end (tray, web page) keeps stdin for pairing codes, so a line there must not stop us.
    if std::env::var_os("AFTERSCREEN_NO_STDIN_STOP").is_some() { return stop; }
    let s2 = stop.clone();
    std::thread::spawn(move || {
        // Only a real line stops it; a closed stdin (run from a script) does not.
        let mut l = String::new();
        if matches!(std::io::stdin().lock().read_line(&mut l), Ok(n) if n > 0) {
            s2.store(true, Ordering::Relaxed);
        }
    });
    stop
}

fn connect(args: &[String], mode: Mode) -> Result<(), String> {
    let host: IpAddr = args.first().ok_or(USAGE)?.parse().map_err(|e| format!("host: {e}"))?;
    let port: u16 = args.get(1).ok_or(USAGE)?.parse().map_err(|e| format!("port: {e}"))?;
    let stop = if mode == Mode::Stream { make_stop() } else { Arc::new(AtomicBool::new(false)) };
    session_once(host, port, flag(args, "--peer"), args, mode, stop).map(|_| ())
}

/// One session: connect, authenticate, measure the link, stream. Returns why the stream ended.
fn session_once(host: IpAddr, port: u16, peer: Option<String>, args: &[String], mode: Mode, stop: Arc<AtomicBool>) -> Result<String, String> {
    let mut code = flag(args, "--code");
    let store = PairingStore::open(PairingStore::default_dir()).map_err(|e| e.to_string())?;
    let sender_id = store.sender_id().map_err(|e| e.to_string())?;
    let mut opts = ConnectOptions::new(SocketAddr::new(host, port));
    opts.link_hint_peer_id = peer.as_deref();
    opts.remote_input = remote_input_on(args);
    let mut a = session::connect(&opts, &store, &sender_id, |req| {
        eprintln!("{} asks for a pairing code{}", req.receiver.name,
            if req.wrong_so_far > 0 { " (wrong code, try again)" } else { "" });
        if let Some(c) = code.take() {
            return Some(c);
        }
        eprint!("code: ");
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line).ok()?;
        let line = line.trim().to_string();
        (!line.is_empty()).then_some(line)
    }).map_err(|e| e.to_string())?;
    let w = &a.welcome;
    println!("admitted by {} ({} {}), id={}", w.name, w.marketing_name, w.os_version, w.receiver_id.as_deref().unwrap_or("-"));
    println!("panel {}x{} px, {}x{} pt, refresh {:?} Hz, hevc={} main10={} h264={} bc7={} audio={}",
        w.panel_pixels.width, w.panel_pixels.height, w.panel_points.width, w.panel_points.height,
        w.refresh_hz, w.hevc_decode, w.hevc_main10_decode, w.h264_decode, w.bc7, w.audio_playback);
    println!("gpus: {:?}  app: {:?}", w.gpu_names, w.app_version);
    let mut gbps = 1.0;
    if mode != Mode::Pair {
        let p = session::probe(&mut a).map_err(|e| e.to_string())?;
        gbps = p.gbps();
        println!("probe: {} bytes in {:.3} s = {:.3} Gbps", p.bytes, p.seconds, gbps);
        if let Some(s) = a.conn.tcp_stats() {
            println!("tcp: rtt {:.2} ms, retransmits {}", s.rtt_us as f64 / 1000.0, s.retrans_total);
        }
    }
    if mode == Mode::Stream {
        let path = match flag(args, "--path").as_deref() {
            None | Some("auto") => PathChoice::Auto,
            Some("tile") => PathChoice::Tile,
            Some("hybrid") => PathChoice::Hybrid,
            Some(o) => return Err(format!("--path auto|tile|hybrid, not {o}")),
        };
        let gpu = !matches!(flag(args, "--gpu").as_deref(), Some("off"));
        let language = match flag(args, "--language") {
            Some(v) => stream::language_value(&v)?,
            None => Some("korean"),
        };
        let opts = StreamOptions {
            input: input_hook(args)?,
            path,
            language,
            brightness: matches!(flag(args, "--brightness").as_deref(), Some("on")),
            brightness_file: flag(args, "--brightness-file").map(Into::into),
            sound: matches!(flag(args, "--sound").as_deref(), Some("on")),
            sound_file: flag(args, "--sound-file").map(Into::into),
            record: flag(args, "--record"),
            gpu,
            connector: flag(args, "--connector").unwrap_or_else(|| "eDP-1".into()),
            fps: flag(args, "--fps").and_then(|s| s.parse().ok()).unwrap_or(60.0),
            duration: flag(args, "--seconds").and_then(|s| s.parse::<f64>().ok()).map(Duration::from_secs_f64),
            capacity_gbps: gbps,
            verbose: true,
        };
        let sum = if args.iter().any(|x| x == "--input-only") {
            stream::input_only(a, &opts, stop)?
        } else {
            stream::stream(a, &opts, stop).map_err(|e| e.to_string())?
        };
        println!("stream ended ({}): {} frames sent, {} gated, {:.1} MB", sum.ended_by, sum.frames_sent, sum.frames_gated, sum.bytes_sent as f64 / 1e6);
        return Ok(sum.ended_by);
    }
    a.conn.send(&Frame::new(MessageType::Bye, encode_json(&Bye { reason: "cli done".into(), ..Default::default() })));
    a.conn.close_after_flush("done");
    Ok(String::new())
}

fn capture(args: &[String]) -> Result<(), String> {
    use afterscreen_capture::mutter::{CursorMode, MonitorCapture};
    use afterscreen_tiles::{Compression, Frame, TileEncoder};
    use afterscreen_capture::mutter::Target;
    let connector = args.first().map(String::as_str).unwrap_or("eDP-1");
    let secs: f64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(5.0);
    let target = Target::parse(connector)?;
    let cap = MonitorCapture::start_target(target, 60, CursorMode::Embedded).map_err(|e| e.to_string())?;
    println!("capturing {connector} (pipewire node {})", cap.node_id);
    let t0 = std::time::Instant::now();
    let (mut n, mut skipped, mut saved) = (0u64, 0u64, false);
    let mut enc = TileEncoder::new();
    let (mut enc_ms, mut dirty, mut wire) = (0.0f64, 0usize, 0usize);
    while t0.elapsed().as_secs_f64() < secs {
        let f = cap.next_frame(Duration::from_secs(3)).map_err(|e| e.to_string())?;
        if n == 0 {
            println!("first frame {}x{} stride {} {:?}", f.width, f.height, f.stride, f.format);
        }
        n += 1;
        skipped += f.skipped;
        let fr = Frame::new(&f.data, f.width, f.height, f.stride);
        let t = std::time::Instant::now();
        enc.probe(&fr);
        if let Some(e) = enc.encode(&fr, n as u32, Compression::None) {
            dirty += e.dirty_tiles;
            wire += e.wire_bytes;
        }
        enc_ms += t.elapsed().as_secs_f64() * 1000.0;
        if !saved {
            saved = true;
            std::fs::create_dir_all("out").map_err(|e| e.to_string())?;
            let mut ppm = format!("P6\n{} {}\n255\n", f.width, f.height).into_bytes();
            for y in 0..f.height {
                for px in f.data[y * f.stride..y * f.stride + f.width * 4].chunks_exact(4) {
                    ppm.extend_from_slice(&[px[2], px[1], px[0]]);
                }
            }
            std::fs::write("out/frame.ppm", ppm).map_err(|e| e.to_string())?;
        }
    }
    let el = t0.elapsed().as_secs_f64();
    println!("{n} frames in {el:.2} s = {:.1} fps (dropped by mailbox: {skipped}); probe+encode {:.1} ms/frame, {} dirty tiles, {:.1} MB BC7",
        n as f64 / el, enc_ms / n.max(1) as f64, dirty, wire as f64 / 1e6);
    Ok(())
}

fn bench_tiles(args: &[String]) -> Result<(), String> {
    use afterscreen_capture::mutter::{CursorMode, MonitorCapture};
    use afterscreen_protocol::tile_frame::TileGeometry;
    use afterscreen_tiles::{encode_marks, Compression, Frame};
    let connector = args.first().map(String::as_str).unwrap_or("eDP-1");
    let cap = MonitorCapture::start(connector, CursorMode::Embedded).map_err(|e| e.to_string())?;
    let f = cap.next_frame(Duration::from_secs(3)).map_err(|e| e.to_string())?;
    let fr = Frame::new(&f.data, f.width, f.height, f.stride);
    let g = TileGeometry::new(f.width as i32, f.height as i32);
    println!("{}x{} = {} tiles, {} threads", f.width, f.height, g.tile_count(), std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1));
    for (name, mark, comp) in [("BC7 stored", 1u8, Compression::None), ("BC7 + LZ4", 1, Compression::All),
                               ("BC1 stored", 2, Compression::None), ("BC1 + LZ4", 2, Compression::All)] {
        let marks = vec![mark; g.tile_count()];
        let _ = encode_marks(&fr, &g, 0, &marks, comp); // warm up
        let n = 20;
        let t = std::time::Instant::now();
        let mut last = None;
        for i in 0..n { last = encode_marks(&fr, &g, i, &marks, comp); }
        let ms = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
        let e = last.unwrap();
        println!("{name:11} {ms:6.1} ms/frame ({:5.1} fps)  raw {:.2} MB  wire {:.2} MB  = {:.2} Gbps at 60 fps",
            1000.0 / ms, e.raw_bytes as f64 / 1e6, e.wire_bytes as f64 / 1e6, e.wire_bytes as f64 * 8.0 * 60.0 / 1e9);
    }
    Ok(())
}

fn bench_live(args: &[String]) -> Result<(), String> {
    use afterscreen_capture::mutter::{CursorMode, MonitorCapture};
    use afterscreen_tiles::{Compression, Frame, Motion, TileEncoder};
    let connector = args.first().map(String::as_str).unwrap_or("eDP-1");
    let secs: f64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(10.0);
    let bc1 = args.iter().any(|a| a == "bc1");
    let comp = if args.iter().any(|a| a == "lz4") { Compression::All } else { Compression::None };
    let cap = MonitorCapture::start(connector, CursorMode::Embedded).map_err(|e| e.to_string())?;
    let mut enc = TileEncoder::new();
    enc.motion = if bc1 { Motion::Bc1 } else { Motion::Bc7 };
    let (mut n, mut frames, mut dirty, mut tot) = (0u64, 0u64, 0usize, 0usize);
    let (mut probe, mut blocks, mut pack, mut wire, mut raw) = (0.0, 0.0, 0.0, 0usize, 0usize);
    let t0 = std::time::Instant::now();
    while t0.elapsed().as_secs_f64() < secs {
        let f = match cap.next_frame(Duration::from_millis(500)) { Ok(f) => f, Err(_) => continue };
        let fr = Frame::new(&f.data, f.width, f.height, f.stride);
        n += 1;
        enc.probe(&fr);
        probe += enc.last_probe_ms;
        if let Some(e) = enc.encode(&fr, n as u32, comp) {
            frames += 1; dirty += e.dirty_tiles; tot += e.total_tiles;
            blocks += e.blocks_ms; pack += e.pack_ms; wire += e.wire_bytes; raw += e.raw_bytes;
        }
    }
    let m = |v: f64, k: u64| v / k.max(1) as f64;
    println!("{} {} : {n} captured, {frames} with changes; dirty {:.1}% of tiles", if bc1 { "BC1" } else { "BC7" },
        if comp == Compression::All { "+LZ4" } else { "stored" }, dirty as f64 * 100.0 / tot.max(1) as f64);
    println!("per frame: probe {:.2} ms (all captured), blocks {:.2} ms, pack {:.2} ms (changed frames)", m(probe, n), m(blocks, frames), m(pack, frames));
    println!("data per changed frame: raw {:.2} MB -> wire {:.2} MB", raw as f64 / frames.max(1) as f64 / 1e6, wire as f64 / frames.max(1) as f64 / 1e6);
    Ok(())
}

fn cursor_test(args: &[String]) -> Result<(), String> {
    use afterscreen_capture::mutter::{CursorMode, MonitorCapture};
    let connector = args.first().map(String::as_str).unwrap_or("eDP-1");
    let secs: f64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(8.0);
    let cap = MonitorCapture::start(connector, CursorMode::Metadata).map_err(|e| e.to_string())?;
    let t0 = std::time::Instant::now();
    let (mut n, mut shapes, mut frames) = (0u64, 0u64, 0u64);
    let (mut minx, mut maxx) = (f32::MAX, f32::MIN);
    while t0.elapsed().as_secs_f64() < secs {
        while let Ok(_f) = cap.mailbox.take(Duration::from_millis(0)) { frames += 1; }
        if let Some(u) = cap.cursor.wait(Duration::from_millis(50)) {
            n += 1;
            minx = minx.min(u.x); maxx = maxx.max(u.x);
            if let Some(b) = u.bitmap {
                shapes += 1;
                println!("shape {}x{} hot ({},{}) first-pixel rgba {:?}", b.width, b.height, b.hot_x, b.hot_y, &b.rgba[..4]);
            }
            if n % 40 == 1 { println!("pos ({:.0},{:.0}) visible={}", u.x, u.y, u.visible); }
        }
    }
    println!("{n} cursor updates in {secs:.0} s ({:.0}/s, coalesced), {shapes} shapes, x range {minx:.0}..{maxx:.0}, {frames} video frames", n as f64 / secs);
    Ok(())
}

fn vaapi_info() -> Result<(), String> {
    let dev = afterscreen_vaapi::Device::open_intel().map_err(|e| e.to_string())?;
    let c = dev.capabilities().map_err(|e| e.to_string())?;
    println!("driver: {}", c.vendor);
    for (p, e) in &c.encode { println!("  encode {p} / {e}"); }
    println!("HEVC Main10 rate control: {:?}", c.hevc_main10_rate_control);
    println!("HEVC Main10 packed headers the driver accepts: {:?}", c.hevc_main10_packed_headers);
    println!("HEVC Main10 max picture: {:?}", c.hevc_main10_max_size);
    println!("VPP context creatable: {}", c.vpp_bgrx_to_p010);
    Ok(())
}

/// Capture one real screen frame, make a "scroll" of it (shifted a few rows per frame), encode it with the
/// GPU HEVC encoder, and save the stream and the source pictures for `vq-compare`.
fn vq_encode(args: &[String]) -> Result<(), String> {
    use afterscreen_capture::mutter::{CursorMode, MonitorCapture};
    use afterscreen_vaapi::{Device, EncoderConfig, HevcEncoder};
    let qp: Option<u32> = flag(args, "--qp").and_then(|s| s.parse().ok());
    let mbps: u32 = flag(args, "--mbps").and_then(|s| s.parse().ok()).unwrap_or(200);
    let frames: usize = flag(args, "--frames").and_then(|s| s.parse().ok()).unwrap_or(20);
    let step: usize = flag(args, "--step").and_then(|s| s.parse().ok()).unwrap_or(9);
    let connector = flag(args, "--connector").unwrap_or_else(|| "eDP-1".into());
    let cap = MonitorCapture::start_target(afterscreen_capture::mutter::Target::parse(&connector)?, 60, CursorMode::Hidden).map_err(|e| e.to_string())?;
    let f = cap.next_frame(Duration::from_secs(5)).map_err(|e| e.to_string())?;
    drop(cap);
    let (w, h) = (f.width, f.height);
    if args.iter().any(|a| a == "--zerocopy") {
        // One picture, encoded straight from its DMA-BUF; compared with the CPU copy of the same capture.
        let d = f.dma.as_ref().ok_or("this capture has no DMA-BUF")?;
        let dev = std::sync::Arc::new(Device::open_intel().map_err(|e| e.to_string())?);
        let mut enc = HevcEncoder::new(dev, EncoderConfig { width: w as u32, height: h as u32, fps: 60, bitrate_bps: 0, qp: qp.or(Some(18)), ten_bit: true })
            .map_err(|e| e.to_string())?;
        let e = enc.encode_dmabuf(&afterscreen_vaapi::DmaBufDesc {
            fd: std::os::fd::AsRawFd::as_raw_fd(&d.fd), id: d.id, width: w as u32, height: h as u32,
            stride: d.stride, offset: d.offset, size: d.size, modifier: d.modifier }, false).map_err(|e| e.to_string())?;
        let mut base = Vec::with_capacity(w * h * 4);
        for y in 0..h { base.extend_from_slice(&f.data[y * f.stride..y * f.stride + w * 4]); }
        std::fs::create_dir_all("out").map_err(|e| e.to_string())?;
        std::fs::write("out/vq.h265", &e.annexb).map_err(|e| e.to_string())?;
        std::fs::write("out/vq_src.bgra", &base).map_err(|e| e.to_string())?;
        println!("{w}x{h}, 1 frame via DMA-BUF import, {} bytes", e.annexb.len());
        println!("decode:  ffmpeg -y -loglevel error -i out/vq.h265 -f rawvideo -pix_fmt p010le out/vq.p010   then: afterscreen vq-compare {w} {h}");
        return Ok(());
    }
    // Pack the frame (drop the stride padding).
    let mut base = Vec::with_capacity(w * h * 4);
    for y in 0..h { base.extend_from_slice(&f.data[y * f.stride..y * f.stride + w * 4]); }
    let dev = std::sync::Arc::new(Device::open_intel().map_err(|e| e.to_string())?);
    let mut enc = HevcEncoder::new(dev, EncoderConfig { width: w as u32, height: h as u32, fps: 60, bitrate_bps: mbps * 1_000_000, qp, ten_bit: true })
        .map_err(|e| e.to_string())?;
    std::fs::create_dir_all("out").map_err(|e| e.to_string())?;
    let (mut stream, mut src_all) = (Vec::new(), Vec::new());
    let (mut bytes, mut ms) = (0usize, 0.0f64);
    for i in 0..frames {
        // Scroll: rows move up by `step` per frame (the picture wraps), so P frames have real motion.
        let shift = (i * step) % h;
        let mut pic = Vec::with_capacity(base.len());
        for y in 0..h { let sy = (y + shift) % h; pic.extend_from_slice(&base[sy * w * 4..(sy + 1) * w * 4]); }
        let t = std::time::Instant::now();
        let e = enc.encode(&pic, w * 4, false).map_err(|e| e.to_string())?;
        ms += t.elapsed().as_secs_f64() * 1000.0;
        bytes += e.annexb.len();
        stream.extend_from_slice(&e.annexb);
        src_all.extend_from_slice(&pic);
    }
    std::fs::write("out/vq.h265", &stream).map_err(|e| e.to_string())?;
    std::fs::write("out/vq_src.bgra", &src_all).map_err(|e| e.to_string())?;
    println!("{w}x{h}, {frames} frames, {} : {:.1} Mbit/s at 60 fps, {:.1} ms/frame",
        qp.map(|q| format!("CQP {q}")).unwrap_or_else(|| format!("CBR {mbps} Mbit/s")),
        bytes as f64 * 8.0 * 60.0 / frames as f64 / 1e6, ms / frames as f64);
    println!("decode:  ffmpeg -y -loglevel error -i out/vq.h265 -f rawvideo -pix_fmt p010le out/vq.p010   then: afterscreen vq-compare {w} {h}");
    Ok(())
}

/// Compare the decoded stream with the source the way the receiver would show it.
fn vq_compare(args: &[String]) -> Result<(), String> {
    let w: usize = args.first().and_then(|s| s.parse().ok()).ok_or("W H")?;
    let h: usize = args.get(1).and_then(|s| s.parse().ok()).ok_or("W H")?;
    let dec = std::fs::read("out/vq.p010").map_err(|e| format!("out/vq.p010: {e}"))?;
    let src = std::fs::read("out/vq_src.bgra").map_err(|e| format!("out/vq_src.bgra: {e}"))?;
    let (fs_dec, fs_src) = (w * h * 3, w * h * 4);
    let n = (dec.len() / fs_dec).min(src.len() / fs_src);
    let rd = |f: &[u8], i: usize| u16::from_le_bytes([f[i * 2], f[i * 2 + 1]]) >> 6;
    // Receiver, 10 bit video range, BT.709.
    let rgb = |y: u16, cb: u16, cr: u16| -> [i32; 3] {
        let yn = (y as f64 - 64.0) / 876.0;
        let (u, v) = ((cb as f64 - 512.0) / 896.0, (cr as f64 - 512.0) / 896.0);
        let c = |x: f64| (x.clamp(0.0, 1.0) * 255.0).round() as i32;
        [c(yn + 1.5748 * v), c(yn - 0.1873 * u - 0.4681 * v), c(yn + 1.8556 * u)]
    };
    println!("{n} frames; per frame: worst error, pixels off by >8, light greys (225..252) pulled to >=253, tiles with a >8 step against a neighbour");
    for k in 0..n {
        let (d, s) = (&dec[k * fs_dec..(k + 1) * fs_dec], &src[k * fs_src..(k + 1) * fs_src]);
        let (mut worst, mut off8, mut greys, mut grey_lost) = (0i32, 0usize, 0usize, 0usize);
        let tiles_x = w.div_ceil(64);
        let mut tile_err = vec![0f64; tiles_x * h.div_ceil(64)];
        let mut tile_n = vec![0f64; tile_err.len()];
        for y in 0..h {
            for x in 0..w {
                let yy = rd(d, y * w + x);
                let uv = (w * h) + ((y / 2) * (w / 2) + x / 2) * 2;
                let (cb, cr) = (rd(d, uv), rd(d, uv + 1));
                let o = rgb(yy, cb, cr);
                let i = (y * w + x) * 4;
                let sv = [s[i + 2] as i32, s[i + 1] as i32, s[i] as i32];
                let e = (0..3).map(|c| (o[c] - sv[c]).abs()).max().unwrap();
                worst = worst.max(e);
                if e > 8 { off8 += 1; }
                if sv[0] == sv[1] && sv[1] == sv[2] && (225..=252).contains(&sv[0]) {
                    greys += 1;
                    if o[0] >= 253 && o[1] >= 253 && o[2] >= 253 { grey_lost += 1; }
                }
                let t = (y / 64) * tiles_x + x / 64;
                tile_err[t] += (0..3).map(|c| (o[c] - sv[c]) as f64).sum::<f64>() / 3.0;
                tile_n[t] += 1.0;
            }
        }
        // Mean signed error per tile: neighbouring tiles that differ show up as boxes.
        let mean: Vec<f64> = tile_err.iter().zip(&tile_n).map(|(e, n)| e / n).collect();
        let ty = h.div_ceil(64);
        let mut boxes = 0;
        for r in 0..ty { for c in 0..tiles_x {
            let m = mean[r * tiles_x + c];
            if c + 1 < tiles_x && (m - mean[r * tiles_x + c + 1]).abs() > 3.0 { boxes += 1; }
            if r + 1 < ty && (m - mean[(r + 1) * tiles_x + c]).abs() > 3.0 { boxes += 1; }
        } }
        println!("  frame {k:2}: worst {worst:3}, off>8 {:5.2}%, greys lost {grey_lost}/{greys}, tile boundaries with a >3 level mean step: {boxes}",
            off8 as f64 * 100.0 / (w * h) as f64);
    }
    Ok(())
}

fn bench_hybrid(args: &[String]) -> Result<(), String> {
    use afterscreen_capture::mutter::{CursorMode, MonitorCapture, Target, COPY_COUNT, COPY_NANOS};
    use afterscreen_sender::metrics::ThreadCpu;
    use afterscreen_tiles::{Compression, Frame, Policy, TileEncoder};
    use afterscreen_vaapi::{Device, EncoderConfig, HevcEncoder};
    use std::sync::atomic::Ordering::Relaxed;
    let connector = args.first().map(String::as_str).unwrap_or("eDP-1");
    let secs: f64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(10.0);
    let cap = MonitorCapture::start_target(Target::parse(connector)?, 60, CursorMode::Hidden).map_err(|e| e.to_string())?;
    let first = cap.next_frame(Duration::from_secs(5)).map_err(|e| e.to_string())?;
    let (w, h) = (first.width, first.height);
    let dev = std::sync::Arc::new(Device::open_intel().map_err(|e| e.to_string())?);
    let mut venc = HevcEncoder::new(dev, EncoderConfig { width: w as u32, height: h as u32, fps: 60, bitrate_bps: 0, qp: Some(20), ten_bit: true }).map_err(|e| e.to_string())?;
    let mut enc = TileEncoder::new();
    let policy = Policy { congested: false, bc7_motion_limit: 0, settle_limit: 478 };
    let mut tc = ThreadCpu::new();
    let started = std::time::Instant::now();
    let (mut frames, mut moved, mut probe_ms, mut tiles_ms, mut video_ms) = (0u64, 0u64, 0.0f64, 0.0f64, 0.0f64);
    let (c0, n0) = (COPY_COUNT.load(Relaxed), COPY_NANOS.load(Relaxed));
    let mut pending = Some(first);
    let mut last = std::time::Instant::now() - Duration::from_millis(20);
    while started.elapsed().as_secs_f64() < secs {
        let since = last.elapsed();
        if pending.is_none() && since < Duration::from_micros(16_000) { std::thread::sleep(Duration::from_micros(16_000) - since); }
        last = std::time::Instant::now();
        let f = match pending.take() { Some(f) => f, None => match cap.next_frame(Duration::from_millis(100)) { Ok(f) => f, Err(_) => continue } };
        frames += 1;
        let pic = Frame::new(&f.data, f.width, f.height, f.stride);
        let t = std::time::Instant::now();
        let r = enc.encode_adaptive_nocommit(&pic, frames as u32, started.elapsed().as_secs_f64(), policy, Compression::None, true);
        let el = t.elapsed().as_secs_f64() * 1000.0;
        probe_ms += enc.last_probe_ms;
        tiles_ms += el - enc.last_probe_ms;
        if r.moving > 0 {
            let t = std::time::Instant::now();
            let zero = std::env::var_os("AFTERSCREEN_NO_ZEROCOPY").is_none();
            match f.dma.as_ref().filter(|_| zero) {
                Some(d) => { venc.encode_dmabuf(&afterscreen_vaapi::DmaBufDesc {
                    fd: std::os::fd::AsRawFd::as_raw_fd(&d.fd), id: d.id, width: f.width as u32, height: f.height as u32,
                    stride: d.stride, offset: d.offset, size: d.size, modifier: d.modifier }, false).map_err(|e| e.to_string())?; }
                None => { venc.encode(&f.data, f.stride, false).map_err(|e| e.to_string())?; }
            }
            video_ms += t.elapsed().as_secs_f64() * 1000.0;
            moved += 1;
        }
        enc.adopt(f.data, f.stride);
    }
    let el = started.elapsed().as_secs_f64();
    let copies = (COPY_COUNT.load(Relaxed) - c0).max(1);
    let copy_ms = (COPY_NANOS.load(Relaxed) - n0) as f64 / 1e6 / copies as f64;
    println!("{w}x{h} on {connector}: {frames} frames processed in {el:.1} s ({:.0}/s), {moved} with video", frames as f64 / el);
    println!("per frame:  capture copy {copy_ms:.2} ms  |  change detection {:.2} ms  |  tile encode {:.2} ms  |  video (upload+convert+encode) {:.2} ms (per video frame)",
        probe_ms / frames.max(1) as f64, tiles_ms / frames.max(1) as f64, video_ms / moved.max(1) as f64);
    println!("CPU by thread group (100% = one core):");
    let v = tc.sample();
    let total: f64 = v.iter().map(|x| x.1).sum();
    for (n, c) in v.iter().take(8) { println!("  {n:18} {c:6.0}%"); }
    println!("  {:18} {total:6.0}%", "total");
    Ok(())
}

/// Step 1 of the GPU path: a DMA-BUF seen from a compute shader must hold the same bytes as the CPU copy.
fn gpu_test(args: &[String]) -> Result<(), String> {
    use afterscreen_capture::mutter::{CursorMode, MonitorCapture, Target};
    use afterscreen_gpu::Gpu;
    let connector = args.first().map(String::as_str).unwrap_or("eDP-1");
    let cap = MonitorCapture::start_target(Target::parse(connector)?, 60, CursorMode::Hidden).map_err(|e| e.to_string())?;
    let f = cap.next_frame(Duration::from_secs(5)).map_err(|e| e.to_string())?;
    let d = f.dma.as_ref().ok_or("this capture has no DMA-BUF")?;
    let gpu = Gpu::new_intel().map_err(|e| e.to_string())?;
    println!("Vulkan device: {}", gpu.name);
    for (i, f, mib) in gpu.memory_types() { println!("  memory type {i}: {f} ({mib} MiB heap)"); }
    let t = std::time::Instant::now();
    let src = gpu.import_dmabuf(std::os::fd::AsRawFd::as_raw_fd(&d.fd), d.size as u64).map_err(|e| e.to_string())?;
    println!("imported {} bytes (stride {}, modifier {:#x}) in {:.2} ms", d.size, d.stride, d.modifier, t.elapsed().as_secs_f64() * 1000.0);
    let words = f.data.len() / 4;
    let n = words / 4096;
    let out = gpu.create_buffer((n * 4) as u64, true).map_err(|e| e.to_string())?;
    let pipe = gpu.pipeline(r#"
        @group(0) @binding(0) var<storage, read> src: array<u32>;
        @group(0) @binding(1) var<storage, read_write> out: array<u32>;
        @compute @workgroup_size(64)
        fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
            let i = gid.x;
            if (i >= arrayLength(&out)) { return; }
            var acc: u32 = 0u;
            let base = i * 4096u;
            for (var k = 0u; k < 4096u; k = k + 17u) { acc = acc * 31u + src[base + k]; }
            out[i] = acc;
        }"#, 2).map_err(|e| e.to_string())?;
    let t = std::time::Instant::now();
    let mut b = gpu.batch().map_err(|e| e.to_string())?;
    b.dispatch(&pipe, &[&src, &out], [(n as u32).div_ceil(64), 1, 1]).map_err(|e| e.to_string())?;
    b.submit().map_err(|e| e.to_string())?;
    println!("compute over {n} blocks in {:.2} ms", t.elapsed().as_secs_f64() * 1000.0);
    // Two references: the CPU copy made at capture time, and the same DMA-BUF read by the CPU right after the GPU.
    let sum = |words: &dyn Fn(usize) -> u32, i: usize| { let mut acc = 0u32; let mut k = 0; while k < 4096 { acc = acc.wrapping_mul(31).wrapping_add(words(i * 4096 + k)); k += 17; } acc };
    let cpu: Vec<u32> = f.data.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    let live: Vec<u32> = unsafe {
        let len = d.size as usize;
        let fd = std::os::fd::AsRawFd::as_raw_fd(&d.fd);
        let p = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, fd, 0);
        if p == libc::MAP_FAILED { return Err("mmap".into()); }
        #[repr(C)] struct Sync { flags: u64 }
        let (start, end) = (Sync { flags: 1 }, Sync { flags: 1 | 4 });
        libc::ioctl(fd, 0x4008_6200 as libc::c_ulong, &start);
        let v = std::slice::from_raw_parts(p as *const u32, len / 4).to_vec();
        libc::ioctl(fd, 0x4008_6200 as libc::c_ulong, &end);
        libc::munmap(p, len);
        v
    };
    let (mut vs_capture, mut vs_live, mut capture_vs_live) = (0, 0, 0);
    for i in 0..n {
        let g = out.words()[i];
        if g != sum(&|j| cpu[j], i) { vs_capture += 1; }
        if g != sum(&|j| live[j], i) { vs_live += 1; }
        if sum(&|j| cpu[j], i) != sum(&|j| live[j], i) { capture_vs_live += 1; }
    }
    println!("of {n} blocks: GPU differs from the capture-time CPU copy in {vs_capture}, from the live DMA-BUF read by the CPU in {vs_live}; the CPU copy and the live buffer differ in {capture_vs_live} (the screen moved on)");
    let bad = vs_live;
    if bad > 0 { return Err(format!("{bad} blocks differ")); }
    Ok(())
}

/// Step 2 of the GPU path: the GPU's changed-tile flags must equal the CPU's, frame after frame.
fn gpu_diff_test(args: &[String]) -> Result<(), String> {
    use afterscreen_capture::mutter::{CursorMode, MonitorCapture, Target};
    use afterscreen_capture::SnapshotSink;
    use afterscreen_sender::gpu_path::GpuSink;
    use afterscreen_tiles::{Frame, TileEncoder};
    let connector = args.first().map(String::as_str).unwrap_or("eDP-1");
    let secs: f64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(8.0);
    let sink = GpuSink::new()?;
    println!("Vulkan device: {}", sink.device_name());
    let dyn_sink: Arc<dyn SnapshotSink> = sink.clone();
    let cap = MonitorCapture::start_target_with(Target::parse(connector)?, 60, CursorMode::Hidden, Some(dyn_sink)).map_err(|e| e.to_string())?;
    let started = std::time::Instant::now();
    let mut prev: Option<usize> = None;
    let (mut frames, mut mismatch_frames, mut mismatch_tiles, mut changed_total, mut gpu_ms) = (0u64, 0u64, 0u64, 0u64, 0.0f64);
    let (mut sub_diff, mut sub_snap) = (0.0f64, 0.0f64);
    while started.elapsed().as_secs_f64() < secs {
        let f = match cap.next_frame(Duration::from_millis(500)) { Ok(f) => f, Err(_) => continue };
        let Some(cur) = f.token.map(|t| t as usize) else { return Err("no snapshot token".into()) };
        if let Some(p) = prev {
            let t = std::time::Instant::now();
            let gpu = sink.with(|t| t.diff(cur, p)).ok_or("no tiler")?.map_err(|e| e.to_string())?;
            gpu_ms += t.elapsed().as_secs_f64() * 1000.0;
            let (d, sn) = sink.with(|t| (t.last_diff_ms, t.last_snapshot_ms)).unwrap_or((0.0, 0.0));
            sub_diff += d;
            sub_snap += sn;
            // The CPU reference: the previous snapshot as reference, then probe the current one.
            let (w, h, stride) = (f.width, f.height, f.stride);
            if std::env::var("AFTERSCREEN_GPU_SNAP").as_deref() == Ok("local") {
                // GPU-only memory: the CPU cannot read it; this run only times the GPU diff.
                frames += 1;
                changed_total += gpu.iter().filter(|&&c| c).count() as u64;
                sink.with(|t| t.release(p));
                prev = Some(cur);
                continue;
            }
            let (refpix, curpix) = sink.with(|t| (t.pixels(p).to_vec(), t.pixels(cur).to_vec())).ok_or("no tiler")?;
            let mut enc = TileEncoder::new();
            enc.begin_external(afterscreen_protocol::tile_frame::TileGeometry::new(w as i32, h as i32), vec![]);
            enc.adopt(refpix, stride);
            let cpu: Vec<bool> = enc.probe(&Frame::new(&curpix, w, h, stride)).to_vec();
            frames += 1;
            changed_total += gpu.iter().filter(|&&c| c).count() as u64;
            let bad = gpu.iter().zip(&cpu).filter(|(a, b)| a != b).count() as u64;
            if bad > 0 { mismatch_frames += 1; mismatch_tiles += bad; }
            sink.with(|t| t.release(p));
        }
        prev = Some(cur);
    }
    println!("{frames} frame pairs compared on {connector}; {:.0} changed tiles per frame on average; GPU diff {:.2} ms per frame",
        changed_total as f64 / frames.max(1) as f64, gpu_ms / frames.max(1) as f64);
    println!("inside the GPU submit: diff {:.2} ms, snapshot copy {:.2} ms (the rest of the {:.2} ms above is waiting for the tiler lock)",
        sub_diff / frames.max(1) as f64, sub_snap / frames.max(1) as f64, gpu_ms / frames.max(1) as f64);
    println!("GPU and CPU flags differ in {mismatch_tiles} tiles over {mismatch_frames} frames");
    if mismatch_tiles > 0 { return Err("the GPU diff disagrees with the CPU diff".into()); }
    Ok(())
}

/// How fast is the GPU at copying and comparing 2560x1600 pictures, by memory type?
fn gpu_bench() -> Result<(), String> {
    use afterscreen_gpu::{tiler::DIFF_WGSL, Gpu};
    let gpu = Gpu::new_intel().map_err(|e| e.to_string())?;
    let (w, h) = (2880u32, 1620u32);
    let size = (w * h * 4) as u64;
    let (tx, ty) = (w.div_ceil(64), h.div_ceil(64));
    let pipe = gpu.pipeline(DIFF_WGSL, 4).map_err(|e| e.to_string())?;
    let mut params = gpu.create_buffer(16, true).map_err(|e| e.to_string())?;
    params.words_mut().copy_from_slice(&[w, h, w, tx]);
    let flags = gpu.create_buffer((tx * ty * 4) as u64, true).map_err(|e| e.to_string())?;
    let freq = || std::fs::read_to_string("/sys/class/drm/card1/gt_act_freq_mhz").unwrap_or_default().trim().to_string();
    println!("picture {w}x{h} ({:.1} MB); GPU clock before: {} MHz", size as f64 / 1e6, freq());
    for (i, desc, _) in gpu.memory_types() {
        if desc.contains("PROTECTED") { continue; }
        let (a, b) = match (gpu.create_buffer_in(size, i), gpu.create_buffer_in(size, i)) { (Ok(a), Ok(b)) => (a, b), _ => continue };
        let n = 40;
        // copy a -> b
        let t = std::time::Instant::now();
        for _ in 0..n { let mut bt = gpu.batch().map_err(|e| e.to_string())?; bt.copy(&a, &b, size); bt.submit().map_err(|e| e.to_string())?; }
        let copy_ms = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
        // diff a vs b
        let t = std::time::Instant::now();
        for _ in 0..n {
            let mut bt = gpu.batch().map_err(|e| e.to_string())?;
            bt.dispatch(&pipe, &[&a, &b, &flags, &params], [tx, ty, 1]).map_err(|e| e.to_string())?;
            bt.submit().map_err(|e| e.to_string())?;
        }
        let diff_ms = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
        // many dispatches in one submit: the submit overhead without the per-call cost
        let t = std::time::Instant::now();
        let mut bt = gpu.batch().map_err(|e| e.to_string())?;
        for _ in 0..8 { bt.dispatch(&pipe, &[&a, &b, &flags, &params], [tx, ty, 1]).map_err(|e| e.to_string())?; }
        bt.submit().map_err(|e| e.to_string())?;
        let diff8_ms = t.elapsed().as_secs_f64() * 1000.0 / 8.0;
        println!("  type {i} {desc:75} copy {copy_ms:5.2} ms ({:4.1} GB/s)  diff {diff_ms:5.2} ms  (8 per submit: {diff8_ms:5.2} ms each)", size as f64 / copy_ms / 1e6);
        gpu.free_buffer(a); gpu.free_buffer(b);
    }
    println!("GPU clock after: {} MHz", freq());
    Ok(())
}

/// Find a receiver, stream to it, and keep doing so until told to stop. A receiver that ends the session
/// itself (the person pressed disconnect there) is not reconnected to.
fn auto(args: &[String]) -> Result<(), String> {
    use afterscreen_sender::link::on_local_subnet;
    let name = flag(args, "--name").map(|n| n.to_lowercase());
    let want_id = flag(args, "--id");
    // A fixed address (one the receiver advertises), e.g. its Wi-Fi one; otherwise the best by subnet.
    let want_addr: Option<IpAddr> = flag(args, "--addr").map(|a| a.parse().map_err(|e| format!("--addr: {e}"))).transpose()?;
    let stop = make_stop();
    let mut last_id: Option<String> = None;
    let mut said_waiting = false;
    let pause = |secs: u64, stop: &AtomicBool| {
        for _ in 0..secs * 10 {
            if stop.load(Ordering::Relaxed) { return; }
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    while !stop.load(Ordering::Relaxed) {
        let mut found: Vec<_> = disc::browse(Duration::from_secs(3))?.into_iter()
            .filter(|r| name.as_ref().map_or(true, |n| r.name.to_lowercase().contains(n)))
            .filter(|r| want_id.as_ref().map_or(true, |w| r.id.as_deref() == Some(w.as_str()))).collect();
        if found.is_empty() {
            if !said_waiting { println!("looking for a receiver{}...", name.as_ref().map(|n| format!(" named \"{n}\"")).unwrap_or_default()); said_waiting = true; }
            continue;
        }
        said_waiting = false;
        // The one used last time, else the first; say so when there was a choice.
        let pick = found.iter().position(|r| r.id.is_some() && r.id == last_id).unwrap_or(0);
        if found.len() > 1 && last_id.is_none() {
            println!("{} receivers found:", found.len());
            for r in &found { println!("  {} ({})", r.name, r.host); }
            println!("using {} (choose another with --name)", found[pick].name);
        }
        let r = found.swap_remove(pick);
        let cands = r.candidates(on_local_subnet);
        let chosen = match want_addr {
            Some(a) if r.addrs.contains(&a) => Some(&a).copied(),
            Some(a) => { println!("{} does not advertise {a}; waiting", r.name); pause(2, &stop); continue; }
            None => cands.first().copied(),
        };
        let Some(addr) = chosen else {
            println!("{} has no address we can reach yet; waiting", r.name);
            pause(2, &stop);
            continue;
        };
        last_id = r.id.clone();
        println!("connecting to {} at {addr}:{}", r.name, r.port);
        let end = session_once(addr, r.port, r.id.clone(), args, Mode::Stream, stop.clone());
        if stop.load(Ordering::Relaxed) { break; }
        match end {
            Ok(why) if why == "stopped" || why == "duration elapsed" => break,
            // The receiver (or its user) ended it, or another sender took over: respect that.
            Ok(why) if why.starts_with("receiver:") && !why.contains("다시 연결") => {
                println!("the receiver ended the session ({why}); not reconnecting");
                break;
            }
            Ok(why) => { println!("session ended ({why}); reconnecting"); pause(if why.contains("다시 연결") { 6 } else { 3 }, &stop); }
            Err(e) if e.contains("protocol") || e.contains("pairing cancelled") || e.contains("too many wrong codes") => return Err(e),
            Err(e) => {
                println!("{e}");
                // A receiver still tidying up a previous session answers "busy" for a few seconds.
                pause(if e.contains("busy") || e.contains("다시 연결") { 6 } else { 3 }, &stop);
            }
        }
    }
    println!("stopped");
    Ok(())
}

/// A local web page to choose the receiver, connect and watch (127.0.0.1 only, behind a token).
fn ui(args: &[String]) -> Result<(), String> {
    use afterscreen_web as web;
    // A fixed default port (with the kept token) keeps the page address the same after a restart.
    let want: u16 = flag(args, "--port").and_then(|p| p.parse().ok()).unwrap_or(40589);
    let server = tiny_http::Server::http(("127.0.0.1", want)).or_else(|e| {
        if flag(args, "--port").is_some() { Err(e) } else { tiny_http::Server::http(("127.0.0.1", 0)) }
    }).map_err(|e| format!("cannot listen: {e}"))?;
    let port = server.server_addr().to_ip().map(|a| a.port()).ok_or("no port")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let app = Arc::new(web::App::new(exe, web::settings::default_path(PairingStore::default_dir()), port));
    // Our own stdin is the terminal; the child's is a pipe for pairing codes.
    let stop = Arc::new(AtomicBool::new(false));
    install_signal_handlers();
    let s2 = stop.clone();
    std::thread::spawn(move || loop {
        if SIGNALLED.load(Ordering::Relaxed) { s2.store(true, Ordering::Relaxed); break; }
        std::thread::sleep(Duration::from_millis(100));
    });
    web::spawn_discovery(app.clone(), stop.clone());
    // The update check is switched off: this fork is used by its owner only. Its routine is in web::update
    // (every 6 hours, `curl` to GitHub's latest release of enildne/afterscreen)
    // web::update::spawn(stop.clone(), env!("CARGO_PKG_VERSION"), |tag| {
    //     if let Some(a) = web::update::update(&tag, env!("CARGO_PKG_VERSION")) { println!("a newer version is out: {} ({})", a.version, a.page); }
    // });
    println!("open {}", app.url());
    println!("(Ctrl-C ends it, and the stream with it)");
    web::serve(app, server, stop);
    println!("stopped");
    Ok(())
}

/// 10-bit video-range BT.709 P010 to RGB, as the receiver reads every video stream.
fn p010_to_rgb(buf: &[u8], w: usize, h: usize) -> Vec<u8> {
    let rd = |i: usize| u16::from_le_bytes([buf[i * 2], buf[i * 2 + 1]]) >> 6;
    let mut out = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let yy = (rd(y * w + x) as f64 - 64.0) / 876.0;
            let uv = w * h + ((y / 2) * (w / 2) + x / 2) * 2;
            let (u, v) = ((rd(uv) as f64 - 512.0) / 896.0, (rd(uv + 1) as f64 - 512.0) / 896.0);
            for c in [yy + 1.5748 * v, yy - 0.1873 * u - 0.4681 * v, yy + 1.8556 * u] {
                out.push((c.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
        }
    }
    out
}

fn write_png(path: &std::path::Path, w: usize, h: usize, rgb: &[u8]) -> Result<(), String> {
    let f = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header().map_err(|e| e.to_string())?;
    wr.write_image_data(rgb).map_err(|e| e.to_string())
}

/// Replay a recording made with `stream --record`: what the receiver would have shown, and whether the
/// messages followed the rules it relies on.
fn replay(args: &[String]) -> Result<(), String> {
    use afterscreen_protocol::framing::FrameReader;
    use afterscreen_protocol::messages::{decode_json, StreamConfig};
    use afterscreen_tiles::replay::Canvas;
    use std::io::Read;
    let path = args.first().ok_or(USAGE)?;
    let png_every: usize = flag(args, "--png-every").and_then(|s| s.parse().ok()).unwrap_or(0);
    let out_dir = std::path::PathBuf::from(flag(args, "--out").unwrap_or_else(|| "out/replay".into()));
    std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let mut reader = FrameReader::new(&bytes[..]);
    let mut frames = Vec::new();
    while let Some(f) = reader.next().map_err(|e| format!("the recording is damaged: {e}"))? { frames.push(f); }
    let config: StreamConfig = frames.iter().find(|f| f.kind == MessageType::Config)
        .and_then(|f| decode_json(&f.payload).ok()).ok_or("the recording has no Config message")?;
    let (w, h) = (config.stream_pixels.width as usize, config.stream_pixels.height as usize);
    println!("{} messages; {:?} {w}x{h} @ {} fps{}", frames.len(), config.path, config.frame_rate,
        config.video.as_ref().map(|v| format!(", video {:?} {} Mbit/s", v.codec, v.bitrate / 1_000_000)).unwrap_or_default());

    // The video stream as Annex-B for ffmpeg: parameter sets whenever they are sent, frames from length-prefixed.
    let mut annexb = Vec::new();
    let mut n_video = 0;
    for f in &frames {
        match f.kind {
            MessageType::VideoParams => {
                let mut i = 2;
                for _ in 0..f.payload.get(1).copied().unwrap_or(0) {
                    let len = u32::from_le_bytes(f.payload[i..i + 4].try_into().map_err(|_| "short VideoParams")?) as usize;
                    annexb.extend_from_slice(&[0, 0, 0, 1]);
                    annexb.extend_from_slice(&f.payload[i + 4..i + 4 + len]);
                    i += 4 + len;
                }
            }
            MessageType::VideoFrame => {
                n_video += 1;
                let mut i = 1;
                while i + 4 <= f.payload.len() {
                    let len = u32::from_be_bytes(f.payload[i..i + 4].try_into().unwrap()) as usize;
                    annexb.extend_from_slice(&[0, 0, 0, 1]);
                    annexb.extend_from_slice(&f.payload[i + 4..(i + 4 + len).min(f.payload.len())]);
                    i += 4 + len;
                }
            }
            _ => {}
        }
    }
    let mut ffmpeg = None;
    if n_video > 0 {
        let hevc = out_dir.join("video.h265");
        std::fs::write(&hevc, &annexb).map_err(|e| e.to_string())?;
        ffmpeg = Some(std::process::Command::new("ffmpeg").args(["-loglevel", "error", "-f", "hevc", "-i"]).arg(&hevc)
            .args(["-f", "rawvideo", "-pix_fmt", "p010le", "-"]).stdout(std::process::Stdio::piped()).spawn()
            .map_err(|e| format!("ffmpeg is needed to decode the video layer: {e}"))?);
    }

    let mut canvas = Canvas::new(w as i32, h as i32);
    let (mut params_seen, mut video_rgb) = (false, None::<Vec<u8>>);
    let (mut tile_frames, mut video_frames, mut bc_tiles, mut data_bytes) = (0usize, 0usize, 0usize, 0usize);
    let (mut share_sum, mut share_max, mut pngs) = (0.0f64, 0.0f64, 0usize);
    let mut problems: Vec<String> = Vec::new();
    let note = |msg: String, problems: &mut Vec<String>| problems.push(msg);
    let last_tile = frames.iter().rposition(|f| f.kind == MessageType::TileFrame);
    for (i, f) in frames.iter().enumerate() {
        match f.kind {
            MessageType::VideoParams => params_seen = true,
            MessageType::VideoFrame => {
                video_frames += 1;
                if !params_seen { note(format!("message {i}: VideoFrame before any VideoParams"), &mut problems); }
                if video_frames == 1 && f.payload.first() != Some(&1) { note(format!("message {i}: the first VideoFrame is not a keyframe"), &mut problems); }
                if let Some(c) = ffmpeg.as_mut() {
                    let mut buf = vec![0u8; w * h * 3];
                    match c.stdout.as_mut().unwrap().read_exact(&mut buf) {
                        Ok(()) => video_rgb = Some(p010_to_rgb(&buf, w, h)),
                        Err(e) => note(format!("message {i}: the decoder produced no picture ({e})"), &mut problems),
                    }
                }
            }
            MessageType::TileFrame => {
                tile_frames += 1;
                match canvas.apply(&f.payload) {
                    Ok(a) => {
                        bc_tiles += a.bc_tiles;
                        data_bytes += a.data_bytes;
                        if a.video_tiles_on > 0 && video_rgb.is_none() { note(format!("message {i}: tiles masked with video before any video picture exists"), &mut problems); }
                    }
                    Err(e) => note(format!("message {i}: TileFrame rejected: {e}"), &mut problems),
                }
                let share = canvas.masked.iter().filter(|&&m| m).count() as f64 / canvas.masked.len() as f64;
                share_sum += share;
                share_max = share_max.max(share);
                if tile_frames == 1 || Some(i) == last_tile || (png_every > 0 && tile_frames % png_every == 0) {
                    let name = out_dir.join(format!("frame_{tile_frames:05}.png"));
                    write_png(&name, w, h, &canvas.composite(video_rgb.as_deref()))?;
                    pngs += 1;
                }
            }
            _ => {}
        }
    }
    if let Some(mut c) = ffmpeg { let _ = c.wait(); }
    println!("{tile_frames} tile frames ({:.1} MB of block data, {bc_tiles} BC tiles), {video_frames} video frames", data_bytes as f64 / 1e6);
    println!("tiles shown from video: average {:.1}%, at most {:.1}%", share_sum * 100.0 / tile_frames.max(1) as f64, share_max * 100.0);
    println!("{pngs} pictures written to {}", out_dir.display());
    if problems.is_empty() {
        println!("no rule violations");
        Ok(())
    } else {
        println!("{} rule violations:", problems.len());
        for p in problems.iter().take(10) { println!("  {p}"); }
        Err("the recording breaks rules the receiver relies on".into())
    }
}
