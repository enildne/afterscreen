//! Connect to a receiver and get admitted (Hello, Welcome, then Auth or Pair).

use crate::store::PairingStore;
use afterscreen_protocol::framing::{Frame, FrameReader, MessageType};
use afterscreen_protocol::messages::*;
use afterscreen_protocol::pairing::{self, Role, Transcript};
use afterscreen_protocol::PROTOCOL_VERSION;
use afterscreen_transport::{Connection, SendHandle};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("connect: {0}")]
    Connect(std::io::Error),
    #[error("receiver speaks protocol {0}, this sender speaks {PROTOCOL_VERSION}")]
    Protocol(i32),
    #[error("receiver sent no id")]
    NoReceiverId,
    #[error("lost the pairing with {0}; pair again")]
    LostPairing(String),
    #[error("authentication failed: {0}")]
    Auth(&'static str),
    #[error("receiver ended the session: {0}")]
    Bye(String),
    #[error("connection closed")]
    Closed,
    #[error("pairing cancelled")]
    Cancelled,
    #[error("too many wrong codes")]
    TooManyWrongCodes,
    #[error("bad message: {0}")]
    Bad(String),
    #[error("store: {0}")]
    Store(std::io::Error),
}

/// Why a code is being asked for.
pub struct CodeRequest<'a> {
    pub receiver: &'a Welcome,
    /// 0 for the first try.
    pub wrong_so_far: u32,
}

pub struct Admitted {
    pub conn: Connection,
    pub reader: FrameReader<TcpStream>,
    pub welcome: Welcome,
    /// The key this receiver is paired under, when there is one: input is signed with a secret made from it.
    pub pairing_key: Option<Vec<u8>>,
}

pub struct ConnectOptions<'a> {
    pub addr: SocketAddr,
    pub link_hint_peer_id: Option<&'a str>,
    pub name: String,
    pub os_version: String,
    /// Hello `remoteInput`: this PC plays keyboard and mouse forwarded by the receiver (default off).
    pub remote_input: bool,
}

impl<'a> ConnectOptions<'a> {
    pub fn new(addr: SocketAddr) -> Self {
        Self {
            addr,
            link_hint_peer_id: None,
            name: hostname(),
            os_version: os_description(),
            remote_input: false,
        }
    }
}

pub fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname").map(|s| s.trim().to_string()).unwrap_or_else(|_| "Linux".into())
}

pub fn os_description() -> String {
    std::fs::read_to_string("/etc/os-release").ok()
        .and_then(|s| s.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_string())))
        .unwrap_or_else(|| "Linux".into())
}

/// Keeps the receiver's idle watchdog (~4 s) quiet while we wait for a person to type a code.
struct Keepalive {
    stop: Arc<AtomicBool>,
}

impl Keepalive {
    fn start(h: SendHandle) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let t0 = Instant::now();
        thread::spawn(move || {
            while !s.load(Ordering::Relaxed) {
                let ms = t0.elapsed().as_millis() as u64;
                h.send(&Frame::new(MessageType::Ping, ms.to_le_bytes().to_vec()));
                for _ in 0..10 {
                    if s.load(Ordering::Relaxed) { return; }
                    thread::sleep(Duration::from_millis(100));
                }
            }
        });
        Self { stop }
    }
}

impl Drop for Keepalive {
    fn drop(&mut self) { self.stop.store(true, Ordering::Relaxed); }
}

