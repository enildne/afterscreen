//! Streaming: capture, encode (tiles, or tiles plus an HEVC video layer), send; keep the receiver informed.

use crate::link;
use crate::session::Admitted;
use afterscreen_transport::Connection;
use afterscreen_capture::cursor::CursorBitmap;
use afterscreen_capture::mutter::{CursorMode, MonitorCapture, Target};
use afterscreen_capture::{CaptureError, SnapshotSink};
use crate::gpu_path::GpuSink;
use afterscreen_protocol::cable_score;
use afterscreen_protocol::framing::{Frame, MessageType};
use afterscreen_protocol::messages::*;
use afterscreen_protocol::receiver_messages::ReceiverStats;
use afterscreen_protocol::tile_frame::{self, TileGeometry};
use afterscreen_protocol::wire;
use afterscreen_tiles::{Compression, Frame as Picture, Policy, TileEncoder};
use afterscreen_vaapi::{Device as VaDevice, DmaBufDesc, EncoderConfig, HevcEncoder};
use afterscreen_input::{
    InputPlatform, InputSession, InputSettings, InputSink, InputStatus, Place, Point, RemoteInputPlayer,
};
use afterscreen_protocol::handover;
use afterscreen_protocol::input_auth::ChannelHello;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Constant-QP quantiser range for the video layer. Rate-controlled (CBR) HEVC moved the quantiser per
/// 64x64 CTU, which showed as tile-sized boxes and crushed light greys; a fixed QP per picture does not.
const START_QP: u32 = 20;
const MIN_QP: u32 = 16;
const MAX_QP: u32 = 34;

/// Send a picture-carrying message, and keep a copy in the recording when there is one.
fn emit(conn: &Connection, rec: &mut Option<std::io::BufWriter<std::fs::File>>, f: Frame) {
    if let Some(w) = rec {
        use std::io::Write;
        let _ = w.write_all(&f.encode());
    }
    conn.send(&f);
}

/// `--language` values to what the receiver's `Language` enum understands. It reads only "english" and
/// "korean" (the Windows sender's "ko" is ignored there).
pub fn language_value(v: &str) -> Result<Option<&'static str>, String> {
    match v.to_lowercase().as_str() {
        "korean" | "ko" => Ok(Some("korean")),
        "english" | "en" => Ok(Some("english")),
        "off" | "none" | "system" => Ok(None),
        o => Err(format!("--language korean|english|off, not {o}")),
    }
}

/// Counters the HUD needs that do not belong to the encoders.
#[derive(Default)]
struct Extra {
    /// Frames the capture made that were overwritten before the loop took them (Mac `drops`).
    dropped: u64,
    /// Time the GPU video work took (upload, convert, encode, wait): the share of wall time is the GPU %.
    gpu_ms: f64,
    /// One pass of the loop (diff, classify, encode, send): total, worst, how many took longer than a frame.
    work_ms: f64,
    worst_ms: f64,
    slow: u64,
    passes: u64,
    /// The quality notice fires once; the next stats message carries it.
    notice: bool,
    /// Parts of a pass, to see which one is slow.
    diff_ms: f64,
    video_ms: f64,
    tile_ms: f64,
}

/// Which path to take. Auto uses the hybrid path (motion through the GPU's HEVC encoder) when the
/// receiver can decode it and the GPU can encode it, and tiles only otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PathChoice { #[default] Auto, Tile, Hybrid }

/// Starts the capture of this PC's keyboard and mouse for a session; dropping what it returns stops it.
pub type CaptureStarter = Arc<dyn Fn(Arc<InputSession>) -> Result<Box<dyn std::any::Any + Send>, String> + Send + Sync>;

/// Builds a platform injector for Receiver→Sender playback (`Hello.remoteInput`).
pub type RemotePlayerStarter =
    Arc<dyn Fn() -> Result<Box<dyn RemoteInputPlayer>, String> + Send + Sync>;

/// Keyboard and mouse sharing for the stream: what the router is asked to run, and the platform that does the rest.
pub struct InputHook {
    pub settings: InputSettings,
    pub platform: Arc<dyn InputPlatform>,
    pub start: CaptureStarter,
    /// A file holding one line, `mode side hotkey` (see `InputSettings::from_line`), read twice a second: lets a
    /// front end change input sharing while streaming. When it holds a valid line it wins over `settings`.
    pub file: Option<std::path::PathBuf>,
    /// Hello advertised `remoteInput`: play Receiver→Sender events when `remote` can build an injector.
    pub accept_remote: bool,
    pub remote: Option<RemotePlayerStarter>,
    /// A file holding `on` or `off`, read twice a second: lets a front end stop playing the receiver's input at
    /// once (and start again, only if `accept_remote` was on when this connection was made, because the hello
    /// that told the receiver cannot be sent again).
    pub remote_file: Option<std::path::PathBuf>,
}

fn attach_remote_playback(session: &InputSession, hook: &InputHook, verbose: bool) {
    if !hook.accept_remote {
        return;
    }
    session.set_accepts_remote(true);
    let Some(make) = &hook.remote else { return };
    match make() {
        Ok(player) => {
            session.set_remote_player(Some(player));
            if verbose {
                println!("input sharing: remoteInput=true (plays Receiver→Sender inputEvent)");
            }
        }
        Err(e) => eprintln!("input sharing: remote input injector unavailable: {e}"),
    }
}

/// The session's sink: signed messages go out on the cursor channel only (never behind picture data).
struct ChannelSink {
    route: Arc<Mutex<Option<afterscreen_transport::SendHandle>>>,
    platform: Arc<dyn InputPlatform>,
    verbose: bool,
}

impl InputSink for ChannelSink {
    fn send(&mut self, kind: MessageType, payload: Vec<u8>) {
        if let Some(tx) = self.route.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            tx.send(&Frame::new(kind, payload));
        }
    }
    fn warp(&mut self, to: Point) { self.platform.warp(to); }
    fn place(&mut self, place: Place) { self.platform.place(place); }
    fn status(&mut self, status: InputStatus) {
        if self.verbose { println!("input sharing: {status:?}"); }
    }
    fn received(&mut self, control: &afterscreen_protocol::input::InputControl) {
        if self.verbose { println!("input sharing: receiver says {control:?}"); }
    }
}

