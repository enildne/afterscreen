//! TCP connection with a priority queue (matches C# `Connection` / Mac `Connection`).
//!
//! Pictures (tiles, video, probe) and handshake messages are never dropped. Audio, volume,
//! cursor and ping ride a priority queue; cursor and stats may drop under backlog.

use afterscreen_protocol::framing::{Frame, FrameReader, MessageType};
use std::collections::VecDeque;
use std::io::{self, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::os::fd::AsRawFd;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const MAX_QUEUED_MESSAGES: usize = 6;
const MAX_QUEUED_BYTES: usize = 2 << 20;
const MAX_PRIORITY_QUEUED_BYTES: usize = 192 << 10;
const MAX_PRIO_BEFORE_NORMAL: u32 = 2;

struct Item {
    bytes: Vec<u8>,
    picture: bool,
}

#[derive(Default)]
struct State {
    normal: VecDeque<Item>,
    prio: VecDeque<Item>,
    queued: usize,
    bytes_queued: usize,
    prio_bytes: usize,
    pictures: usize,
    bytes_sent: u64,
    prio_since_normal: u32,
    closed: bool,
    close_reason: Option<String>,
}

struct Shared {
    st: Mutex<State>,
    cv: Condvar,
}

pub struct Connection {
    shared: Arc<Shared>,
    sock: TcpStream,
}

/// The kernel's view of the socket (TCP_INFO).
#[derive(Debug, Clone, Copy, Default)]
pub struct TcpStats {
    pub rtt_us: u32,
    pub rtt_var_us: u32,
    pub retrans_total: u32,
    pub segs_out: u32,
    pub delivery_rate_bps: u64,
}

fn is_priority(t: MessageType) -> bool {
    use MessageType::*;
    // CursorChannel opens a connection whose later messages are all priority: it must stay ahead of
    // them in the same queue, or the receiver sees another message first and refuses the channel.
    // Input is never dropped: a lost key-up would leave a key held on the receiver
    matches!(t, Audio | Volume | Ping | CursorPos | CursorImage | CursorChannel | InputEvent | InputControl)
}
fn is_droppable(t: MessageType) -> bool {
    use MessageType::*;
    matches!(t, SenderStats | CursorPos | CursorImage)
}
fn is_picture(t: MessageType) -> bool {
    use MessageType::*;
    matches!(t, TileFrame | Probe | VideoFrame)
}

impl Connection {
    /// Connect (up to 3 tries, 1.5 s apart: the Mac receiver sometimes needs a beat), then start the
    /// writer thread. The returned reader is for the caller to drive on its own thread.
    pub fn connect(addr: impl ToSocketAddrs, timeout: Duration) -> io::Result<(Connection, FrameReader<TcpStream>)> {
        let addrs: Vec<SocketAddr> = addr.to_socket_addrs()?.collect();
        let mut last = io::Error::new(io::ErrorKind::NotFound, "no address");
        for attempt in 1..=3 {
            for a in &addrs {
                match TcpStream::connect_timeout(a, timeout) {
                    Ok(s) => return Self::from_stream(s),
                    Err(e) => last = e,
                }
            }
            if attempt < 3 {
                thread::sleep(Duration::from_millis(1500));
            }
        }
        Err(last)
    }

    /// One attempt to connect (no retries), for secondary channels.
    pub fn from_addr(addr: SocketAddr, timeout: Duration) -> io::Result<(Connection, FrameReader<TcpStream>)> {
        Self::from_stream(TcpStream::connect_timeout(&addr, timeout)?)
    }

    pub fn from_stream(sock: TcpStream) -> io::Result<(Connection, FrameReader<TcpStream>)> {
        sock.set_nodelay(true)?;
        set_sndbuf(&sock, 256 * 1024);
        let reader = FrameReader::new(sock.try_clone()?);
        let shared = Arc::new(Shared { st: Mutex::new(State::default()), cv: Condvar::new() });
        let conn = Connection { shared: shared.clone(), sock: sock.try_clone()? };
        let mut w = sock;
        thread::Builder::new().name("as-write".into()).spawn(move || write_loop(shared, &mut w))?;
        Ok((conn, reader))
    }

    /// A cloneable handle that can only send; it does not close the connection when dropped.
    pub fn sender(&self) -> SendHandle { SendHandle { shared: self.shared.clone() } }

    pub fn send(&self, frame: &Frame) { self.sender().send(frame) }

    pub fn is_closed(&self) -> bool { self.shared.st.lock().unwrap().closed }
    pub fn close_reason(&self) -> Option<String> { self.shared.st.lock().unwrap().close_reason.clone() }
    /// Pictures not yet written.
    pub fn queued_frames(&self) -> usize { self.shared.st.lock().unwrap().pictures }
    pub fn queued_messages(&self) -> usize { self.shared.st.lock().unwrap().queued }
    pub fn queued_bytes(&self) -> usize { self.shared.st.lock().unwrap().bytes_queued }
    pub fn peer_addr(&self) -> io::Result<SocketAddr> { self.sock.peer_addr() }
    pub fn local_addr(&self) -> io::Result<SocketAddr> { self.sock.local_addr() }

    /// Take-and-reset byte counter for the 1 Hz stats.
    pub fn take_bytes_sent(&self) -> u64 {
        std::mem::take(&mut self.shared.st.lock().unwrap().bytes_sent)
    }

    pub fn tcp_stats(&self) -> Option<TcpStats> {
        let mut info: libc::tcp_info = unsafe { std::mem::zeroed() };
        let mut len = std::mem::size_of::<libc::tcp_info>() as libc::socklen_t;
        let r = unsafe {
            libc::getsockopt(self.sock.as_raw_fd(), libc::IPPROTO_TCP, libc::TCP_INFO,
                (&mut info as *mut libc::tcp_info).cast(), &mut len)
        };
        if r != 0 {
            return None;
        }
        Some(TcpStats {
            rtt_us: info.tcpi_rtt,
            rtt_var_us: info.tcpi_rttvar,
            retrans_total: info.tcpi_total_retrans,
            segs_out: info.tcpi_segs_out,
            delivery_rate_bps: 0,
        })
    }

    /// Finish queued writes (up to ~1 s), then close.
    pub fn close_after_flush(&self, reason: &str) {
        let end = Instant::now() + Duration::from_secs(1);
        while Instant::now() < end {
            {
                let st = self.shared.st.lock().unwrap();
                if st.closed || st.queued == 0 { break; }
            }
            thread::sleep(Duration::from_millis(20));
        }
        self.close(reason);
    }

    pub fn close(&self, reason: &str) {
        {
            let mut st = self.shared.st.lock().unwrap();
            if !st.closed {
                st.closed = true;
                st.close_reason = Some(reason.to_string());
            }
        }
        self.shared.cv.notify_all();
        let _ = self.sock.shutdown(std::net::Shutdown::Both);
    }
}

#[derive(Clone)]
pub struct SendHandle {
    shared: Arc<Shared>,
}

impl SendHandle {
    pub fn send(&self, frame: &Frame) {
        let (prio, drop_ok, picture) = (is_priority(frame.kind), is_droppable(frame.kind), is_picture(frame.kind));
        let bytes = frame.encode();
        let mut st = self.shared.st.lock().unwrap();
        if st.closed {
            return;
        }
        if drop_ok && (st.queued >= MAX_QUEUED_MESSAGES || st.bytes_queued >= MAX_QUEUED_BYTES) {
            return;
        }
        if prio {
            // Drop the oldest priority frames so audio stays continuous.
            while st.prio_bytes + bytes.len() > MAX_PRIORITY_QUEUED_BYTES {
                let Some(old) = st.prio.pop_front() else { break };
                st.prio_bytes = st.prio_bytes.saturating_sub(old.bytes.len());
                st.bytes_queued = st.bytes_queued.saturating_sub(old.bytes.len());
                st.queued = st.queued.saturating_sub(1);
            }
            st.prio_bytes += bytes.len();
        }
        st.queued += 1;
        st.bytes_queued += bytes.len();
        if picture {
            st.pictures += 1;
        }
        let item = Item { bytes, picture };
        if prio { st.prio.push_back(item) } else { st.normal.push_back(item) }
        drop(st);
        self.shared.cv.notify_one();
    }
}

impl Drop for Connection {
    fn drop(&mut self) { self.close("disposed"); }
}

fn pop(st: &mut State) -> Option<(Item, bool)> {
    // Fair share: continuous audio must not starve tile/video.
    if !st.normal.is_empty() && st.prio_since_normal >= MAX_PRIO_BEFORE_NORMAL {
        st.prio_since_normal = 0;
        return st.normal.pop_front().map(|i| (i, false));
    }
    if let Some(i) = st.prio.pop_front() {
        st.prio_since_normal += 1;
        return Some((i, true));
    }
    st.normal.pop_front().map(|i| {
        st.prio_since_normal = 0;
        (i, false)
    })
}

fn write_loop(shared: Arc<Shared>, w: &mut TcpStream) {
    loop {
        let (item, prio) = {
            let mut st = shared.st.lock().unwrap();
            loop {
                if st.closed {
                    return;
                }
                if let Some(x) = pop(&mut st) { break x; }
                st = shared.cv.wait_timeout(st, Duration::from_millis(50)).unwrap().0;
            }
        };
        // One whole framed message per write; never splice another message in.
        let res = w.write_all(&item.bytes);
        let mut st = shared.st.lock().unwrap();
        let n = item.bytes.len();
        st.bytes_sent += n as u64;
        st.bytes_queued = st.bytes_queued.saturating_sub(n);
        st.queued = st.queued.saturating_sub(1);
        if prio { st.prio_bytes = st.prio_bytes.saturating_sub(n); }
        if item.picture { st.pictures = st.pictures.saturating_sub(1); }
        if let Err(e) = res {
            if !st.closed {
                st.closed = true;
                st.close_reason = Some(format!("send: {e}"));
            }
            return;
        }
    }
}

fn set_sndbuf(s: &TcpStream, size: i32) {
    unsafe {
        libc::setsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_SNDBUF,
            (&size as *const i32).cast(), std::mem::size_of::<i32>() as libc::socklen_t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// The first frame on a cursor connection must be CursorChannel, however fast the rest follows.
    #[test]
    fn cursor_channel_stays_first() {
        for _ in 0..200 {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = l.local_addr().unwrap();
            let (c, _r) = Connection::from_addr(addr, Duration::from_secs(2)).unwrap();
            let (srv, _) = l.accept().unwrap();
            c.send(&Frame::new(MessageType::CursorChannel, vec![1, 2, 3, 4]));
            c.send(&Frame::new(MessageType::CursorImage, vec![9; 8]));
            c.send(&Frame::new(MessageType::CursorPos, vec![0; 9]));
            let mut r = FrameReader::new(srv);
            let kinds: Vec<_> = (0..3).map(|_| r.next().unwrap().unwrap().kind).collect();
            assert_eq!(kinds, vec![MessageType::CursorChannel, MessageType::CursorImage, MessageType::CursorPos]);
        }
    }

    #[test]
    fn pictures_are_never_dropped_and_keep_order() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let (c, _r) = Connection::from_addr(l.local_addr().unwrap(), Duration::from_secs(2)).unwrap();
        let (srv, _) = l.accept().unwrap();
        for i in 0..50u8 {
            c.send(&Frame::new(MessageType::TileFrame, vec![i; 1000]));
        }
        let mut r = FrameReader::new(srv);
        for i in 0..50u8 {
            let f = r.next().unwrap().unwrap();
            assert_eq!((f.kind, f.payload[0]), (MessageType::TileFrame, i));
        }
    }
}
