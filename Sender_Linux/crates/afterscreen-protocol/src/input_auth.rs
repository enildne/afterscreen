//! Authentication of input messages, so a stranger on the network cannot type on the receiver (Mac `InputAuth`).
//! Only HMAC-SHA256 and HKDF-SHA256; every byte is fixed so the platforms match.
//!
//! Secret `S` (32 bytes), as for a handover (`handover::secret`), known to both ends and never sent.
//! The sender opens the cursor channel with `cursorChannel` carrying `u32 channelToken, u8[16] senderNonce, u8[32] proof`:
//!   `proof = HMAC-SHA256(S, "afterscreen cursor-channel" || u32 channelToken || senderNonce)`; nonce and proof may be left out together.
//! Channel key `K = HKDF-SHA256(ikm S, salt senderNonce, info "afterscreen input v1", 32 bytes)`.
//! Every `InputEvent` and `InputControl` on that channel ends with `u32 seq, u8[16] tag`:
//!   `tag = first 16 bytes of HMAC-SHA256(K, u8 direction || u8 messageType || u32 seq || payload)`;
//!   direction: 0 sender to receiver, 1 receiver to sender; payload: the bytes before seq.
//! Each direction counts on its own from 1; a message is accepted only with a right tag and a higher seq.
//! A sender whose seq would pass 2^32 - 1 opens a new channel; after a handover or resume, too (new nonce, so a new K).

use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::Sha256;

use crate::byteio::{ByteReader, ByteWriter};
use crate::framing::MessageType;

pub const TAG_LENGTH: usize = 16;
pub const NONCE_LENGTH: usize = 16;
pub const PROOF_LENGTH: usize = 32;
pub const TRAILER: usize = 4 + TAG_LENGTH;

const CHANNEL_LABEL: &[u8] = b"afterscreen cursor-channel";
const KEY_INFO: &[u8] = b"afterscreen input v1";

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Direction {
    SenderToReceiver = 0,
    ReceiverToSender = 1,
}

/// `HMAC-SHA256(S, "afterscreen cursor-channel" || u32 token || sender nonce)`.
pub fn channel_proof(secret: &[u8], token: u32, sender_nonce: &[u8]) -> Vec<u8> {
    let mut h = <HmacSha256 as Mac>::new_from_slice(secret).expect("any key length");
    h.update(CHANNEL_LABEL);
    h.update(&token.to_le_bytes());
    h.update(sender_nonce);
    h.finalize().into_bytes().to_vec()
}

/// Whether a channel's proof is right (constant time).
pub fn verify_channel_proof(secret: &[u8], token: u32, sender_nonce: &[u8], proof: &[u8]) -> bool {
    let mut h = <HmacSha256 as Mac>::new_from_slice(secret).expect("any key length");
    h.update(CHANNEL_LABEL);
    h.update(&token.to_le_bytes());
    h.update(sender_nonce);
    h.verify_slice(proof).is_ok()
}

/// `HKDF-SHA256(ikm S, salt sender nonce, info "afterscreen input v1", 32 bytes)`.
pub fn channel_key(secret: &[u8], sender_nonce: &[u8]) -> [u8; 32] {
    let hk = Hkdf::<Sha256>::new(Some(sender_nonce), secret);
    let mut key = [0u8; 32];
    hk.expand(KEY_INFO, &mut key).expect("32 bytes is a valid HKDF-SHA256 output length");
    key
}

fn mac_for(key: &[u8], direction: Direction, kind: MessageType, seq: u32, payload: &[u8]) -> HmacSha256 {
    let mut h = <HmacSha256 as Mac>::new_from_slice(key).expect("any key length");
    h.update(&[direction as u8, kind as u8]);
    h.update(&seq.to_le_bytes());
    h.update(payload);
    h
}

/// The first 16 bytes of the HMAC over direction, message type, sequence number and payload.
pub fn tag(key: &[u8], direction: Direction, kind: MessageType, seq: u32, payload: &[u8]) -> [u8; TAG_LENGTH] {
    let full = mac_for(key, direction, kind, seq, payload).finalize().into_bytes();
    let mut out = [0u8; TAG_LENGTH];
    out.copy_from_slice(&full[..TAG_LENGTH]);
    out
}

/// What one end of a channel sends: signs, counting up.
pub struct Sealer {
    key: [u8; 32],
    direction: Direction,
    seq: u32,
}

impl Sealer {
    pub fn new(key: [u8; 32], direction: Direction) -> Self {
        Self { key, direction, seq: 0 }
    }

    /// The payload with seq and tag, or `None` when the counter is spent (open a new channel).
    pub fn seal(&mut self, kind: MessageType, payload: &[u8]) -> Option<Vec<u8>> {
        if self.seq == u32::MAX {
            return None;
        }
        self.seq += 1;
        let mut w = ByteWriter::with_capacity(payload.len() + TRAILER);
        w.bytes(payload);
        w.u32(self.seq);
        w.bytes(&tag(&self.key, self.direction, kind, self.seq, payload));
        Some(w.into_vec())
    }