pub struct StreamOptions {
    /// Keyboard and mouse sharing; `None` leaves it out.
    pub input: Option<InputHook>,
    pub path: PathChoice,
    /// The UI language the receiver should follow, as its `Language` raw value ("english" or "korean");
    /// `None` leaves the receiver's language alone.
    pub language: Option<&'static str>,
    /// Send the panel brightness so the receiver can follow it. Off by default: it dims or brightens the
    /// receiver's own screen.
    pub brightness: bool,
    /// A file holding `on` or `off`, read twice a second: lets a front end switch brightness follow
    /// while streaming. When it exists it wins over `brightness`.
    pub brightness_file: Option<std::path::PathBuf>,
    /// Send the system sound to the receiver (and mute this PC's output meanwhile). Off by default.
    pub sound: bool,
    /// Like `brightness_file`: `on` / `off`, read twice a second, wins over `sound` when present.
    pub sound_file: Option<std::path::PathBuf>,
    /// Write the picture messages that are sent (Config, VideoParams, VideoFrame, TileFrame) to this file,
    /// as wire frames, for `afterscreen replay`.
    pub record: Option<String>,
    /// Find changed tiles on the GPU (needs DMA-BUF capture); the CPU path is the fallback.
    pub gpu: bool,
    pub connector: String,
    pub fps: f64,
    /// Stop after this long (None: until stopped or the receiver ends the session).
    pub duration: Option<Duration>,
    pub capacity_gbps: f64,
    pub verbose: bool,
}

#[derive(Debug, Default, Clone)]
pub struct StreamSummary {
    pub frames_sent: u64,
    pub frames_gated: u64,
    pub bytes_sent: u64,
    pub ended_by: String,
}

