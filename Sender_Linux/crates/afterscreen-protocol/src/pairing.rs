//! X25519 + HKDF-SHA256 + HMAC-SHA256 pairing (matches Swift `Pairing`).

use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::Sha256;
use x25519_dalek::{PublicKey, StaticSecret};

const SHARED_INFO: &[u8] = b"afterscreen pairing";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Transcript {
    pub sender_id: String,
    pub receiver_id: String,
    pub sender_nonce: Vec<u8>,
    pub receiver_nonce: Vec<u8>,
    pub sender_key: Vec<u8>,
    pub receiver_key: Vec<u8>,
}

impl Transcript {
    /// Each part prefixed with its length as a **big-endian** u32.
    pub fn bytes(&self) -> Vec<u8> {
        let parts: [&[u8]; 6] = [
            self.sender_id.as_bytes(),
            self.receiver_id.as_bytes(),
            &self.sender_nonce,
            &self.receiver_nonce,
            &self.sender_key,
            &self.receiver_key,
        ];
        let mut out = Vec::new();
        for p in parts {
            out.extend_from_slice(&(p.len() as u32).to_be_bytes());
            out.extend_from_slice(p);
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role { Sender, Receiver }

pub fn role_label(role: Role) -> &'static str {
    match role { Role::Sender => "auth-sender", Role::Receiver => "auth-receiver" }
}

pub struct KeyPair {
    secret: StaticSecret,
}

impl KeyPair {
    pub fn generate() -> Self { Self { secret: StaticSecret::random_from_rng(rand::rngs::OsRng) } }
    pub fn from_secret_bytes(b: [u8; 32]) -> Self { Self { secret: StaticSecret::from(b) } }
    pub fn public_key(&self) -> [u8; 32] { PublicKey::from(&self.secret).to_bytes() }
}

pub fn nonce() -> Vec<u8> {
    let mut b = vec![0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut b);
    b
}

/// Six decimal digits.
pub fn code() -> String {
    let mut b = [0u8; 4];
    rand::rngs::OsRng.fill_bytes(&mut b);
    format!("{:06}", u32::from_le_bytes(b) % 1_000_000)
}

/// HKDF(salt = transcript, info = "afterscreen pairing") over the X25519 shared secret, 32 bytes.
pub fn session_key(own: &KeyPair, peer_public: &[u8], transcript: &Transcript) -> Result<[u8; 32], &'static str> {
    let peer: [u8; 32] = peer_public.try_into().map_err(|_| "bad public key length")?;
    let shared = own.secret.diffie_hellman(&PublicKey::from(peer));
    if !shared.was_contributory() {
        return Err("X25519 agreement failed");
    }
    let hk = Hkdf::<Sha256>::new(Some(&transcript.bytes()), shared.as_bytes());
    let mut out = [0u8; 32];
    hk.expand(SHARED_INFO, &mut out).expect("32 bytes");
    Ok(out)
}

fn mac(key: &[u8], label: &str, t: &Transcript, extra: &[u8]) -> Vec<u8> {
    let mut h = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("any key length");
    h.update(label.as_bytes());
    h.update(&t.bytes());
    h.update(extra);
    h.finalize().into_bytes().to_vec()
}

pub fn confirm(session: &[u8], code: &str, t: &Transcript) -> Vec<u8> {
    mac(session, "pair-confirm", t, code.as_bytes())
}
pub fn paired_proof(session: &[u8], t: &Transcript) -> Vec<u8> { mac(session, "pair-done", t, &[]) }
pub fn pairing_key(session: &[u8], code: &str, t: &Transcript) -> Vec<u8> {
    mac(session, "pairing-key", t, code.as_bytes())
}
pub fn proof(key: &[u8], role: Role, t: &Transcript) -> Vec<u8> { mac(key, role_label(role), t, &[]) }

/// Constant-time comparison.
pub fn matches(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}
