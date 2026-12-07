//! Capture a monitor through `org.gnome.Mutter.ScreenCast` (no portal dialog) and PipeWire.

use crate::cursor::{self, CursorBitmap, CursorMailbox};
use crate::{CaptureError, CapturedFrame, Mailbox, PixelFormat, SnapshotSink};
use pipewire as pw;
use pw::spa;
use spa::pod::Pod;
use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorMode {
    Hidden = 0,
    /// Painted into the picture.
    Embedded = 1,
    /// Sent as stream metadata (not read yet).
    Metadata = 2,
}

/// What to capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// An existing monitor, by connector name (for example `eDP-1`).
    Monitor(String),
    /// A new virtual monitor of this size (an extra screen in the desktop layout).
    Virtual { width: u32, height: u32 },
}

impl Target {
    /// `eDP-1` is a monitor connector; `virtual:2880x1620` a new virtual monitor.
    pub fn parse(s: &str) -> Result<Target, String> {
        match s.strip_prefix("virtual:") {
            Some(sz) => {
                let (w, h) = sz.split_once('x').ok_or("virtual:WIDTHxHEIGHT")?;
                let (w, h): (u32, u32) = (w.parse().map_err(|_| "bad width")?, h.parse().map_err(|_| "bad height")?);
                if !(64..=8192).contains(&w) || !(64..=8192).contains(&h) { return Err("size out of range".into()); }
                Ok(Target::Virtual { width: w, height: h })
            }
            None => Ok(Target::Monitor(s.to_string())),
        }
    }
}

pub struct MonitorCapture {
    pub mailbox: Arc<Mailbox>,
    /// Cursor updates (only with `CursorMode::Metadata`).
    pub cursor: Arc<CursorMailbox>,
    pub node_id: u32,
    stop_pw: pw::channel::Sender<()>,
    stop_dbus: mpsc::Sender<()>,
    threads: Vec<JoinHandle<()>>,
}

fn dbus<E: std::fmt::Display>(e: E) -> CaptureError { CaptureError::DBus(e.to_string()) }

impl MonitorCapture {
    /// Start capturing `connector` (for example `eDP-1`).
    pub fn start(connector: &str, cursor: CursorMode) -> Result<Self, CaptureError> {
        Self::start_target(Target::Monitor(connector.to_string()), 60, cursor)
    }

    /// Start capturing a monitor or a new virtual monitor. `fps` is what the stream asks for.
    pub fn start_target(target: Target, fps: u32, cursor: CursorMode) -> Result<Self, CaptureError> {
        Self::start_target_with(target, fps, cursor, None)
    }