/// Connect and authenticate. `ask_code` is called when the receiver wants a pairing code; return
/// `None` to give up. It may block for as long as the person needs.
pub fn connect(
    opts: &ConnectOptions,
    store: &PairingStore,
    sender_id: &str,
    mut ask_code: impl FnMut(CodeRequest) -> Option<String>,
) -> Result<Admitted, SessionError> {
    let (conn, mut reader) = Connection::connect(opts.addr, Duration::from_secs(12)).map_err(SessionError::Connect)?;
        let hello_nonce = pairing::nonce();

    let paired_hint = opts.link_hint_peer_id.map(|id| store.key(id).is_some()).unwrap_or(false);
    let hello = Hello {
        protocol_version: PROTOCOL_VERSION,
        name: opts.name.clone(),
        model: "Linux-Sender".into(),
        os_version: opts.os_version.clone(),
        sender_id: Some(sender_id.to_string()),
        nonce: Some(hello_nonce.clone()),
        paired: Some(paired_hint),
        repair: None,
        reads_options: Some(true),
        remote_input: if opts.remote_input { Some(true) } else { None },
    };
    conn.send(&Frame::new(MessageType::Hello, encode_json(&hello)));

    let mut welcome: Option<Welcome> = None;
    let mut pending: Option<(Vec<u8>, Vec<u8>, Transcript)> = None; // session, key, transcript
    let mut wrong = 0u32;
    let mut keepalive: Option<Keepalive> = None;

    let bad = |e: serde_json::Error| SessionError::Bad(e.to_string());
    loop {
        let Some(frame) = reader.next().map_err(|e| SessionError::Bad(e.to_string()))? else {
            return Err(SessionError::Closed);
        };
        match frame.kind {
            MessageType::Welcome => {
                let w: Welcome = decode_json(&frame.payload).map_err(bad)?;
                if w.protocol_version != PROTOCOL_VERSION {
                    return Err(SessionError::Protocol(w.protocol_version));
                }
                let Some(auth) = w.auth.clone() else {
                    return Ok(Admitted { conn, reader, welcome: w, pairing_key: None });
                };
                let rid = w.receiver_id.clone().ok_or(SessionError::NoReceiverId)?;
                let t = Transcript {
                    sender_id: sender_id.to_string(), receiver_id: rid.clone(),
                    sender_nonce: hello_nonce.clone(), receiver_nonce: auth.nonce.clone(),
                    ..Default::default()
                };
                match auth.mode {
                    AuthMode::Paired => {
                        let Some(key) = store.key(&rid) else {
                            for (id, name) in store.pairs() {
                                if name == w.name || id == rid {
                                    let _ = store.remove(&id);
                                }
                            }
                            return Err(SessionError::LostPairing(w.name));
                        };
                        let mac = pairing::proof(&key, Role::Sender, &t);
                        conn.send(&Frame::new(MessageType::Auth, encode_json(&AuthProof { mac })));
                        welcome = Some(w);
                    }
                    AuthMode::Pair => {
                        keepalive = Some(Keepalive::start(conn.sender()));
                        welcome = Some(w);
                        let (s, k, t2) = submit_code(&conn, &mut ask_code, welcome.as_ref().unwrap(), &auth, t, wrong)?;
                        pending = Some((s, k, t2));
                    }
                }
            }
            MessageType::AuthOk => {
                let w = welcome.take().ok_or(SessionError::Auth("AuthOK before Welcome"))?;
                let rid = w.receiver_id.clone().ok_or(SessionError::NoReceiverId)?;
                let key = store.key(&rid).ok_or(SessionError::Auth("no key"))?;
                let proof: AuthProof = decode_json(&frame.payload).map_err(bad)?;
                let t = Transcript {
                    sender_id: sender_id.to_string(), receiver_id: rid,
                    sender_nonce: hello_nonce.clone(),
                    receiver_nonce: w.auth.as_ref().map(|a| a.nonce.clone()).unwrap_or_default(),
                    ..Default::default()
                };
                if !pairing::matches(&proof.mac, &pairing::proof(&key, Role::Receiver, &t)) {
                    return Err(SessionError::Auth("receiver proof mismatch"));
                }
                drop(keepalive);
                return Ok(Admitted { conn, reader, welcome: w, pairing_key: Some(key) });
            }
            MessageType::Paired => {
                let (w, p) = (welcome.take(), pending.take());
                let (Some(w), Some((session, key, t))) = (w, p) else {
                    return Err(SessionError::Auth("Paired out of order"));
                };
                let proof: AuthProof = decode_json(&frame.payload).map_err(bad)?;
                if !pairing::matches(&proof.mac, &pairing::paired_proof(&session, &t)) {
                    return Err(SessionError::Auth("paired proof mismatch"));
                }
                let rid = w.receiver_id.clone().ok_or(SessionError::NoReceiverId)?;
                store.save(&key, &rid, &w.name).map_err(SessionError::Store)?;
                drop(keepalive);
                return Ok(Admitted { conn, reader, welcome: w, pairing_key: Some(key) });
            }
            MessageType::PairWrong => {
                wrong += 1;
                if wrong >= 5 {
                    return Err(SessionError::TooManyWrongCodes);
                }
                let w = welcome.clone().ok_or(SessionError::Auth("PairWrong before Welcome"))?;
                let auth = w.auth.clone().ok_or(SessionError::Auth("no challenge"))?;
                let rid = w.receiver_id.clone().ok_or(SessionError::NoReceiverId)?;
                let t = Transcript {
                    sender_id: sender_id.to_string(), receiver_id: rid,
                    sender_nonce: hello_nonce.clone(), receiver_nonce: auth.nonce.clone(),
                    ..Default::default()
                };
                let (s, k, t2) = submit_code(&conn, &mut ask_code, &w, &auth, t, wrong)?;
                pending = Some((s, k, t2));
            }
            MessageType::Bye => {
                let b: Bye = decode_json(&frame.payload).unwrap_or_default();
                return Err(SessionError::Bye(b.reason));
            }
            // Receiver pings / pongs during the handshake need no answer here.
            _ => {}
        }
    }
}

