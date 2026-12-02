use afterscreen_discovery as disc;
use afterscreen_protocol::framing::{Frame, MessageType};
use afterscreen_protocol::messages::{encode_json, Bye};
use afterscreen_sender::session::{self, ConnectOptions};
use afterscreen_sender::stream::{self, StreamOptions};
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
  afterscreen stream <host> <port> [--peer <id>] [--connector eDP-1|virtual:2880x1620] [--fps 60] [--seconds N]   (Enter stops)
  afterscreen pairs
  afterscreen cursor-test [connector] [seconds]   (print cursor updates; move the mouse)
  afterscreen bench-live [connector] [seconds] [bc7|bc1] [lz4]   (encode live frames, no network; play a video meanwhile)
  afterscreen bench-tiles [connector]   (full-frame encode speed on a live capture)
  afterscreen capture [connector] [seconds]   (writes out/frame.ppm)";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("discover") => discover(args.get(1).and_then(|s| s.parse().ok()).unwrap_or(4)),
        Some("pair") => connect(&args[1..], Mode::Pair),
        Some("probe") => connect(&args[1..], Mode::Probe),
        Some("stream") => connect(&args[1..], Mode::Stream),
        Some("pairs") => pairs(),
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

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

#[derive(PartialEq, Clone, Copy)]
enum Mode { Pair, Probe, Stream }

fn connect(args: &[String], mode: Mode) -> Result<(), String> {
    let host: IpAddr = args.first().ok_or(USAGE)?.parse().map_err(|e| format!("host: {e}"))?;
    let port: u16 = args.get(1).ok_or(USAGE)?.parse().map_err(|e| format!("port: {e}"))?;
    let mut code = flag(args, "--code");
    let peer = flag(args, "--peer");
    let store = PairingStore::open(PairingStore::default_dir()).map_err(|e| e.to_string())?;
    let sender_id = store.sender_id().map_err(|e| e.to_string())?;
    let mut opts = ConnectOptions::new(SocketAddr::new(host, port));
    opts.link_hint_peer_id = peer.as_deref();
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
        let opts = StreamOptions {
            connector: flag(args, "--connector").unwrap_or_else(|| "eDP-1".into()),
            fps: flag(args, "--fps").and_then(|s| s.parse().ok()).unwrap_or(60.0),
            duration: flag(args, "--seconds").and_then(|s| s.parse::<f64>().ok()).map(Duration::from_secs_f64),
            capacity_gbps: gbps,
            verbose: true,
        };
        let stop = Arc::new(AtomicBool::new(false));
        install_signal_handlers();
        let s3 = stop.clone();
        std::thread::spawn(move || loop {
            if SIGNALLED.load(Ordering::Relaxed) { s3.store(true, Ordering::Relaxed); break; }
            std::thread::sleep(Duration::from_millis(100));
        });
        let s2 = stop.clone();
        std::thread::spawn(move || {
            // Enter stops the stream.
            // Only a real line stops it; a closed stdin (run from a script) does not.
            let mut l = String::new();
            if matches!(std::io::stdin().lock().read_line(&mut l), Ok(n) if n > 0) {
                s2.store(true, Ordering::Relaxed);
            }
        });
        let sum = stream::stream(a, &opts, stop).map_err(|e| e.to_string())?;
        println!("stream ended ({}): {} frames sent, {} gated, {:.1} MB", sum.ended_by, sum.frames_sent, sum.frames_gated, sum.bytes_sent as f64 / 1e6);
        return Ok(());
    }
    a.conn.send(&Frame::new(MessageType::Bye, encode_json(&Bye { reason: "cli done".into(), ..Default::default() })));
    a.conn.close_after_flush("done");
    Ok(())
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