    /// As `start_target`; with a `sink`, DMA-BUF frames are snapshotted on the GPU in the callback and
    /// carry a token instead of a CPU copy.
    pub fn start_target_with(target: Target, fps: u32, cursor: CursorMode, sink: Option<Arc<dyn SnapshotSink>>) -> Result<Self, CaptureError> {
        let want_size = match &target { Target::Virtual { width, height } => Some((*width, *height)), _ => None };
        let (node_tx, node_rx) = mpsc::channel::<Result<u32, CaptureError>>();
        let (stop_dbus, stop_dbus_rx) = mpsc::channel::<()>();
        let mailbox = Mailbox::with_sink(sink.clone());
        let cursor_box = CursorMailbox::new();
        let (watch_mb, watch_cb) = (mailbox.clone(), cursor_box.clone());

        // The session lives as long as this thread holds the D-Bus connection.
        let dbus_thread = thread::Builder::new().name("as-mutter".into()).spawn(move || {
            let run = || -> Result<(Connection, Proxy<'static>, u32), CaptureError> {
                let conn = Connection::session().map_err(dbus)?;
                let sc = Proxy::new(&conn, "org.gnome.Mutter.ScreenCast", "/org/gnome/Mutter/ScreenCast",
                    "org.gnome.Mutter.ScreenCast").map_err(dbus)?;
                let session_path: OwnedObjectPath = sc.call("CreateSession", &(HashMap::<&str, Value>::new(),)).map_err(dbus)?;
                let session = Proxy::new(&conn, "org.gnome.Mutter.ScreenCast", session_path.to_owned(),
                    "org.gnome.Mutter.ScreenCast.Session").map_err(dbus)?;
                let mut props: HashMap<&str, Value> = HashMap::new();
                props.insert("cursor-mode", Value::U32(cursor as u32));
                let stream_path: OwnedObjectPath = match &target {
                    Target::Monitor(c) => session.call("RecordMonitor", &(c.as_str(), props)).map_err(dbus)?,
                    Target::Virtual { .. } => session.call("RecordVirtual", &(props,)).map_err(dbus)?,
                };
                let stream = Proxy::new(&conn, "org.gnome.Mutter.ScreenCast", stream_path.to_owned(),
                    "org.gnome.Mutter.ScreenCast.Stream").map_err(dbus)?;
                let mut added = stream.receive_signal("PipeWireStreamAdded").map_err(dbus)?;
                // GNOME ends the session when the user stops sharing from the top bar, or the shell restarts. The
                // PipeWire stream then only goes quiet, which looks like a still screen, so close the mailboxes
                // here: the stream loop sees "stream closed" and ends instead of pinging a frozen picture.
                let mut closed = session.receive_signal("Closed").map_err(dbus)?;
                thread::Builder::new().name("as-mutter-closed".into()).spawn(move || {
                    let _ = closed.next(); // a signal, or the connection going away
                    watch_mb.close();
                    watch_cb.close();
                }).map_err(dbus)?;
                let _: () = session.call("Start", &()).map_err(dbus)?;
                let msg = added.next().ok_or_else(|| CaptureError::DBus("no PipeWireStreamAdded".into()))?;
                let node: u32 = msg.body().deserialize().map_err(dbus)?;
                Ok((conn, session, node))
            };
            match run() {
                Ok((conn, session, node)) => {
                    let _ = node_tx.send(Ok(node));
                    let _ = stop_dbus_rx.recv(); // wait for stop (or sender drop)
                    let _: Result<(), _> = session.call("Stop", &());
                    drop(conn);
                }
                Err(e) => { let _ = node_tx.send(Err(e)); }
            }
        }).map_err(dbus)?;

        let node_id = node_rx.recv().map_err(|_| CaptureError::DBus("session thread died".into()))??;

        let (stop_pw, stop_pw_rx) = pw::channel::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), CaptureError>>();
        let mb = mailbox.clone();
        let cb = cursor_box.clone();
        let want_cursor = cursor == CursorMode::Metadata;
        let pw_thread = thread::Builder::new().name("as-pipewire".into()).spawn(move || {
            if let Err(e) = run_pipewire(node_id, mb.clone(), cb.clone(), want_cursor, want_size, fps, sink, stop_pw_rx, &ready_tx) {
                let _ = ready_tx.send(Err(e));
            }
            mb.close();
            cb.close();
        }).map_err(dbus)?;
        ready_rx.recv().map_err(|_| CaptureError::PipeWire("thread died".into()))??;

        Ok(Self { mailbox, cursor: cursor_box, node_id, stop_pw, stop_dbus, threads: vec![dbus_thread, pw_thread] })
    }

    pub fn next_frame(&self, timeout: std::time::Duration) -> Result<CapturedFrame, CaptureError> {
        self.mailbox.take(timeout)
    }
}