#[derive(Debug, thiserror::Error)]
pub enum StreamError {
    #[error("capture: {0}")]
    Capture(#[from] CaptureError),
}

/// Mac `CompressionPolicy`: stored when the frame fits the link with headroom, LZ4 when it does not
/// or while the link is congested; incompressible content is rechecked now and then (not ported yet).
struct CompressionPolicy {
    capacity_bits: f64,
    fps: f64,
    congested: u32,
}

impl CompressionPolicy {
    fn next(&mut self, raw_bytes: usize, queue_was_full: bool) -> Compression {
        if queue_was_full { self.congested = 120; }
        let too_big = raw_bytes as f64 * 8.0 * self.fps * 1.3 > self.capacity_bits;
        if !too_big && self.congested == 0 { return Compression::None; }
        self.congested = self.congested.saturating_sub(1);
        Compression::All
    }
}

/// Keyboard and mouse sharing without a picture: no screen capture, no encoder, no Config. The session is admitted,
/// the signed cursor channel is opened, and the input capture runs until `stop`, `opts.duration`, or the receiver
/// ends the connection. For a PC that cannot capture its screen (no Mutter ScreenCast) or to test input alone.
pub fn input_only(a: Admitted, opts: &StreamOptions, stop: Arc<AtomicBool>) -> Result<StreamSummary, String> {
    let Admitted { conn, reader, welcome, pairing_key } = a;
    let hook = opts.input.as_ref().ok_or("input-only needs --input hotkey|hotkey-only")?;
    let token = welcome.channel_token;
    if token == 0 { return Err("the receiver offers no input channel (channel token 0)".into()); }
    let secret = welcome.handover_token.as_deref().map(|t| handover::secret(pairing_key.as_deref(), t))
        .ok_or("the receiver gave no session secret, so input cannot be signed")?;
    if !welcome.plays_input() { return Err("the receiver does not play input (turn it on in the Receiver's settings)".into()); }

    let route: Arc<Mutex<Option<afterscreen_transport::SendHandle>>> = Arc::new(Mutex::new(None));
    let session = Arc::new(InputSession::new(
        Box::new(ChannelSink { route: route.clone(), platform: hook.platform.clone(), verbose: true }),
        hook.settings, true));
    attach_remote_playback(&session, hook, true);

    let peer = conn.peer_addr().map_err(|e| format!("peer address: {e}"))?;
    let (chan, mut chan_reader) = Connection::from_addr(peer, Duration::from_secs(3)).map_err(|e| format!("input channel: {e}"))?;
    let hello = ChannelHello::proven(&secret, token, rand::random());
    chan.send(&Frame::new(MessageType::CursorChannel, hello.encode()));
    let nonce = hello.proof.as_ref().map(|(n, _)| n.clone()).ok_or("no channel proof")?;
    *route.lock().unwrap() = Some(chan.sender());
    session.set_channel(Some((&secret, &nonce)));
    println!("input-only: channel open to {peer}, no picture is sent");

    let ended: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    {
        let (session, route, ended) = (session.clone(), route.clone(), ended.clone());
        thread::Builder::new().name("as-input-chan".into()).spawn(move || {
            let reason = loop {
                match chan_reader.next() {
                    Ok(Some(f)) if f.kind == MessageType::InputControl => session.receive(&f.payload),
                    Ok(Some(f)) if f.kind == MessageType::InputEvent => session.receive_event(&f.payload),
                    Ok(Some(f)) if f.kind == MessageType::Bye => {
                        break format!("receiver: {}", decode_json::<Bye>(&f.payload).unwrap_or_default().reason);
                    }
                    Ok(Some(_)) => {}
                    Ok(None) => break "input channel closed by the receiver".to_string(),
                    Err(e) => break format!("input channel read: {e}"),
                }
            };
            *route.lock().unwrap() = None;
            session.set_channel(None);
            *ended.lock().unwrap() = Some(reason);
        }).map_err(|e| e.to_string())?;
    }
    {
        let (ended, tx) = (ended.clone(), conn.sender());
        let mut reader = reader;
        thread::Builder::new().name("as-read".into()).spawn(move || {
            let reason = loop {
                match reader.next() {
                    Ok(Some(f)) => match f.kind {
                        MessageType::Ping => tx.send(&Frame::new(MessageType::Pong, f.payload)),
                        MessageType::Bye => break format!("receiver: {}", decode_json::<Bye>(&f.payload).unwrap_or_default().reason),
                        _ => {}
                    },
                    Ok(None) => break "receiver closed the connection".to_string(),
                    Err(e) => break format!("read: {e}"),
                }
            };
            *ended.lock().unwrap() = Some(reason);
        }).map_err(|e| e.to_string())?;
    }

    // The capture runs while sharing is on; a failure to start it ends the session rather than leaving it idle.
    let mut capture: Option<Box<dyn std::any::Any + Send>> = None;
    if hook.settings.mode != afterscreen_input::InputSharingMode::Off {
        match (hook.start)(session.clone()) {
            Ok(c) => { capture = Some(c); session.set_capture_running(true); }
            Err(e) => return Err(format!("input capture not started: {e}")),
        }
    }
    let started = Instant::now();
    let mut last_tick = Instant::now();
    let reason = loop {
        if stop.load(Ordering::Relaxed) { break "stopped".to_string(); }
        if let Some(d) = opts.duration { if started.elapsed() >= d { break "duration elapsed".to_string(); } }
        if let Some(r) = ended.lock().unwrap().clone() { break r; }
        if last_tick.elapsed() >= Duration::from_secs(1) {
            last_tick = Instant::now();
            session.tick();
            // The receiver drops a main connection that is silent for 4 s; a stream pings every second too.
            conn.send(&Frame::new(MessageType::Ping, (started.elapsed().as_millis() as u64).to_le_bytes().to_vec()));
        }
        thread::sleep(Duration::from_millis(50));
    };
    drop(capture.take()); // releases the keyboard and mouse
    session.set_capture_running(false);
    session.set_channel(None);
    conn.send(&Frame::new(MessageType::Bye, encode_json(&Bye { reason: "input-only done".into(), ..Default::default() })));
    conn.close_after_flush("done");
    Ok(StreamSummary { ended_by: reason, ..Default::default() })
}

pub fn stream(a: Admitted, opts: &StreamOptions, stop: Arc<AtomicBool>) -> Result<StreamSummary, StreamError> {
    let Admitted { conn, reader, welcome, pairing_key } = a;
    let target = Target::parse(&opts.connector).map_err(|e| StreamError::Capture(CaptureError::DBus(e)))?;
    let gpu_sink: Option<Arc<GpuSink>> = if opts.gpu && std::env::var_os("AFTERSCREEN_NO_GPU").is_none() {
        match GpuSink::new() {
            Ok(s) => { println!("GPU tile path on {}", s.device_name()); Some(s) }
            Err(e) => { println!("GPU tile path unavailable ({e}); using the CPU path"); None }
        }
    } else { None };
    let dyn_sink: Option<Arc<dyn SnapshotSink>> = gpu_sink.clone().map(|s| s as Arc<dyn SnapshotSink>);
    let cap = MonitorCapture::start_target_with(target, opts.fps.clamp(24.0, 240.0) as u32, CursorMode::Metadata, dyn_sink)?;
    let first = cap.next_frame(Duration::from_secs(5))?;
    // Snapshot frames carry a token and no pixels; without one (no DMA-BUF), the CPU path runs.
    let gpu_mode = gpu_sink.is_some() && first.token.is_some();
    if gpu_sink.is_some() && !gpu_mode { println!("no DMA-BUF capture; using the CPU path"); }
    let mut ref_snap: Option<usize> = None;
    let (w, h) = (first.width as i32, first.height as i32);
    let fps = opts.fps.clamp(24.0, 240.0);

    let local = conn.local_addr().ok().map(|s| s.ip());
    let (kind, iface) = local.map(link::kind_of).unwrap_or((LinkKind::Unsupported, None));

    // The video layer: 40% of the link, 20..200 Mbps (Mac `PathPolicy.bitrate`).
    let video_bitrate = ((opts.capacity_gbps * 0.4e9) as i64).clamp(20_000_000, 200_000_000);
    let mut venc: Option<HevcEncoder> = None;
    let mut ten_bit = true;
    if opts.path != PathChoice::Tile {
        // Main 10 where the receiver decodes it (no gradient banding); plain Main (8-bit) otherwise.
        // AFTERSCREEN_MAIN8=1 forces 8-bit to test that path.
        ten_bit = welcome.hevc_main10_decode && std::env::var_os("AFTERSCREEN_MAIN8").is_none();
        if welcome.hevc_decode {
            let made = VaDevice::open_intel().and_then(|d| HevcEncoder::new(Arc::new(d),
                EncoderConfig { width: w as u32, height: h as u32, fps: fps as u32, bitrate_bps: video_bitrate as u32, qp: Some(START_QP), ten_bit }));
            match made {
                Ok(e) => venc = Some(e),
                Err(e) => println!("hybrid path unavailable ({e}); using tiles only"),
            }
        } else {
            println!("the receiver cannot decode HEVC; using tiles only");
        }
    }
    let hybrid = venc.is_some();
    let config = StreamConfig {
        path: if hybrid { StreamPath::Hybrid } else { StreamPath::Tile },
        stream_pixels: PixelSize::new(w, h),
        video: hybrid.then(|| VideoLayer { codec: VideoCodec::Hevc, pixels: PixelSize::new(w, h), bitrate: video_bitrate, ten_bit }),
        link_kind: kind,
        test: false,
        frame_rate: fps,
    };
    let mut rec: Option<std::io::BufWriter<std::fs::File>> = opts.record.as_ref().and_then(|p| match std::fs::File::create(p) {
        Ok(f) => { println!("recording the picture messages to {p}"); Some(std::io::BufWriter::new(f)) }
        Err(e) => { println!("cannot record to {p}: {e}"); None }
    });
    emit(&conn, &mut rec, Frame::new(MessageType::Config, encode_json(&config)));
    // Receiver 8-bit step smoothing level: Normal, as the Windows sender starts with.
    conn.send(&Frame::new(MessageType::Deband, vec![afterscreen_protocol::receiver_messages::Deband::Normal as u8]));
    let required = cable_score::required_gbps(Some(&config));
    if opts.verbose {
        println!("config: {} {w}x{h} @ {fps} fps, link {kind:?} on {:?}, needs {:.2} Gbps, link measured {:.2} Gbps{}",
            if hybrid { if ten_bit { "hybrid (HEVC Main10)" } else { "hybrid (HEVC Main, 8-bit)" } } else { "tile" }, iface, required, opts.capacity_gbps,
            if hybrid { format!(", video {:.0} Mbps", video_bitrate as f64 / 1e6) } else { String::new() });
    }
    let geometry = TileGeometry::new(w, h);
    let key_requested = Arc::new(AtomicBool::new(false));

    // Cursor: its own connection when the receiver offers one, so a busy picture never delays it.
    let cursor_stop = Arc::new(AtomicBool::new(false));
    // Where sound goes: the cursor channel when there is one (never behind picture data), else the main link.
    let audio_route: Arc<Mutex<Option<afterscreen_transport::SendHandle>>> = Arc::new(Mutex::new(None));
    crate::sound::restore_leftover();
    // Input sharing: signed with the session's secret, over a cursor channel that proved it.
    let input_route: Arc<Mutex<Option<afterscreen_transport::SendHandle>>> = Arc::new(Mutex::new(None));
    let input_secret: Option<Vec<u8>> = welcome.handover_token.as_deref().map(|t| handover::secret(pairing_key.as_deref(), t));
    let input_session: Option<Arc<InputSession>> = opts.input.as_ref().map(|h| {
        let sink = ChannelSink { route: input_route.clone(), platform: h.platform.clone(), verbose: opts.verbose };
        let session = Arc::new(InputSession::new(Box::new(sink), h.settings, welcome.plays_input()));
        attach_remote_playback(&session, h, opts.verbose);
        session
    });
    // The capture runs while sharing is on, and is started and stopped as the settings change
    let input_capture: Arc<Mutex<Option<Box<dyn std::any::Any + Send>>>> = Arc::new(Mutex::new(None));
    let apply_input: Option<Arc<dyn Fn(InputSettings) + Send + Sync>> = match (&opts.input, &input_session) {
        (Some(h), Some(sess)) => {
            let (start, sess, capture, plays) = (h.start.clone(), sess.clone(), input_capture.clone(), welcome.plays_input());
            Some(Arc::new(move |settings: InputSettings| {
                sess.update(settings);
                let mut cap = capture.lock().unwrap_or_else(|e| e.into_inner());
                if settings.mode == afterscreen_input::InputSharingMode::Off {
                    drop(cap.take());
                    sess.set_capture_running(false);
                } else if !plays {
                    println!("input sharing: the receiver does not play input");
                } else if cap.is_none() {
                    match start(sess.clone()) {
                        Ok(c) => { *cap = Some(c); sess.set_capture_running(true); }
                        Err(e) => println!("input sharing: capture not started ({e})"),
                    }
                }
            }))
        }
        _ => None,
    };
    let file_settings = |f: &std::path::Path| std::fs::read_to_string(f).ok().and_then(|t| InputSettings::from_line(&t).ok());
    if let (Some(apply), Some(h)) = (&apply_input, &opts.input) {
        apply(h.file.as_deref().and_then(file_settings).unwrap_or(h.settings));
    }
    let input_thread = match (&apply_input, opts.input.as_ref().and_then(|h| h.file.clone())) {
        (Some(apply), Some(file)) => {
            let (apply, stop) = (apply.clone(), cursor_stop.clone());
            let mut last = std::fs::read_to_string(&file).ok().and_then(|t| InputSettings::from_line(&t).ok());
            Some(thread::Builder::new().name("as-input-settings".into()).spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    if let Some(now) = std::fs::read_to_string(&file).ok().and_then(|t| InputSettings::from_line(&t).ok()) {
                        if last != Some(now) { last = Some(now); apply(now); }
                    }
                    for _ in 0..5 { if stop.load(Ordering::Relaxed) { return; } thread::sleep(Duration::from_millis(100)); }
                }
            }).expect("spawn input settings"))
        }
        _ => None,
    };
    let remote_thread = match (&input_session, opts.input.as_ref().and_then(|h| h.remote_file.clone().filter(|_| h.accept_remote))) {
        (Some(sess), Some(file)) => {
            let (sess, stop) = (sess.clone(), cursor_stop.clone());
            let wants = move || match std::fs::read_to_string(&file).ok().as_deref().map(str::trim) {
                Some("off") => Some(false),
                Some("on") => Some(true),
                _ => None,
            };
            Some(thread::Builder::new().name("as-remote-input-setting".into()).spawn(move || {
                let mut last = true;
                while !stop.load(Ordering::Relaxed) {
                    if let Some(now) = wants() {
                        if now != last { last = now; sess.set_accepts_remote(now); }
                    }
                    for _ in 0..5 { if stop.load(Ordering::Relaxed) { return; } thread::sleep(Duration::from_millis(100)); }
                }
            }).expect("spawn remote input setting"))
        }
        _ => None,
    };
    let cursor_thread = {
        let input_session = input_session.clone();
        let (input_route, input_secret) = (input_route.clone(), input_secret.clone());
        let (cursor_box, stop, main) = (cap.cursor.clone(), cursor_stop.clone(), conn.sender());
        let audio_route = audio_route.clone();
        let peer = conn.peer_addr().ok();
        let token = welcome.channel_token;
        let verbose = opts.verbose;
        let (sw, sh) = (w as f32, h as f32);
        thread::Builder::new().name("as-cursor".into()).spawn(move || {
            let mut chan = None;
            if token != 0 {
                if let Some(peer) = peer {
                    match Connection::from_addr(peer, Duration::from_secs(3)) {
                        Ok((c, mut r)) => {
                            if verbose { println!("cursor channel token {token} = {:02x?} to {peer}", afterscreen_protocol::wire::channel_token(token)); }
                            // Proven whenever the front end can switch sharing on later: a plain channel's input is dropped
                            let proven = input_session.as_ref().zip(input_secret.as_deref());
                            let hello = match proven {
                                Some((_, secret)) => ChannelHello::proven(secret, token, rand::random()),
                                None => ChannelHello::plain(token),
                            };
                            c.send(&Frame::new(MessageType::CursorChannel, hello.encode()));
                            if let (Some(sess), Some(secret), Some((nonce, _))) = (input_session.as_ref(), input_secret.as_deref(), hello.proof.as_ref()) {
                                *input_route.lock().unwrap() = Some(c.sender());
                                sess.set_channel(Some((secret, nonce)));
                            }
                            let reader_session = input_session.clone();
                            let reader_route = input_route.clone();
                            thread::spawn(move || {
                                let ended = || {
                                    *reader_route.lock().unwrap() = None;
                                    if let Some(s) = &reader_session { s.set_channel(None); }
                                };
                                loop {
                                    match r.next() {
                                        Ok(Some(f)) if f.kind == MessageType::InputControl => {
                                            if let Some(s) = &reader_session { s.receive(&f.payload); }
                                        }
                                        Ok(Some(f)) if f.kind == MessageType::InputEvent => {
                                            if let Some(s) = &reader_session { s.receive_event(&f.payload); }
                                        }
                                        Ok(Some(f)) if f.kind == MessageType::Bye => {
                                            println!("cursor channel: receiver sent Bye: {}", decode_json::<Bye>(&f.payload).unwrap_or_default().reason);
                                        }
                                        Ok(Some(_)) => {}
                                        Ok(None) => { println!("cursor channel: closed by receiver"); ended(); break; }
                                        Err(e) => { println!("cursor channel: read error {e}"); ended(); break; }
                                    }
                                }
                            });
                            if verbose { println!("cursor channel open"); }
                            chan = Some(c);
                        }
                        Err(e) => println!("cursor channel failed ({e}); cursor rides the main connection"),
                    }
                }
            }
            *audio_route.lock().unwrap() = Some(match &chan { Some(c) => c.sender(), None => main.clone() });
            let send = |f: Frame| match &chan { Some(c) => c.send(&f), None => main.send(&f) };
            let mut n = 0u64;
            let mut last_tick = Instant::now();
            // The compositor reports the pointer with the video frames, a few dozen times a second at best; the
            // devices' own movement fills in between (see `pointer_motion`)
            let motion = crate::pointer_motion::PointerMotion::start();
            if verbose { println!("cursor: pointer motion {}", if motion.is_some() { "read from the devices between the compositor's reports" } else { "not available, the compositor's reports only" }); }
            let mut predictor = crate::pointer_motion::PointerPredictor::new(sw, sh);
            let (mut shown, mut last_report) = (false, Instant::now());
            let mut guessed = 0u64;
            while !stop.load(Ordering::Relaxed) {
                if last_tick.elapsed() >= Duration::from_secs(1) {
                    last_tick = Instant::now();
                    if let Some(s) = &input_session { s.tick(); }
                }
                let fresh = shown && last_report.elapsed() < Duration::from_millis(250);
                let wait = if motion.is_some() && fresh { Duration::from_millis(8) } else { Duration::from_millis(100) };
                let update = cursor_box.wait(wait);
                let moved = motion.as_ref().map(|m| m.take()).unwrap_or((0.0, 0.0));
                let Some(u) = update else {
                    if fresh {
                        if let Some((x, y)) = predictor.moved(moved) {
                            send(Frame::new(MessageType::CursorPos, afterscreen_protocol::wire::cursor_pos(x / sw, y / sh, true)));
                            guessed += 1;
                        }
                    }
                    continue;
                };
                if u.visible { predictor.report(u.x, u.y, moved); } else { predictor.forget(); }
                shown = u.visible;
                last_report = Instant::now();
                if let Some(b) = &u.bitmap {
                    if let Some(png) = encode_png(b) {
                        if verbose { println!("cursor shape: {}x{} hotspot ({},{}) png {} bytes", b.width, b.height, b.hot_x, b.hot_y, png.len()); }
                        send(Frame::new(MessageType::CursorImage, afterscreen_protocol::wire::cursor_image(
                            b.width as i32, b.height as i32, b.hot_x, b.hot_y, &png)));
                    }
                }
                send(Frame::new(MessageType::CursorPos, afterscreen_protocol::wire::cursor_pos(u.x / sw, u.y / sh, u.visible)));
                n += 1;
                if verbose && n % 200 == 1 { println!("cursor: update {n} at ({:.3},{:.3}) visible={}", u.x / sw, u.y / sh, u.visible); }
            }
            if let Some(m) = &motion { m.stop(); }
            if verbose { println!("cursor: {n} updates sent, {guessed} in between from the devices"); }
        }).expect("spawn cursor")
    };

    // Panel brightness (opt-in): sent when it changes, so the receiver can follow the slider.
    let brightness_thread = (opts.brightness || opts.brightness_file.is_some()).then(|| {
        let (stop, tx) = (cursor_stop.clone(), conn.sender());
        let (initial, file) = (opts.brightness, opts.brightness_file.clone());
        thread::Builder::new().name("as-brightness".into()).spawn(move || {
            let mut last: Option<f64> = None;
            while !stop.load(Ordering::Relaxed) {
                let on = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok())
                    .map_or(initial, |t| t.trim() == "on");
                if !on { last = None; } // switched on again later: send the current level at once
                else if let Some(l) = crate::brightness::read_level() {
                    if last.map_or(true, |p| (p - l).abs() >= 0.005) {
                        last = Some(l);
                        tx.send(&Frame::new(MessageType::Brightness, wire::brightness_encode(wire::PanelLight { nits: None, level: l })));
                    }
                }
                for _ in 0..5 { if stop.load(Ordering::Relaxed) { return; } thread::sleep(Duration::from_millis(100)); }
            }
        }).expect("spawn brightness")
    });

    // Sound (opt-in, switchable while streaming): started and stopped as the setting changes.
    let sound_thread = (opts.sound || opts.sound_file.is_some()).then(|| {
        let (stop, route, initial, file) = (cursor_stop.clone(), audio_route.clone(), opts.sound, opts.sound_file.clone());
        let can = welcome.audio_playback;
        thread::Builder::new().name("as-sound".into()).spawn(move || {
            let mut sound: Option<crate::sound::Sound> = None;
            let mut said_no = false;
            while !stop.load(Ordering::Relaxed) {
                let on = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).map_or(initial, |t| t.trim() == "on");
                if on && sound.is_none() {
                    if !can { if !said_no { println!("sound: the receiver does not play sound"); said_no = true; } }
                    else if let Some(r) = route.lock().unwrap().clone() {
                        match crate::sound::Sound::start(r, true) {
                            Ok(s) => { println!("sound: sending (this PC's output is muted meanwhile)"); sound = Some(s); }
                            Err(e) => { if !said_no { println!("sound: cannot start ({e})"); said_no = true; } }
                        }
                    }
                } else if !on && sound.is_some() {
                    sound.take().unwrap().stop();
                    said_no = false;
                    println!("sound: stopped, this PC's output restored");
                }
                for _ in 0..5 { if stop.load(Ordering::Relaxed) { break; } thread::sleep(Duration::from_millis(100)); }
            }
            if let Some(s) = sound.take() { s.stop(); println!("sound: stopped, this PC's output restored"); }
        }).expect("spawn sound")
    });

    // Reader: answer pings, remember receiver stats, notice the end.
    let ended: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let rstats: Arc<Mutex<Option<ReceiverStats>>> = Arc::new(Mutex::new(None));
    {
        let (ended, rstats, tx, key_req) = (ended.clone(), rstats.clone(), conn.sender(), key_requested.clone());
        let mut reader = reader;
        thread::Builder::new().name("as-read".into()).spawn(move || {
            let reason = loop {
                match reader.next() {
                    Ok(Some(f)) => match f.kind {
                        MessageType::Ping => tx.send(&Frame::new(MessageType::Pong, f.payload)),
                        MessageType::KeyRequest => key_req.store(true, Ordering::Relaxed),
                        MessageType::Stats => {
                            if let Ok(s) = decode_json::<ReceiverStats>(&f.payload) {
                                *rstats.lock().unwrap() = Some(s);
                            }
                        }
                        MessageType::Bye => {
                            break format!("receiver: {}", decode_json::<Bye>(&f.payload).unwrap_or_default().reason);
                        }
                        _ => {}
                    },
                    Ok(None) => break "receiver closed the connection".to_string(),
                    Err(e) => break format!("read: {e}"),
                }
            };
            *ended.lock().unwrap() = Some(reason);
        }).expect("spawn reader");
    }

    let mut enc = TileEncoder::new();
    let mut metrics = crate::metrics::ProcessMetrics::new();
    let mut gated_window = 0u64;
    let mut extra = Extra::default();
    let mut notice = crate::quality_notice::QualityNotice::default();
    let mut zero_copy = std::env::var_os("AFTERSCREEN_NO_ZEROCOPY").is_none();
    // Mac PathPolicy budgets, in 64x64 tiles per frame interval (BC7 is one byte per pixel).
    let tile_bytes = 64.0 * 64.0;
    let per_frame = |gbps: f64| gbps * 1e9 / 8.0 / fps / tile_bytes;
    let settle_limit = (per_frame(opts.capacity_gbps) as usize).max(16);
    let bc7_motion_limit = (per_frame(opts.capacity_gbps * 0.5)) as usize;
    let mut last_raw = 0usize;
    let mut policy = CompressionPolicy { capacity_bits: opts.capacity_gbps * 1e9, fps, congested: 0 };
    let interval = Duration::from_secs_f64((1.0 / fps - 0.002).max(0.001));
    let started = Instant::now();
    let mut last_send = Instant::now() - interval;
    let mut last_ping = Instant::now();
    let mut last_take = Instant::now();
    let (mut video_bytes_w, mut last_qp_check, mut gated_at_check) = (0u64, Instant::now(), 0u64);
    let mut last_stat = Instant::now();
    let (mut frame_index, mut sent, mut gated, mut captured) = (0u32, 0u64, 0u64, 0u64);
    let (mut sent_w, mut cap_w, mut enc_ms_w, mut dirty_w, mut raw_w, mut wire_w, mut n_enc) = (0u64, 0u64, 0.0f64, 0usize, 0usize, 0usize, 0u64);
    let mut total_bytes = 0u64;
    let mut prev_retrans = 0u32;
    let mut prev_segs = 0u32;
    let mut pending = Some(first);
    let mut queue_was_full = false;

    let reason = loop {
        if stop.load(Ordering::Relaxed) { break "stopped".to_string(); }
        if let Some(d) = opts.duration { if started.elapsed() >= d { break "duration elapsed".to_string(); } }
        if let Some(r) = ended.lock().unwrap().clone() { break r; }
        if conn.is_closed() { break format!("connection closed: {}", conn.close_reason().unwrap_or_default()); }

        // Quantiser follows the link: up when the video exceeds its share of it or sends queue up, down
        // when there is room. Fixed per picture, so no tile-sized steps.
        if let Some(v) = venc.as_mut() {
            let dt = last_qp_check.elapsed().as_secs_f64();
            if dt >= 1.0 {
                let vbps = video_bytes_w as f64 * 8.0 / dt;
                let budget = opts.capacity_gbps * 0.4e9;
                let q = v.qp();
                if gated > gated_at_check || vbps > budget {
                    v.set_qp((q + 2).min(MAX_QP));
                } else if vbps < budget * 0.5 && q > MIN_QP {
                    v.set_qp(q - 1);
                }
                if notice.update(crate::quality_notice::share(v.qp(), START_QP, MAX_QP)) { extra.notice = true; }
                if opts.verbose && v.qp() != q {
                    println!("video qp {} -> {} (video {:.0} Mbit/s of {:.0} budget)", q, v.qp(), vbps / 1e6, budget / 1e6);
                }
                video_bytes_w = 0;
                gated_at_check = gated;
                last_qp_check = Instant::now();
            }
        }

        let now = Instant::now();
        if now.duration_since(last_ping) >= Duration::from_secs(1) {
            last_ping = now;
            conn.send(&Frame::new(MessageType::Ping, (started.elapsed().as_millis() as u64).to_le_bytes().to_vec()));
        }

        // Pace start to start: the encode time counts inside the interval, and the frame taken after
        // the wait is the newest one.
        if pending.is_none() {
            let since = last_send.elapsed();
            if since < interval { thread::sleep(interval - since); }
        }
        let frame = match pending.take() {
            Some(f) => f,
            None => match cap.next_frame(Duration::from_millis(if enc.lossy_tiles() > 0 { 15 } else { 100 })) {
                Ok(f) => f,
                Err(CaptureError::NoFrame(_)) => {
                    // A still screen makes no frames: settle lossy tiles from the reference.
                    if conn.queued_frames() < 2 && conn.queued_messages() < 4 {
                        let now_s = started.elapsed().as_secs_f64();
                        let refined = if gpu_mode {
                            match (ref_snap, gpu_sink.as_ref()) {
                                (Some(rs), Some(sink)) => enc.refine_marks(now_s, settle_limit).and_then(|(g, marks)|
                                    crate::gpu_path::encode_frame(sink, rs, &g, frame_index, &marks, Compression::None)),
                                _ => None,
                            }
                        } else { enc.refine(frame_index, now_s, settle_limit, Compression::None) };
                        if let Some(e) = refined {
                            raw_w += e.raw_bytes; wire_w += e.wire_bytes;
                            emit(&conn, &mut rec, Frame::new(MessageType::TileFrame, e.payload));
                            frame_index = frame_index.wrapping_add(1);
                            sent += 1; sent_w += 1;
                            last_send = Instant::now();
                        }
                    }
                    stats_tick(&conn, opts, &mut last_stat, &rstats, &config, required, &mut sent_w, &mut cap_w, &mut enc_ms_w, &mut dirty_w, &mut raw_w, &mut wire_w, &mut n_enc, &mut prev_retrans, &mut prev_segs, gated, &mut total_bytes, enc.lossy_tiles(), iface.as_deref(), &mut metrics, &mut gated_window, hybrid.then_some(video_bitrate), &mut extra);
                    continue;
                }
                Err(e) => break format!("capture: {e}"),
            },
        };
        captured += 1 + frame.skipped;
        cap_w += 1 + frame.skipped;
        // A frame overwritten while we were on schedule is the compositor making more than `fps` a second
        // (Mutter ignores the requested maximum), not a loss. Only frames lost while the loop ran late count
        // as dropped, which is what the Mac sender's capture (limited to the stream rate) would report.
        if last_take.elapsed() > interval.mul_f64(1.5) { extra.dropped += frame.skipped; }
        last_take = Instant::now();

        // Gate (Mac FrameGate): never queue behind a busy link; the encoder's reference stays put, so
        // what changed meanwhile is sent with the next frame.
        // A hybrid frame is two pictures (video, then tiles), so the limits are doubled.
        let (max_pictures, max_messages) = if hybrid { (4, 8) } else { (2, 4) };
        let busy = conn.queued_frames() >= max_pictures || conn.queued_messages() >= max_messages;
        if busy {
            if let (Some(tok), Some(sink)) = (frame.token, gpu_sink.as_ref()) { sink.with(|t| t.release(tok as usize)); }
            gated += 1;
            queue_was_full = true;
            thread::sleep(Duration::from_millis(2));
            continue;
        }
        let t = Instant::now();
        last_send = t;
        let congested = std::mem::take(&mut queue_was_full);
        let compression = policy.next(last_raw, congested);
        let p = Policy { congested, bc7_motion_limit, settle_limit };
        let now_s = started.elapsed().as_secs_f64();
        let cur_snap = frame.token.map(|t| t as usize);
        let r = match (cur_snap, gpu_sink.as_ref()) {
            (Some(cur), Some(sink)) => {
                // Which tiles changed: the GPU compares this snapshot with the reference one.
                let td = Instant::now();
                let flags = match ref_snap {
                    None => vec![true; geometry.tile_count()],
                    Some(rs) => match sink.with(|t| t.diff(cur, rs)) {
                        Some(Ok(f)) => f,
                        other => {
                            println!("GPU diff failed ({:?}); dropping the frame", other.map(|r| r.err()));
                            sink.with(|t| t.release(cur));
                            continue;
                        }
                    },
                };
                extra.diff_ms += td.elapsed().as_secs_f64() * 1000.0;
                // Classify without pixels, then encode what is sent: BC7 on the GPU.
                let tt = Instant::now();
                let cls = enc.classify_external(geometry, flags, now_s, p, hybrid);
                let tile = crate::gpu_path::encode_frame(sink, cur, &geometry, frame_index, &cls.marks, compression);
                extra.tile_ms += tt.elapsed().as_secs_f64() * 1000.0;
                afterscreen_tiles::Adaptive { frame: tile, moving: cls.moving, changed: cls.changed }
            }
            _ => {
                let pic = Picture::new(&frame.data, frame.width, frame.height, frame.stride);
                enc.encode_adaptive_nocommit(&pic, frame_index, now_s, p, compression, hybrid)
            }
        };
        // Video first: the tile frame that masks tiles with it must find the picture already there.
        let mut video_sent = false;
        if hybrid && r.moving > 0 {
            let key = key_requested.swap(false, Ordering::Relaxed);
            let v = venc.as_mut().expect("hybrid has an encoder");
            let tv = Instant::now();
            // Straight from the capture's DMA-BUF when there is one; the CPU upload is the fallback.
            let from_dma = if zero_copy {
                frame.dma.as_ref().map(|d| v.encode_dmabuf(&DmaBufDesc {
                    fd: std::os::fd::AsRawFd::as_raw_fd(&d.fd), id: d.id, width: frame.width as u32, height: frame.height as u32,
                    stride: d.stride, offset: d.offset, size: d.size, modifier: d.modifier,
                }, key))
            } else { None };
            let vf = match from_dma {
                Some(Ok(f)) => f,
                other => {
                    if let Some(Err(e)) = other {
                        println!("DMA-BUF import failed ({e}); copying through the CPU from now on");
                        zero_copy = false;
                    }
                    let r = match (cur_snap, gpu_sink.as_ref()) {
                        (Some(cur), Some(sink)) => sink.with(|t| v.encode(t.pixels(cur), frame.stride, key)).expect("tiler"),
                        _ => v.encode(&frame.data, frame.stride, key),
                    };
                    match r {
                        Ok(f) => f,
                        Err(e) => break format!("video encode: {e}"),
                    }
                }
            };
            if vf.keyframe {
                let sets = v.parameter_sets();
                let refs: Vec<&[u8]> = sets.iter().map(|x| x.as_slice()).collect();
                emit(&conn, &mut rec, Frame::new(MessageType::VideoParams, wire::video_params(VideoCodec::Hevc, &refs)));
            }
            extra.gpu_ms += tv.elapsed().as_secs_f64() * 1000.0;
            extra.video_ms += tv.elapsed().as_secs_f64() * 1000.0;
            video_bytes_w += vf.avcc.len() as u64;
            emit(&conn, &mut rec, Frame::new(MessageType::VideoFrame, wire::video_frame(vf.keyframe, &vf.avcc)));
            video_sent = true;
        }
        let mut sent_something = video_sent;
        let changed_tiles = r.changed;
        if let Some(e) = r.frame {
            raw_w += e.raw_bytes;
            wire_w += e.wire_bytes;
            last_raw = e.raw_bytes;
            emit(&conn, &mut rec, Frame::new(MessageType::TileFrame, e.payload));
            sent_something = true;
        } else if video_sent {
            // The video frame is shown by a tile frame; nothing to add, so it only presents.
            emit(&conn, &mut rec, Frame::new(MessageType::TileFrame, tile_frame::empty(frame_index, &geometry)));
        }
        // The reference becomes this capture, without a copy.
        match (cur_snap, gpu_sink.as_ref()) {
            (Some(cur), Some(sink)) => {
                enc.end_external();
                if let Some(old) = ref_snap.replace(cur) { sink.with(|t| t.release(old)); }
            }
            _ => enc.adopt(frame.data, frame.stride),
        }
        if sent_something {
            dirty_w += changed_tiles;
            enc_ms_w += t.elapsed().as_secs_f64() * 1000.0;
            n_enc += 1;
            frame_index = frame_index.wrapping_add(1);
            sent += 1;
            sent_w += 1;
        }
        let pass_ms = t.elapsed().as_secs_f64() * 1000.0;
        extra.work_ms += pass_ms;
        extra.passes += 1;
        if pass_ms > extra.worst_ms { extra.worst_ms = pass_ms; }
        if pass_ms > interval.as_secs_f64() * 1000.0 { extra.slow += 1; }
        stats_tick(&conn, opts, &mut last_stat, &rstats, &config, required, &mut sent_w, &mut cap_w, &mut enc_ms_w, &mut dirty_w, &mut raw_w, &mut wire_w, &mut n_enc, &mut prev_retrans, &mut prev_segs, gated, &mut total_bytes, enc.lossy_tiles(), iface.as_deref(), &mut metrics, &mut gated_window, hybrid.then_some(video_bitrate), &mut extra);
    };

    if let Some(w) = rec.as_mut() { use std::io::Write; let _ = w.flush(); }
    // Input comes back to this PC first, with the channel still up to tell the receiver
    cursor_stop.store(true, Ordering::Relaxed);
    if let Some(t) = input_thread { let _ = t.join(); }
    if let Some(t) = remote_thread { let _ = t.join(); }
    drop(input_capture.lock().unwrap_or_else(|e| e.into_inner()).take());
    if let Some(s) = &input_session { s.stop(); }
    let _ = cursor_thread.join();
    if let Some(t) = brightness_thread { let _ = t.join(); }
    if let Some(t) = sound_thread { let _ = t.join(); }
    conn.send(&Frame::new(MessageType::Bye, encode_json(&Bye { reason: "stream ended".into(), ..Default::default() })));
    conn.close_after_flush("stream ended");
    let _ = captured;
    Ok(StreamSummary { frames_sent: sent, frames_gated: gated, bytes_sent: total_bytes, ended_by: reason })
}


