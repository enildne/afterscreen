//! A second connection taking over a running session (matches Swift `Handover`).

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

const LABEL: &[u8] = b"afterscreen handover";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role { Sender, Receiver }

fn role_label(r: Role) -> &'static str {
    match r { Role::Sender => "handover-sender", Role::Receiver => "handover-receiver" }
}

/// HMAC(key, label || token), or SHA256(label || token) when admitted without a key.
pub fn secret(key: Option<&[u8]>, token: &[u8]) -> Vec<u8> {
    match key {
        None => {
            let mut h = Sha256::new();
            h.update(LABEL);
            h.update(token);
            h.finalize().to_vec()
        }
        Some(k) => {
            let mut h = <Hmac<Sha256> as Mac>::new_from_slice(k).expect("any key length");
            h.update(LABEL);
            h.update(token);
            h.finalize().into_bytes().to_vec()
        }
    }
}

pub fn proof(secret: &[u8], role: Role, sender_nonce: &[u8], receiver_nonce: &[u8]) -> Vec<u8> {
    let mut h = <Hmac<Sha256> as Mac>::new_from_slice(secret).expect("any key length");
    h.update(role_label(role).as_bytes());
    h.update(sender_nonce);
    h.update(receiver_nonce);
    h.finalize().into_bytes().to_vec()
}