impl Drop for MonitorCapture {
    fn drop(&mut self) {
        let _ = self.stop_pw.send(());
        let _ = self.stop_dbus.send(());
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

struct Fmt {
    info: spa::param::video::VideoInfoRaw,
    dmabuf: bool,
}

fn run_pipewire(
    node_id: u32,
    mailbox: Arc<Mailbox>,
    cursor_box: Arc<CursorMailbox>,
    want_cursor: bool,
    want_size: Option<(u32, u32)>,
    fps: u32,
    sink: Option<Arc<dyn SnapshotSink>>,
    stop: pw::channel::Receiver<()>,
    ready: &mpsc::Sender<Result<(), CaptureError>>,
) -> Result<(), CaptureError> {
    let pwe = |e: pw::Error| CaptureError::PipeWire(e.to_string());
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(pwe)?;
    let context = pw::context::ContextRc::new(&mainloop, None).map_err(pwe)?;
    let core = context.connect_rc(None).map_err(pwe)?;
    let ml = mainloop.clone();
    let _stop = stop.attach(mainloop.loop_(), move |_| ml.quit());

    let stream = pw::stream::StreamBox::new(&core, "afterscreen-capture", pw::properties::properties! {
        *pw::keys::MEDIA_TYPE => "Video",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Screen",
    }).map_err(pwe)?;

    // Ask for cursor metadata: room for the position and a bitmap up to 128x128 BGRA.
    let meta_size = (std::mem::size_of::<spa::sys::spa_meta_cursor>() + std::mem::size_of::<spa::sys::spa_meta_bitmap>() + 128 * 128 * 4) as i32;
    let meta = spa::pod::Value::Object(spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamMeta.as_raw(),
        id: spa::param::ParamType::Meta.as_raw(),
        properties: vec![
            spa::pod::Property::new(spa::sys::SPA_PARAM_META_type, spa::pod::Value::Id(spa::utils::Id(spa::sys::SPA_META_Cursor))),
            spa::pod::Property::new(spa::sys::SPA_PARAM_META_size, spa::pod::Value::Choice(spa::pod::ChoiceValue::Int(
                spa::utils::Choice(spa::utils::ChoiceFlags::empty(), spa::utils::ChoiceEnum::Range {
                    default: meta_size,
                    min: (std::mem::size_of::<spa::sys::spa_meta_cursor>() + std::mem::size_of::<spa::sys::spa_meta_bitmap>() + 4) as i32,
                    max: (std::mem::size_of::<spa::sys::spa_meta_cursor>() + std::mem::size_of::<spa::sys::spa_meta_bitmap>() + 1024 * 1024 * 4) as i32,
                })))),
        ],
    });
    let meta_bytes: Vec<u8> = spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &meta)
        .map_err(|e| CaptureError::PipeWire(format!("{e:?}")))?.0.into_inner();
    let state = Fmt { info: Default::default(), dmabuf: false };
    let ready_tx = ready.clone();
    let _listener = stream.add_local_listener_with_user_data(state)
        .state_changed(move |_, _, _old, new| {
            if let pw::stream::StreamState::Error(e) = new {
                let _ = ready_tx.send(Err(CaptureError::PipeWire(e)));
            }
        })
        .param_changed(move |stream, st, id, param| {
            if std::env::var_os("AFTERSCREEN_DEBUG_CURSOR").is_some() {
                eprintln!("[cursor-debug] param_changed id={id} ({:?}) present={}", spa::param::ParamType::from_raw(id), param.is_some());
            }
            let Some(param) = param else { return };
            if id != spa::param::ParamType::Format.as_raw() { return; }
            let Ok((mt, ms)) = spa::param::format_utils::parse_format(param) else { return };
            if mt != spa::param::format::MediaType::Video || ms != spa::param::format::MediaSubtype::Raw { return; }
            let _ = st.info.parse(param);
            st.dmabuf = st.info.flags().bits() & spa::sys::SPA_VIDEO_FLAG_MODIFIER != 0;
            if std::env::var_os("AFTERSCREEN_DEBUG_FRAMES").is_some() {
                eprintln!("[frame-debug] negotiated {:?} {}x{} dmabuf={} modifier={:#x}", st.info.format(),
                    st.info.size().width, st.info.size().height, st.dmabuf, st.info.modifier());
            }
            // With the format settled: the buffer kinds we accept, and the cursor metadata.
            let sz = st.info.size();
            let (w, h) = (sz.width as i32, sz.height as i32);
            let mut props = vec![
                (spa::sys::SPA_PARAM_BUFFERS_buffers, 4),
                (spa::sys::SPA_PARAM_BUFFERS_blocks, 1),
                (spa::sys::SPA_PARAM_BUFFERS_align, 16),
            ];
            if st.dmabuf {
                props.push((spa::sys::SPA_PARAM_BUFFERS_dataType, 1 << spa::sys::SPA_DATA_DmaBuf));
            } else {
                props.push((spa::sys::SPA_PARAM_BUFFERS_size, w * h * 4));
                props.push((spa::sys::SPA_PARAM_BUFFERS_stride, w * 4));
                props.push((spa::sys::SPA_PARAM_BUFFERS_dataType, (1 << spa::sys::SPA_DATA_MemPtr) | (1 << spa::sys::SPA_DATA_MemFd)));
            }
            let buffers = spa::pod::Value::Object(spa::pod::Object {
                type_: spa::sys::SPA_TYPE_OBJECT_ParamBuffers,
                id: spa::param::ParamType::Buffers.as_raw(),
                properties: props.iter().map(|&(k, x)| spa::pod::Property::new(k, spa::pod::Value::Int(x))).collect(),
            });
            if let Ok((c, _)) = spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &buffers) {
                let buf_bytes = c.into_inner();
                if let Some(b) = Pod::from_bytes(&buf_bytes) {
                    if want_cursor {
                        if let Some(m) = Pod::from_bytes(&meta_bytes) {
                            let _ = stream.update_params(&mut [b, m]);
                        }
                    } else {
                        let _ = stream.update_params(&mut [b]);
                    }
                }
            }
        })
        .process(move |stream, st| {
            // SAFETY: the raw buffer is queued back before this closure returns, and every pointer
            // read below belongs to it.
            unsafe {
                let pwb = stream.dequeue_raw_buffer();
                if pwb.is_null() { return; }
                let sb = (*pwb).buffer;
                if !sb.is_null() {
                    if want_cursor {
                        read_cursor(sb, &cursor_box);
                    }
                    read_frame(sb, st, &mailbox, &sink);
                }
                stream.queue_raw_buffer(pwb);
            }
        })
        .register().map_err(pwe)?;

    let mut pods: Vec<Vec<u8>> = Vec::new();
    // DMA-BUF first: Mutter records a directly scanned-out fullscreen window only into DMA-BUF
    // buffers; memfd streams get no frames then. LINEAR only, so the CPU can map the buffer.
    if std::env::var_os("AFTERSCREEN_NO_DMABUF").is_none() {
        pods.push(format_pod(want_size, fps, true)?);
    }
    pods.push(format_pod(want_size, fps, false)?);
    let mut params: Vec<&Pod> = pods.iter().map(|b| Pod::from_bytes(b).ok_or_else(|| CaptureError::PipeWire("bad pod".into()))).collect::<Result<_, _>>()?;

    stream.connect(spa::utils::Direction::Input, Some(node_id),
        pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS, &mut params[..]).map_err(pwe)?;
    let _ = ready.send(Ok(()));
    mainloop.run();
    Ok(())
}