fn submit_code(
    conn: &Connection,
    ask_code: &mut impl FnMut(CodeRequest) -> Option<String>,
    w: &Welcome,
    auth: &AuthChallenge,
    mut t: Transcript,
    wrong: u32,
) -> Result<(Vec<u8>, Vec<u8>, Transcript), SessionError> {
    let code = ask_code(CodeRequest { receiver: w, wrong_so_far: wrong }).ok_or(SessionError::Cancelled)?;
    let peer_key = auth.public_key.clone().ok_or(SessionError::Auth("no receiver key"))?;
    let own = pairing::KeyPair::generate();
    t.sender_key = own.public_key().to_vec();
    t.receiver_key = peer_key.clone();
    let session = pairing::session_key(&own, &peer_key, &t).map_err(SessionError::Auth)?;
    let key = pairing::pairing_key(&session, &code, &t);
    let confirm = PairConfirm { public_key: own.public_key().to_vec(), mac: pairing::confirm(&session, &code, &t) };
    conn.send(&Frame::new(MessageType::Pair, encode_json(&confirm)));
    Ok((session.to_vec(), key, t))
}


/// Link probe (Mac `SenderSession.probe`): push random data for ~0.3 s keeping about 100 ms of the
/// acknowledged rate queued, then End. The receiver answers with the bytes and seconds it saw.
pub fn probe(a: &mut Admitted) -> Result<ProbeResult, SessionError> {
    use rand::RngCore;
    let mut block = vec![0u8; 256 << 10];
    rand::rngs::OsRng.fill_bytes(&mut block);
    let t0 = Instant::now();
    let mut handed = 0usize;
    while t0.elapsed() < Duration::from_millis(300) && !a.conn.is_closed() {
        let queued = a.conn.queued_bytes();
        let elapsed = t0.elapsed().as_secs_f64().max(0.001);
        let acked = handed.saturating_sub(queued);
        let target = ((acked as f64 / elapsed * 0.1) as usize).clamp(256 << 10, 12 << 20);
        if queued < target {
            let n = block.len().min((target / 4).max(64 << 10));
            a.conn.send(&Frame::new(MessageType::Probe, block[..n].to_vec()));
            handed += n;
        } else {
            thread::sleep(Duration::from_millis(2));
        }
    }
    a.conn.send(&Frame::with_flags(MessageType::Probe, afterscreen_protocol::wire::PROBE_END, vec![]));
    let _ka = Keepalive::start(a.conn.sender());
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if Instant::now() > deadline {
            return Err(SessionError::Bad("no ProbeResult".into()));
        }
        match a.reader.next().map_err(|e| SessionError::Bad(e.to_string()))? {
            None => return Err(SessionError::Closed),
            Some(f) if f.kind == MessageType::ProbeResult => {
                return decode_json(&f.payload).map_err(|e| SessionError::Bad(e.to_string()));
            }
            Some(f) if f.kind == MessageType::Bye => {
                return Err(SessionError::Bye(decode_json::<Bye>(&f.payload).unwrap_or_default().reason));
            }
            Some(_) => {}
        }
    }
}
