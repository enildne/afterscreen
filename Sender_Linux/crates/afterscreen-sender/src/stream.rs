//! Tile-only streaming: capture, encode changed tiles, send; keep the receiver informed.

use crate::link;
use crate::session::Admitted;
use afterscreen_transport::Connection;
use afterscreen_capture::cursor::CursorBitmap;
use afterscreen_capture::mutter::{CursorMode, MonitorCapture, Target};
use afterscreen_capture::CaptureError;
use afterscreen_protocol::cable_score;
use afterscreen_protocol::framing::{Frame, MessageType};
use afterscreen_protocol::messages::*;
use afterscreen_protocol::receiver_messages::ReceiverStats;
use afterscreen_tiles::{Compression, Frame as Picture, Policy, TileEncoder};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub struct StreamOptions {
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

pub fn stream(a: Admitted, opts: &StreamOptions, stop: Arc<AtomicBool>) -> Result<StreamSummary, StreamError> {
    let Admitted { conn, reader, welcome } = a;
    let target = Target::parse(&opts.connector).map_err(|e| StreamError::Capture(CaptureError::DBus(e)))?;
    let cap = MonitorCapture::start_target(target, opts.fps.clamp(24.0, 240.0) as u32, CursorMode::Metadata)?;
    let first = cap.next_frame(Duration::from_secs(5))?;
    let (w, h) = (first.width as i32, first.height as i32);
    let fps = opts.fps.clamp(24.0, 240.0);

    let local = conn.local_addr().ok().map(|s| s.ip());
    let (kind, iface) = local.map(link::kind_of).unwrap_or((LinkKind::Unsupported, None));
    let config = StreamConfig {
        path: StreamPath::Tile,
        stream_pixels: PixelSize::new(w, h),
        video: None,
        link_kind: kind,
        test: false,
        frame_rate: fps,
    };
    conn.send(&Frame::new(MessageType::Config, encode_json(&config)));
    let required = cable_score::required_gbps(Some(&config));
    if opts.verbose {
        println!("config: tile {w}x{h} @ {fps} fps, link {kind:?} on {:?}, needs {:.2} Gbps, link measured {:.2} Gbps",
            iface, required, opts.capacity_gbps);
    }

    // Cursor: its own connection when the receiver offers one, so a busy picture never delays it.
    let cursor_stop = Arc::new(AtomicBool::new(false));
    let cursor_thread = {
        let (cursor_box, stop, main) = (cap.cursor.clone(), cursor_stop.clone(), conn.sender());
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
                            c.send(&Frame::new(MessageType::CursorChannel, afterscreen_protocol::wire::channel_token(token)));
                            thread::spawn(move || {
                                loop {
                                    match r.next() {
                                        Ok(Some(f)) if f.kind == MessageType::Bye => {
                                            println!("cursor channel: receiver sent Bye: {}", decode_json::<Bye>(&f.payload).unwrap_or_default().reason);
                                        }
                                        Ok(Some(_)) => {}
                                        Ok(None) => { println!("cursor channel: closed by receiver"); break; }
                                        Err(e) => { println!("cursor channel: read error {e}"); break; }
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
            let send = |f: Frame| match &chan { Some(c) => c.send(&f), None => main.send(&f) };
            let mut n = 0u64;
            while !stop.load(Ordering::Relaxed) {
                let Some(u) = cursor_box.wait(Duration::from_millis(100)) else { continue };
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
            if verbose { println!("cursor: {n} updates sent"); }
        }).expect("spawn cursor")
    };

    // Reader: answer pings, remember receiver stats, notice the end.
    let ended: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let rstats: Arc<Mutex<Option<ReceiverStats>>> = Arc::new(Mutex::new(None));
    {
        let (ended, rstats, tx) = (ended.clone(), rstats.clone(), conn.sender());
        let mut reader = reader;
        thread::Builder::new().name("as-read".into()).spawn(move || {
            let reason = loop {
                match reader.next() {
                    Ok(Some(f)) => match f.kind {
                        MessageType::Ping => tx.send(&Frame::new(MessageType::Pong, f.payload)),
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
                        if let Some(e) = enc.refine(frame_index, started.elapsed().as_secs_f64(), settle_limit, Compression::None) {
                            raw_w += e.raw_bytes; wire_w += e.wire_bytes;
                            conn.send(&Frame::new(MessageType::TileFrame, e.payload));
                            frame_index = frame_index.wrapping_add(1);
                            sent += 1; sent_w += 1;
                            last_send = Instant::now();
                        }
                    }
                    stats_tick(&conn, opts, &mut last_stat, &rstats, &config, required, &mut sent_w, &mut cap_w, &mut enc_ms_w, &mut dirty_w, &mut raw_w, &mut wire_w, &mut n_enc, &mut prev_retrans, &mut prev_segs, gated, &mut total_bytes, enc.lossy_tiles(), iface.as_deref(), &mut metrics, &mut gated_window);
                    continue;
                }
                Err(e) => break format!("capture: {e}"),
            },
        };
        captured += 1 + frame.skipped;
        cap_w += 1 + frame.skipped;

        // Gate (Mac FrameGate): never queue behind a busy link; the encoder's reference stays put, so
        // what changed meanwhile is sent with the next frame.
        let busy = conn.queued_frames() >= 2 || conn.queued_messages() >= 4;
        if busy {
            gated += 1;
            queue_was_full = true;
            thread::sleep(Duration::from_millis(2));
            continue;
        }
        let pic = Picture::new(&frame.data, frame.width, frame.height, frame.stride);
        let t = Instant::now();
        last_send = t;
        let congested = std::mem::take(&mut queue_was_full);
        let compression = policy.next(last_raw, congested);
        let p = Policy { congested, bc7_motion_limit, settle_limit };
        if let Some(e) = enc.encode_adaptive(&pic, frame_index, started.elapsed().as_secs_f64(), p, compression) {
            enc_ms_w += t.elapsed().as_secs_f64() * 1000.0;
            n_enc += 1;
            dirty_w += e.dirty_tiles;
            raw_w += e.raw_bytes;
            wire_w += e.wire_bytes;
            last_raw = e.raw_bytes;
            conn.send(&Frame::new(MessageType::TileFrame, e.payload));
            frame_index = frame_index.wrapping_add(1);
            sent += 1;
            sent_w += 1;
        }
        stats_tick(&conn, opts, &mut last_stat, &rstats, &config, required, &mut sent_w, &mut cap_w, &mut enc_ms_w, &mut dirty_w, &mut raw_w, &mut wire_w, &mut n_enc, &mut prev_retrans, &mut prev_segs, gated, &mut total_bytes, enc.lossy_tiles(), iface.as_deref(), &mut metrics, &mut gated_window);
    };

    cursor_stop.store(true, Ordering::Relaxed);
    let _ = cursor_thread.join();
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
    n_enc: &mut u64, prev_retrans: &mut u32, prev_segs: &mut u32, gated: u64, total: &mut u64, lossy: usize, iface: Option<&str>, metrics: &mut crate::metrics::ProcessMetrics, gated_window: &mut u64,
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
        compression_ratio: if *wire > 0 { *raw as f64 / *wire as f64 } else { 1.0 },
        encode_ms: *enc_ms / n,
        lossy_tiles: lossy as i32,
        dropped_per_minute: (gated.saturating_sub(*gated_window) as f64 / dt * 60.0).round() as i32,
        cpu_percent: cpu,
        memory_bytes: mem,
        ..Default::default()
    };
    conn.send(&Frame::new(MessageType::SenderStats, encode_json(&stats)));
    if opts.verbose {
        let r = rstats.lock().unwrap().clone();
        println!("cap {:5.1} fps  sent {:5.1} fps  enc {:5.1} ms  dirty {:5.1}%  {:6.1} Mbit/s  cpu {:.0}%  rtt {:.2} ms  retrans {:.2}%  gated {}  lossy {}{}",
            stats.capture_fps, stats.sent_fps, stats.encode_ms, stats.dirty_percent, bps / 1e6, cpu, rtt_ms, retrans_pct, gated, lossy,
            r.map(|r| format!("  | recv {:.1} fps, shown {:.1} fps, upload {:.1} ms", r.received_fps, r.displayed_fps, r.upload_ms)).unwrap_or_default());
    }
    *gated_window = gated;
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
