//! System sound for the receiver: what the default output plays, read from the sink's monitor
//! through PipeWire as 48 kHz stereo 16-bit PCM and handed out in 10 ms packets, one per 10 ms.
//!
//! The monitor carries the signal before the sink's volume and mute, so the local output can be
//! muted while the receiver plays it (verified: a muted sink still delivers full-level samples).

use crate::CaptureError;
use pipewire as pw;
use pw::spa;
use spa::pod::Pod;
use std::collections::VecDeque;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const RATE: u32 = 48_000;
pub const CHANNELS: u32 = 2;
/// 10 ms of audio per packet, the size the receiver's jitter buffer expects.
pub const PACKET_FRAMES: usize = 480;
const PACKET_DURATION: Duration = Duration::from_millis(10);
/// About 30 ms in front before the first packet leaves (the receiver's own target).
const PREBUFFER: usize = 3;
/// More than this waiting means the consumer fell behind; the oldest sound is dropped.
const MAX_QUEUED: usize = 40;

/// Cuts a stream of interleaved samples into whole packets.
#[derive(Default)]
pub struct Packetizer {
    pending: Vec<i16>,
}

impl Packetizer {
    pub fn push(&mut self, samples: &[i16]) -> Vec<Vec<i16>> {
        self.pending.extend_from_slice(samples);
        let n = PACKET_FRAMES * CHANNELS as usize;
        let whole = self.pending.len() / n * n;
        let out: Vec<Vec<i16>> = self.pending[..whole].chunks(n).map(|c| c.to_vec()).collect();
        self.pending.drain(..whole);
        out
    }
}

/// Emits queued packets one per packet duration. PipeWire hands over sound in bursts; passing them on
/// as they come makes the receiver's buffer swing between catching up and holding back, which sounds
/// like pitch wobble (the Windows sender found the same).
fn pace(rx: mpsc::Receiver<Vec<i16>>, mut emit: impl FnMut(Vec<i16>)) {
    let mut queue: VecDeque<Vec<i16>> = VecDeque::new();
    let mut started: Option<Instant> = None; // when the packet with index 0 was due
    let mut sent = 0u32;
    loop {
        // Take whatever has arrived; wait for more only when there is nothing to send.
        let wait = match started {
            Some(t0) if !queue.is_empty() => (t0 + PACKET_DURATION * sent).saturating_duration_since(Instant::now()),
            _ => Duration::from_millis(50),
        };
        match rx.recv_timeout(wait) {
            Ok(p) => queue.push_back(p),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        while let Ok(p) = rx.try_recv() { queue.push_back(p); }
        while queue.len() > MAX_QUEUED { queue.pop_front(); }
        match started {
            None if queue.len() >= PREBUFFER => { started = Some(Instant::now()); sent = 0; }
            None => continue,
            Some(_) if queue.is_empty() => {
                // Starved (nothing playing, or a stall): start over when sound returns.
                started = None;
                continue;
            }
            _ => {}
        }
        let t0 = started.unwrap();
        if Instant::now() + Duration::from_micros(500) >= t0 + PACKET_DURATION * sent {
            if let Some(p) = queue.pop_front() { emit(p); sent += 1; }
            // Far behind schedule (a long stall inside emit): do not burst to catch up.
            if Instant::now() > t0 + PACKET_DURATION * sent + Duration::from_millis(100) { started = Some(Instant::now()); sent = 0; }
        }
    }
}

pub struct AudioCapture {
    stop: pw::channel::Sender<()>,
    threads: Vec<JoinHandle<()>>,
}

impl AudioCapture {
    /// Start reading the default output's monitor; `on_packet(rate, channels, samples)` gets 10 ms at a time.
    pub fn start(on_packet: impl FnMut(u32, u32, Vec<i16>) + Send + 'static) -> Result<AudioCapture, CaptureError> {
        let (tx, rx) = mpsc::channel::<Vec<i16>>();
        let (stop, stop_rx) = pw::channel::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), CaptureError>>();
        let pacer = {
            let mut on_packet = on_packet;
            thread::Builder::new().name("as-audio-pace".into()).spawn(move || pace(rx, |p| on_packet(RATE, CHANNELS, p)))
                .map_err(|e| CaptureError::PipeWire(e.to_string()))?
        };
        let pw_thread = thread::Builder::new().name("as-audio".into()).spawn(move || {
            if let Err(e) = run(tx, stop_rx, &ready_tx) { let _ = ready_tx.send(Err(e)); }
        }).map_err(|e| CaptureError::PipeWire(e.to_string()))?;
        ready_rx.recv().map_err(|_| CaptureError::PipeWire("audio thread died".into()))??;
        Ok(AudioCapture { stop, threads: vec![pw_thread, pacer] })
    }

    pub fn stop(mut self) {
        let _ = self.stop.send(());
        for t in self.threads.drain(..) { let _ = t.join(); }
    }
}

