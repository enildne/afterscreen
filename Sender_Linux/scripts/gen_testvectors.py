#!/usr/bin/env python3
"""Independent reference for the protocol known-answer vectors (spec -> bytes).

Written from the Swift/C# sources without sharing code with the Rust crate, so a
passing Rust test means two implementations agree. Output: testvectors/protocol.json
Requires: python3 -I with `cryptography`.
"""
import hashlib, hmac, json, struct, sys
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey
from cryptography.hazmat.primitives.kdf.hkdf import HKDF
from cryptography.hazmat.primitives import hashes, serialization

def raw_pub(k):
    return k.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)

def transcript(sid, rid, sn, rn, sk, rk):
    out = b""
    for p in (sid.encode(), rid.encode(), sn, rn, sk, rk):
        out += struct.pack(">I", len(p)) + p
    return out

def mac(key, label, t, extra=b""):
    return hmac.new(key, label.encode() + t + extra, hashlib.sha256).digest()

s_sec = bytes(range(1, 33)); r_sec = bytes(range(101, 133))
s = X25519PrivateKey.from_private_bytes(s_sec); r = X25519PrivateKey.from_private_bytes(r_sec)
sn = bytes(range(16)); rn = bytes(range(200, 216))
t = transcript("mac", "imac", sn, rn, raw_pub(s), raw_pub(r))
shared = s.exchange(r.public_key())
assert shared == r.exchange(s.public_key())
session = HKDF(algorithm=hashes.SHA256(), length=32, salt=t, info=b"afterscreen pairing").derive(shared)
code = "123456"
pair_key = mac(session, "pairing-key", t, code.encode())
h = lambda b: b.hex()

token = bytes(range(50, 66)); hkey = bytes(range(70, 102))
hs = hmac.new(hkey, b"afterscreen handover" + token, hashlib.sha256).digest()
hs_open = hashlib.sha256(b"afterscreen handover" + token).digest()
def hproof(sec, role): return hmac.new(sec, role.encode() + sn + rn, hashlib.sha256).digest()

def frame(typ, flags, payload): return struct.pack("<BBHI", typ, flags, 0, len(payload)) + payload

def tile_hdr(idx, w, hgt, tb, runs, chunks, data=b""):
    b = struct.pack("<IHHBBH", idx, w, hgt, tb, len(chunks), len(runs))
    for row, first, cnt, fmt in runs: b += struct.pack("<HHHBB", row, first, cnt, fmt, 0)
    for raw, lz in chunks: b += struct.pack("<II", raw, lz)
    while len(b) % 16: b += b"\0"
    return b + data

V = {
 "pairing": {
  "senderSecret": h(s_sec), "receiverSecret": h(r_sec),
  "senderNonce": h(sn), "receiverNonce": h(rn),
  "senderPublic": h(raw_pub(s)), "receiverPublic": h(raw_pub(r)),
  "transcript": h(t), "sharedSecret": h(shared), "sessionKey": h(session),
  "code": code,
  "confirm": h(mac(session, "pair-confirm", t, code.encode())),
  "pairedProof": h(mac(session, "pair-done", t)),
  "pairingKey": h(pair_key),
  "proofSender": h(mac(pair_key, "auth-sender", t)),
  "proofReceiver": h(mac(pair_key, "auth-receiver", t)),
 },
 "handover": {
  "token": h(token), "key": h(hkey), "senderNonce": h(sn), "receiverNonce": h(rn),
  "secretKeyed": h(hs), "secretOpen": h(hs_open),
  "proofSender": h(hproof(hs, "handover-sender")), "proofReceiver": h(hproof(hs, "handover-receiver")),
  "proofSenderOpen": h(hproof(hs_open, "handover-sender")),
 },
 "framing": [
  {"type": 0x40, "flags": 0, "payload": "010203", "frame": h(frame(0x40, 0, b"\1\2\3"))},
  {"type": 0x10, "flags": 1, "payload": "090807", "frame": h(frame(0x10, 1, b"\t\x08\x07"))},
  {"type": 0x7F, "flags": 0, "payload": "", "frame": h(frame(0x7F, 0, b""))},
 ],
 "tileFrame": {
  "empty_2880x1620_7": h(tile_hdr(7, 2880, 1620, 16, [], [])),
  "videoPresent_128x128_3": h(tile_hdr(3, 128, 128, 16, [(0,0,2,2),(1,0,2,2)], [])),
  "videoMask_128x64_9_marks_0_1": h(tile_hdr(9, 128, 64, 16, [(0,1,1,2)], [])),
  "mixed_192x64_runs_chunks": h(tile_hdr(11, 192, 64, 16, [(0,0,1,0),(0,2,1,1)], [(1024,0),(512,300)], b"\xAA\xBB")),
 },
 "wire": {
  "channelToken_0x01020304": h(struct.pack("<I", 0x01020304)),
  "cursorPos": h(struct.pack("<ffB", 12.5, -3.0, 1)),
  "cursorImage": h(struct.pack("<HHHH", 32, 32, 1, 2) + b"PNG"),
  "brightness_unknown_0.75": h(struct.pack("<ff", -1.0, 0.75)),
  "brightness_400_1.0": h(struct.pack("<ff", 400.0, 1.0)),
  "videoParams_hevc": h(bytes([0, 2]) + struct.pack("<I", 3) + b"\1\2\3" + struct.pack("<I", 1) + b"\4"),
  "videoFrame_key": h(b"\1" + b"\0\0\0\2ab"),
 },
}
out = sys.argv[1] if len(sys.argv) > 1 else "testvectors/protocol.json"
json.dump(V, open(out, "w"), indent=1); print("wrote", out)