/// Copy the video data out of the buffer, if it carries any (cursor-only updates do not).
unsafe fn read_frame(sb: *mut spa::sys::spa_buffer, st: &Fmt, mailbox: &Mailbox, sink: &Option<Arc<dyn SnapshotSink>>) {
    if std::env::var_os("AFTERSCREEN_DEBUG_FRAMES").is_some() && (*sb).n_datas > 0 {
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
        static N: AtomicU64 = AtomicU64::new(0);
        let d = &*(*sb).datas;
        let c = &*d.chunk;
        let n = N.fetch_add(1, Relaxed);
        if n < 12 || n % 100 == 0 {
            eprintln!("[frame-debug] #{n} n_datas={} type={} data_null={} maxsize={} chunk.size={} offset={} stride={} flags={:#x} fd={}",
                (*sb).n_datas, d.type_, d.data.is_null(), d.maxsize, c.size, c.offset, c.stride, c.flags, d.fd);
        }
    }
    if (*sb).n_datas == 0 { return; }
    let d = &*(*sb).datas;
    let chunk = &*d.chunk;
    let is_dmabuf = d.type_ == spa::sys::SPA_DATA_DmaBuf;
    if chunk.size == 0 || (d.data.is_null() && !is_dmabuf) { return; }
    if chunk.flags & spa::sys::SPA_CHUNK_FLAG_CORRUPTED as i32 != 0 { return; }
    let size = st.info.size();
    let (w, h) = (size.width as usize, size.height as usize);
    if w == 0 || h == 0 { return; }
    let stride = if chunk.stride > 0 { chunk.stride as usize } else { w * 4 };
    let need = stride * (h - 1) + w * 4;
    let avail = (d.maxsize as usize).saturating_sub(chunk.offset as usize);
    if (chunk.size as usize) < need || avail < need { return; }
    // With a sink, the GPU takes the picture here and now; there is no CPU copy.
    if let (true, Some(sink)) = (is_dmabuf, sink) {
        let dma = dup_dmabuf(d, chunk.offset, stride as u32, st.info.modifier());
        let Some(dma) = dma else { return };
        let t = std::time::Instant::now();
        let token = sink.snapshot(d.fd as i32, dma.id, d.maxsize as u64, stride as u32, chunk.offset, w as u32, h as u32);
        COPY_NANOS.fetch_add(t.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
        COPY_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Some(token) = token else { return };
        let format = match st.info.format() { spa::param::video::VideoFormat::BGRA => PixelFormat::Bgra, _ => PixelFormat::Bgrx };
        mailbox.put(CapturedFrame { width: w, height: h, stride, format, data: Vec::new(), skipped: 0, dma: Some(dma), token: Some(token) });
        return;
    }
    let t_copy = std::time::Instant::now();
    let data = if is_dmabuf {
        match read_dmabuf(d, chunk.offset as usize, need) { Some(v) => v, None => return }
    } else {
        std::slice::from_raw_parts((d.data as *const u8).add(chunk.offset as usize), need).to_vec()
    };
    COPY_NANOS.fetch_add(t_copy.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
    COPY_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let format = match st.info.format() {
        spa::param::video::VideoFormat::BGRA => PixelFormat::Bgra,
        _ => PixelFormat::Bgrx,
    };
    let dma = if is_dmabuf { dup_dmabuf(d, chunk.offset, stride as u32, st.info.modifier()) } else { None };
    mailbox.put(CapturedFrame { width: w, height: h, stride, format, data, skipped: 0, dma, token: None });
}

/// Read the cursor metadata (position, and the bitmap when the shape changed).
unsafe fn read_cursor(sb: *mut spa::sys::spa_buffer, out: &CursorMailbox) {
    let metas = std::slice::from_raw_parts((*sb).metas, (*sb).n_metas as usize);
    if std::env::var_os("AFTERSCREEN_DEBUG_CURSOR").is_some() {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        if N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 5 {
            let kinds: Vec<(u32, u32)> = metas.iter().map(|m| (m.type_, m.size)).collect();
            let c = metas.iter().find(|m| m.type_ == spa::sys::SPA_META_Cursor && !m.data.is_null())
                .map(|m| { let c = &*(m.data as *const spa::sys::spa_meta_cursor); (c.id, c.position.x, c.position.y, c.bitmap_offset) });
            eprintln!("[cursor-debug] metas (type,size) = {kinds:?}, cursor = {c:?}");
        }
    }
    let Some(m) = metas.iter().find(|m| m.type_ == spa::sys::SPA_META_Cursor && !m.data.is_null()) else { return };
    if (m.size as usize) < std::mem::size_of::<spa::sys::spa_meta_cursor>() { return; }
    let c = &*(m.data as *const spa::sys::spa_meta_cursor);
    // id 0: the cursor is not on this stream (hidden).
    if c.id == 0 {
        out.put(0.0, 0.0, false, None);
        return;
    }
    let mut bitmap = None;
    let off = c.bitmap_offset as usize;
    if off >= std::mem::size_of::<spa::sys::spa_meta_cursor>() && off + std::mem::size_of::<spa::sys::spa_meta_bitmap>() <= m.size as usize {
        let b = &*((m.data as *const u8).add(off) as *const spa::sys::spa_meta_bitmap);
        let (bw, bh) = (b.size.width as usize, b.size.height as usize);
        if b.format != 0 && b.offset as usize >= std::mem::size_of::<spa::sys::spa_meta_bitmap>() && bw > 0 && bh > 0 {
            let stride = if b.stride > 0 { b.stride as usize } else { bw * 4 };
            let start = off + b.offset as usize;
            let len = stride * (bh - 1) + bw * 4;
            if start + len <= m.size as usize {
                let src = std::slice::from_raw_parts((m.data as *const u8).add(start), len);
                if let Some(rgba) = cursor::to_straight_rgba(b.format, bw, bh, stride, src) {
                    bitmap = Some(CursorBitmap { width: bw as u32, height: bh as u32, hot_x: c.hotspot.x, hot_y: c.hotspot.y, rgba });
                }
            }
        }
    }
    out.put(c.position.x as f32, c.position.y as f32, true, bitmap);
}

/// An EnumFormat pod for BGRx/BGRA. With `dmabuf`, it also demands the LINEAR modifier.
fn format_pod(want_size: Option<(u32, u32)>, fps: u32, dmabuf: bool) -> Result<Vec<u8>, CaptureError> {
    let size_prop = match want_size {
        Some((w, h)) => spa::pod::property!(spa::param::format::FormatProperties::VideoSize, Rectangle, spa::utils::Rectangle { width: w, height: h }),
        None => spa::pod::property!(
            spa::param::format::FormatProperties::VideoSize, Choice, Range, Rectangle,
            spa::utils::Rectangle { width: 1920, height: 1080 },
            spa::utils::Rectangle { width: 1, height: 1 },
            spa::utils::Rectangle { width: 8192, height: 8192 }),
    };
    let rate_prop = spa::pod::property!(
        spa::param::format::FormatProperties::VideoFramerate, Choice, Range, Fraction,
        spa::utils::Fraction { num: fps, denom: 1 },
        spa::utils::Fraction { num: 0, denom: 1 },
        // No more than the stream's rate: frames past it are copied and thrown away.
        spa::utils::Fraction { num: fps, denom: 1 });
    let mut properties = vec![
        spa::pod::property!(spa::param::format::FormatProperties::MediaType, Id, spa::param::format::MediaType::Video),
        spa::pod::property!(spa::param::format::FormatProperties::MediaSubtype, Id, spa::param::format::MediaSubtype::Raw),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFormat, Choice, Enum, Id,
            spa::param::video::VideoFormat::BGRx,
            spa::param::video::VideoFormat::BGRx,
            spa::param::video::VideoFormat::BGRA,
        ),
    ];
    if dmabuf {
        let mut m = spa::pod::Property::new(spa::sys::SPA_FORMAT_VIDEO_modifier, spa::pod::Value::Choice(spa::pod::ChoiceValue::Long(
            spa::utils::Choice(spa::utils::ChoiceFlags::empty(), spa::utils::ChoiceEnum::Enum { default: 0i64, alternatives: vec![0i64] }))));
        m.flags = spa::pod::PropertyFlags::from_bits_retain(spa::sys::SPA_POD_PROP_FLAG_MANDATORY | spa::sys::SPA_POD_PROP_FLAG_DONT_FIXATE);
        properties.push(m);
    }
    properties.push(size_prop);
    properties.push(rate_prop);
    let obj = spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties,
    };
    Ok(spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &spa::pod::Value::Object(obj))
        .map_err(|e| CaptureError::PipeWire(format!("{e:?}")))?.0.into_inner())
}