fn run(tx: mpsc::Sender<Vec<i16>>, stop: pw::channel::Receiver<()>, ready: &mpsc::Sender<Result<(), CaptureError>>) -> Result<(), CaptureError> {
    let pwe = |e: pw::Error| CaptureError::PipeWire(e.to_string());
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(pwe)?;
    let context = pw::context::ContextRc::new(&mainloop, None).map_err(pwe)?;
    let core = context.connect_rc(None).map_err(pwe)?;
    let ml = mainloop.clone();
    let _stop = stop.attach(mainloop.loop_(), move |_| ml.quit());

    let stream = pw::stream::StreamBox::new(&core, "afterscreen-audio", pw::properties::properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Music",
        // The monitor of the default output, not a microphone.
        *pw::keys::STREAM_CAPTURE_SINK => "true",
    }).map_err(pwe)?;

    struct State { packetizer: Packetizer, ok: bool }
    let ready_tx = ready.clone();
    let _listener = stream.add_local_listener_with_user_data(State { packetizer: Packetizer::default(), ok: false })
        .state_changed(move |_, _, _old, new| {
            if let pw::stream::StreamState::Error(e) = new { let _ = ready_tx.send(Err(CaptureError::PipeWire(e))); }
        })
        .param_changed(|_, st, id, param| {
            let Some(param) = param else { return };
            if id != spa::param::ParamType::Format.as_raw() { return; }
            let mut info = spa::param::audio::AudioInfoRaw::new();
            st.ok = info.parse(param).is_ok() && info.format() == spa::param::audio::AudioFormat::S16LE
                && info.rate() == RATE && info.channels() == CHANNELS;
            if !st.ok { eprintln!("audio: unexpected format {:?} {} Hz {} ch; no sound sent", info.format(), info.rate(), info.channels()); }
        })
        .process(move |stream, st| {
            let Some(mut buffer) = stream.dequeue_buffer() else { return };
            let datas = buffer.datas_mut();
            let Some(d) = datas.first_mut() else { return };
            let size = d.chunk().size() as usize;
            let offset = d.chunk().offset() as usize;
            if !st.ok { return; }
            let Some(bytes) = d.data() else { return };
            let Some(bytes) = bytes.get(offset..offset + size.min(bytes.len().saturating_sub(offset))) else { return };
            let samples: Vec<i16> = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
            for p in st.packetizer.push(&samples) { let _ = tx.send(p); }
        })
        .register().map_err(pwe)?;

    let mut info = spa::param::audio::AudioInfoRaw::new();
    info.set_format(spa::param::audio::AudioFormat::S16LE);
    info.set_rate(RATE);
    info.set_channels(CHANNELS);
    let mut position = [0u32; 64];
    position[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
    position[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
    info.set_position(position);
    let obj = spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties: info.into(),
    };
    let bytes: Vec<u8> = spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &spa::pod::Value::Object(obj))
        .map_err(|e| CaptureError::PipeWire(format!("{e:?}")))?.0.into_inner();
    let mut params = [Pod::from_bytes(&bytes).ok_or_else(|| CaptureError::PipeWire("bad pod".into()))?];
    stream.connect(spa::utils::Direction::Input, None,
        pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS | pw::stream::StreamFlags::RT_PROCESS,
        &mut params).map_err(pwe)?;
    let _ = ready.send(Ok(()));
    mainloop.run();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn packets_are_whole_and_nothing_is_lost() {
        let mut p = Packetizer::default();
        let n = PACKET_FRAMES * CHANNELS as usize;
        assert!(p.push(&vec![1; n - 2]).is_empty());
        let out = p.push(&[2, 2, 2, 2]); // n + 2 samples in total: one packet, 2 left
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].len(), n);
        assert_eq!(&out[0][n - 2..], &[2, 2], "the first packet ends with the first new samples");
        let out = p.push(&vec![3; n * 2 - 2]); // 2 + (2n - 2) = 2n: two packets, nothing left
        assert_eq!(out.len(), 2);
        assert_eq!(&out[0][..2], &[2, 2], "the carried-over samples start the next packet");
        assert!(p.push(&[]).is_empty());
    }

    #[test]
    fn a_burst_leaves_at_one_packet_per_ten_ms() {
        let (tx, rx) = mpsc::channel();
        let times: Arc<Mutex<Vec<Instant>>> = Default::default();
        let t2 = times.clone();
        let h = thread::spawn(move || pace(rx, move |_| t2.lock().unwrap().push(Instant::now())));
        for i in 0..20 { tx.send(vec![i as i16; 4]).unwrap(); } // twenty packets at once
        thread::sleep(Duration::from_millis(280));
        drop(tx);
        h.join().unwrap();
        let t = times.lock().unwrap();
        assert!(t.len() >= 19, "got {}", t.len());
        let span = t[t.len() - 1].duration_since(t[0]).as_secs_f64() * 1000.0;
        let per = span / (t.len() - 1) as f64;
        assert!((per - 10.0).abs() < 1.5, "{per} ms per packet");
    }

    #[test]
    fn a_stall_does_not_cause_a_catch_up_burst_and_order_is_kept() {
        let (tx, rx) = mpsc::channel();
        let got: Arc<Mutex<Vec<i16>>> = Default::default();
        let g2 = got.clone();
        let h = thread::spawn(move || pace(rx, move |p| g2.lock().unwrap().push(p[0])));
        for i in 0..5 { tx.send(vec![i; 4]).unwrap(); }
        thread::sleep(Duration::from_millis(200)); // starved
        for i in 5..10 { tx.send(vec![i; 4]).unwrap(); }
        thread::sleep(Duration::from_millis(150));
        drop(tx);
        h.join().unwrap();
        assert_eq!(*got.lock().unwrap(), (0..10).collect::<Vec<i16>>());
    }
}