#[allow(clippy::too_many_arguments)]
fn stats_tick(
    conn: &Connection, opts: &StreamOptions, last: &mut Instant, rstats: &Arc<Mutex<Option<ReceiverStats>>>,
    config: &StreamConfig, required: f64,
    sent_w: &mut u64, cap_w: &mut u64, enc_ms: &mut f64, dirty: &mut usize, raw: &mut usize, wire: &mut usize,
    n_enc: &mut u64, prev_retrans: &mut u32, prev_segs: &mut u32, gated: u64, total: &mut u64, lossy: usize, iface: Option<&str>, metrics: &mut crate::metrics::ProcessMetrics, gated_window: &mut u64, video_target: Option<i64>, extra: &mut Extra,
) {
    let dt = last.elapsed().as_secs_f64();
    if dt < 1.0 { return; }
    *last = Instant::now();
    let tcp = conn.tcp_stats();
    let (rtt_ms, retrans_pct, jitter_ms) = match tcp {
        Some(t) => {
            let dr = t.retrans_total.wrapping_sub(*prev_retrans);
            let ds = t.segs_out.wrapping_sub(*prev_segs).max(1);
            *prev_retrans = t.retrans_total;
            *prev_segs = t.segs_out;
            (t.rtt_us as f64 / 1000.0, dr as f64 * 100.0 / ds as f64, t.rtt_var_us as f64 / 1000.0)
        }
        None => (0.0, 0.0, 0.0),
    };
    let bytes = conn.take_bytes_sent();
    *total += bytes;
    let bps = bytes as f64 * 8.0 / dt;
    let (cpu, mem) = metrics.sample();
    let gpu_real = metrics.gpu_percent();
    let n = (*n_enc).max(1) as f64;
    let total_tiles = ((config.stream_pixels.width + 63) / 64) * ((config.stream_pixels.height + 63) / 64);
    let stats = SenderStats {
        interface: iface.map(str::to_string),
        capacity_gbps: Some(opts.capacity_gbps),
        throughput_bits_per_second: bps,
        latency_ms: Some(rtt_ms),
        jitter_ms,
        retransmit_percent: retrans_pct,
        cable_score: Some(cable_score::score(retrans_pct, jitter_ms, Some(opts.capacity_gbps), required)),
        capture_fps: *cap_w as f64 / dt,
        sent_fps: *sent_w as f64 / dt,
        dirty_percent: *dirty as f64 / n / total_tiles.max(1) as f64 * 100.0,
        // 0 = no tile data this second; the HUD then shows a dash.
        compression_ratio: if *wire > 0 && *raw > 0 { *raw as f64 / *wire as f64 } else { 0.0 },
        encode_ms: *enc_ms / n,
        lossy_tiles: lossy as i32,
        // The receiver reads a missing value as "the video encoder failed, tiles instead".
        video_bitrate: video_target,
        congestion_notice: std::mem::take(&mut extra.notice).then_some(true),
        language: opts.language.map(str::to_string),
        dropped_per_minute: (extra.dropped as f64 / dt * 60.0).round() as i32,
        // The kernel's per-process engine busy time; the time spent in video work where it is not published.
        gpu_percent: gpu_real.unwrap_or_else(|| (extra.gpu_ms / (dt * 1000.0) * 100.0).clamp(0.0, 100.0)),
        cpu_percent: cpu,
        memory_bytes: mem,
        ..Default::default()
    };
    conn.send(&Frame::new(MessageType::SenderStats, encode_json(&stats)));
    if opts.verbose {
        let r = rstats.lock().unwrap().clone();
        println!("cap {:5.1} fps  sent {:5.1} fps  enc {:5.1} ms  dirty {:5.1}%  {:6.1} Mbit/s  cpu {:.0}%  gpu {:.0}%  drop {}/min  pass {:.1}/{:.0} ms (diff {:.1} tiles {:.1} video {:.1}) slow {}  rtt {:.2} ms  retrans {:.2}%  gated {}  lossy {}{}",
            stats.capture_fps, stats.sent_fps, stats.encode_ms, stats.dirty_percent, bps / 1e6, cpu, stats.gpu_percent, stats.dropped_per_minute,
            extra.work_ms / extra.passes.max(1) as f64, extra.worst_ms, extra.diff_ms / extra.passes.max(1) as f64,
            extra.tile_ms / extra.passes.max(1) as f64, extra.video_ms / extra.passes.max(1) as f64, extra.slow, rtt_ms, retrans_pct, gated, lossy,
            r.map(|r| format!("  | recv {:.1} fps, shown {:.1} fps, upload {:.1} ms", r.received_fps, r.displayed_fps, r.upload_ms)).unwrap_or_default());
    }
    *gated_window = gated;
    extra.dropped = 0;
    extra.gpu_ms = 0.0;
    extra.work_ms = 0.0; extra.worst_ms = 0.0; extra.slow = 0; extra.passes = 0;
    extra.diff_ms = 0.0; extra.video_ms = 0.0; extra.tile_ms = 0.0;
    *sent_w = 0; *cap_w = 0; *enc_ms = 0.0; *dirty = 0; *raw = 0; *wire = 0; *n_enc = 0;
}

fn encode_png(b: &CursorBitmap) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, b.width, b.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().ok()?;
    w.write_image_data(&b.rgba).ok()?;
    w.finish().ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_values_are_the_receivers_raw_values() {
        assert_eq!(language_value("korean"), Ok(Some("korean")));
        assert_eq!(language_value("ko"), Ok(Some("korean")));
        assert_eq!(language_value("English"), Ok(Some("english")));
        assert_eq!(language_value("off"), Ok(None));
        assert!(language_value("klingon").is_err());
    }

    #[test]
    fn the_language_travels_in_the_sender_stats() {
        let s = SenderStats { language: Some("korean".into()), ..Default::default() };
        let j: serde_json::Value = serde_json::from_slice(&encode_json(&s)).unwrap();
        assert_eq!(j["language"], "korean");
        assert!(serde_json::to_value(SenderStats::default()).unwrap().get("language").is_none());
    }
}