    #[cfg(test)]
    fn set_seq(&mut self, seq: u32) {
        self.seq = seq;
    }
}

/// What one end of a channel receives: verifies, refusing old and altered messages.
pub struct Opener {
    key: [u8; 32],
    direction: Direction,
    last: u32,
}

impl Opener {
    /// `direction`: that of the messages to open.
    pub fn new(key: [u8; 32], direction: Direction) -> Self {
        Self { key, direction, last: 0 }
    }

    /// The payload, or `None`.
    pub fn open(&mut self, kind: MessageType, data: &[u8]) -> Option<Vec<u8>> {
        if data.len() < TRAILER {
            return None;
        }
        let (body, trailer) = data.split_at(data.len() - TRAILER);
        let mut r = ByteReader::new(trailer);
        let seq = r.u32().ok()?;
        let given = r.bytes(TAG_LENGTH).ok()?;
        if seq <= self.last {
            return None;
        }
        if mac_for(&self.key, self.direction, kind, seq, body).verify_truncated_left(given).is_err() {
            return None;
        }
        self.last = seq;
        Some(body.to_vec())
    }
}

/// The `cursorChannel` message: the session token, and optionally a nonce with a proof of the session secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelHello {
    pub token: u32,
    pub proof: Option<([u8; NONCE_LENGTH], [u8; PROOF_LENGTH])>,
}

impl ChannelHello {
    /// A channel that carries cursor and sound only (its input is dropped).
    pub fn plain(token: u32) -> Self {
        Self { token, proof: None }
    }

    pub fn proven(secret: &[u8], token: u32, nonce: [u8; NONCE_LENGTH]) -> Self {
        let mut proof = [0u8; PROOF_LENGTH];
        proof.copy_from_slice(&channel_proof(secret, token, &nonce));
        Self { token, proof: Some((nonce, proof)) }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = ByteWriter::with_capacity(4 + NONCE_LENGTH + PROOF_LENGTH);
        w.u32(self.token);
        if let Some((nonce, proof)) = &self.proof {
            w.bytes(nonce);
            w.bytes(proof);
        }
        w.into_vec()
    }