/// Our own handle on the frame's DMA-BUF, which stays valid after PipeWire takes the buffer back.
unsafe fn dup_dmabuf(d: &spa::sys::spa_data, offset: u32, stride: u32, modifier: u64) -> Option<std::sync::Arc<crate::DmaBuf>> {
    use std::os::fd::FromRawFd;
    let fd = libc::dup(d.fd as i32);
    if fd < 0 { return None; }
    let fd = std::os::fd::OwnedFd::from_raw_fd(fd);
    let mut st: libc::stat = std::mem::zeroed();
    if libc::fstat(std::os::fd::AsRawFd::as_raw_fd(&fd), &mut st) != 0 { return None; }
    Some(std::sync::Arc::new(crate::DmaBuf { fd, id: st.st_ino as u64, stride, offset, size: d.maxsize, modifier }))
}

/// Total time and count of frame copies out of the stream's buffers, for profiling.
pub static COPY_NANOS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static COPY_COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Copy `need` bytes out of a LINEAR DMA-BUF through a read mapping.
unsafe fn read_dmabuf(d: &spa::sys::spa_data, offset: usize, need: usize) -> Option<Vec<u8>> {
    let len = d.maxsize as usize;
    if d.fd < 0 || len < offset + need { return None; }
    let p = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, d.fd as i32, d.mapoffset as libc::off_t);
    if p == libc::MAP_FAILED { return None; }
    // DMA_BUF_IOCTL_SYNC: the GPU may have written the buffer.
    #[repr(C)] struct Sync { flags: u64 }
    const IOCTL_SYNC: libc::c_ulong = 0x4008_6200;
    let start = Sync { flags: 1 }; // START | READ
    let end = Sync { flags: 1 | 4 }; // END | READ
    libc::ioctl(d.fd as i32, IOCTL_SYNC, &start);
    let out = std::slice::from_raw_parts((p as *const u8).add(offset), need).to_vec();
    libc::ioctl(d.fd as i32, IOCTL_SYNC, &end);
    libc::munmap(p, len);
    Some(out)
}