    /// A nonce and proof that are not both whole count as none.
    pub fn decode(data: &[u8]) -> Option<Self> {
        let mut r = ByteReader::new(data);
        let token = r.u32().ok()?;
        if r.remaining() < NONCE_LENGTH + PROOF_LENGTH {
            return Some(Self::plain(token));
        }
        let nonce: [u8; NONCE_LENGTH] = r.bytes(NONCE_LENGTH).ok()?.try_into().ok()?;
        let proof: [u8; PROOF_LENGTH] = r.bytes(PROOF_LENGTH).ok()?.try_into().ok()?;
        Some(Self { token, proof: Some((nonce, proof)) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handover;
    use crate::input::{encode_control, encode_event, InputControl, InputEvent};

    fn secret() -> Vec<u8> {
        (0u8..32).collect()
    }

    fn nonce() -> [u8; 16] {
        std::array::from_fn(|i| 0xA0 + i as u8)
    }

    fn hex(d: &[u8]) -> String {
        d.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The vectors are the Mac's (Core/Tests/AfterscreenCoreTests/InputAuthTests.swift), computed apart from its code.
    #[test]
    fn fixed_vectors_match_the_mac() {
        assert_eq!(
            hex(&channel_proof(&secret(), 0x0102_0304, &nonce())),
            "9a4d5390bd4b45e32a7a69385f5235f01f6d888032b6c3829c63a88261fb50f2"
        );
        let key = channel_key(&secret(), &nonce());
        assert_eq!(hex(&key), "b12442b99aa1e4d25654f39ee85d41a8b0d4440403487ae417eac0c623732006");

        let mut sealer = Sealer::new(key, Direction::SenderToReceiver);
        let mv = encode_event(&InputEvent::Move { dx: 1.0, dy: -2.0 });
        assert_eq!(
            hex(&sealer.seal(MessageType::InputEvent, &mv).unwrap()),
            format!("{}01000000120c92fa205401d314e1ce097aefe782", hex(&mv))
        );

        // Receiver to sender: its own counter, here at 7
        let mut back = Sealer::new(key, Direction::ReceiverToSender);
        let mut last = None;
        for _ in 0..7 {
            last = back.seal(MessageType::InputControl, &encode_control(&InputControl::Keepalive));
        }
        assert_eq!(hex(&last.unwrap()), "0407000000eeb97ab5f3f350ccf0d94e6dc6debca0");
    }

    fn pair() -> (Sealer, Opener) {
        let key = channel_key(&secret(), &nonce());
        (Sealer::new(key, Direction::SenderToReceiver), Opener::new(key, Direction::SenderToReceiver))
    }

    #[test]
    fn opens_what_was_sealed() {
        let (mut s, mut o) = pair();
        let p = encode_event(&InputEvent::Key { usage: 4, down: true, modifiers: 0, auto_repeat: false });
        assert_eq!(o.open(MessageType::InputEvent, &s.seal(MessageType::InputEvent, &p).unwrap()).unwrap(), p);
        assert_eq!(o.open(MessageType::InputEvent, &s.seal(MessageType::InputEvent, &p).unwrap()).unwrap(), p);
    }

    #[test]
    fn refuses_replay_old_order_altered_and_wrong_kind() {
        let (mut s, mut o) = pair();
        let p = encode_event(&InputEvent::Move { dx: 1.0, dy: 1.0 });
        let a = s.seal(MessageType::InputEvent, &p).unwrap();
        let b = s.seal(MessageType::InputEvent, &p).unwrap();
        let c = s.seal(MessageType::InputEvent, &p).unwrap();
        assert!(o.open(MessageType::InputEvent, &b).is_some());
        assert!(o.open(MessageType::InputEvent, &b).is_none(), "replay");
        assert!(o.open(MessageType::InputEvent, &a).is_none(), "older than the last");
        assert!(o.open(MessageType::InputEvent, &c).is_some(), "a gap is fine: only higher counts");

        let mut d = s.seal(MessageType::InputEvent, &p).unwrap();
        d[0] ^= 1;
        assert!(o.open(MessageType::InputEvent, &d).is_none(), "payload altered");
        let mut e = s.seal(MessageType::InputEvent, &p).unwrap();
        *e.last_mut().unwrap() ^= 1;
        assert!(o.open(MessageType::InputEvent, &e).is_none(), "tag altered");
        let f = s.seal(MessageType::InputEvent, &p).unwrap();
        assert!(o.open(MessageType::InputControl, &f).is_none(), "the message type is bound");
        assert!(o.open(MessageType::InputEvent, &[1, 2, 3]).is_none(), "too short");
    }

    #[test]
    fn a_failed_message_does_not_move_the_counter() {
        let (mut s, mut o) = pair();
        let p = vec![1u8];
        let good = s.seal(MessageType::InputEvent, &p).unwrap();
        let mut forged = good.clone();
        forged[0] ^= 1;
        assert!(o.open(MessageType::InputEvent, &forged).is_none());
        // The right message with the same number still opens
        assert!(o.open(MessageType::InputEvent, &good).is_some());
    }

    #[test]
    fn direction_and_key_are_bound() {
        let key = channel_key(&secret(), &nonce());
        let mut s = Sealer::new(key, Direction::SenderToReceiver);
        let mut reflected = Opener::new(key, Direction::ReceiverToSender);
        assert!(reflected.open(MessageType::InputEvent, &s.seal(MessageType::InputEvent, &[1]).unwrap()).is_none(), "not sent back");

        let mut other = Opener::new(channel_key(&secret(), &[0u8; 16]), Direction::SenderToReceiver);
        assert!(other.open(MessageType::InputEvent, &s.seal(MessageType::InputEvent, &[1]).unwrap()).is_none(), "another channel's key");

        let wrong: Vec<u8> = (1u8..=32).collect();
        let mut wrong_secret = Opener::new(channel_key(&wrong, &nonce()), Direction::SenderToReceiver);
        assert!(wrong_secret.open(MessageType::InputEvent, &s.seal(MessageType::InputEvent, &[1]).unwrap()).is_none());
    }

    #[test]
    fn channel_hello_round_trip_and_plain_form() {
        let full = ChannelHello::proven(&secret(), 9, nonce());
        assert_eq!(ChannelHello::decode(&full.encode()).unwrap(), full);
        assert_eq!(full.encode().len(), 52);
        assert_eq!(ChannelHello::plain(9).encode(), vec![9, 0, 0, 0]);
        assert_eq!(ChannelHello::decode(&[9, 0, 0, 0]).unwrap(), ChannelHello::plain(9));
        // A partial proof counts as none
        assert_eq!(ChannelHello::decode(&[9, 0, 0, 0, 1, 2]).unwrap(), ChannelHello::plain(9));
        assert!(ChannelHello::decode(&[9, 0]).is_none());
    }

    #[test]
    fn a_proof_is_checked_against_its_token_and_nonce() {
        let (_, proof) = ChannelHello::proven(&secret(), 9, nonce()).proof.unwrap();
        assert!(verify_channel_proof(&secret(), 9, &nonce(), &proof));
        assert!(!verify_channel_proof(&secret(), 10, &nonce(), &proof));
        assert!(!verify_channel_proof(&secret(), 9, &[0u8; 16], &proof));
        assert!(!verify_channel_proof(&[1u8; 32], 9, &nonce(), &proof));
        assert!(!verify_channel_proof(&secret(), 9, &nonce(), &proof[..31]));
    }

    #[test]
    fn cable_secret_without_key_differs_from_keyed() {
        let token = [7u8; 16];
        assert_ne!(handover::secret(None, &token), handover::secret(Some(&[1u8; 32]), &token));
    }

    #[test]
    fn a_spent_counter_stops_sealing() {
        let key = channel_key(&secret(), &nonce());
        let mut s = Sealer::new(key, Direction::SenderToReceiver);
        s.set_seq(u32::MAX - 1);
        assert!(s.seal(MessageType::InputEvent, &[1]).is_some());
        assert!(s.seal(MessageType::InputEvent, &[1]).is_none(), "open a new channel");
    }
}
