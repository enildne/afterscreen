//! Known-answer tests against testvectors/protocol.json (made by scripts/gen_testvectors.py).

use afterscreen_protocol::{framing::*, handover, pairing, tile_frame as tf, wire};
use afterscreen_protocol::messages::VideoCodec;
use serde_json::Value;

fn vectors() -> Value {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testvectors/protocol.json");
    serde_json::from_str(&std::fs::read_to_string(p).expect("run scripts/gen_testvectors.py")).unwrap()
}
fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}
fn h(v: &Value, k: &str) -> Vec<u8> { hex(v[k].as_str().unwrap()) }

#[test]
fn pairing_matches_reference() {
    let v = &vectors()["pairing"];
    let s = pairing::KeyPair::from_secret_bytes(h(v, "senderSecret").try_into().unwrap());
    let r = pairing::KeyPair::from_secret_bytes(h(v, "receiverSecret").try_into().unwrap());
    assert_eq!(s.public_key().to_vec(), h(v, "senderPublic"));
    assert_eq!(r.public_key().to_vec(), h(v, "receiverPublic"));
    let t = pairing::Transcript {
        sender_id: "mac".into(), receiver_id: "imac".into(),
        sender_nonce: h(v, "senderNonce"), receiver_nonce: h(v, "receiverNonce"),
        sender_key: s.public_key().to_vec(), receiver_key: r.public_key().to_vec(),
    };
    assert_eq!(t.bytes(), h(v, "transcript"));
    let sk = pairing::session_key(&s, &r.public_key(), &t).unwrap();
    assert_eq!(sk.to_vec(), h(v, "sessionKey"));
    assert_eq!(pairing::session_key(&r, &s.public_key(), &t).unwrap(), sk);
    let code = v["code"].as_str().unwrap();
    assert_eq!(pairing::confirm(&sk, code, &t), h(v, "confirm"));
    assert_eq!(pairing::paired_proof(&sk, &t), h(v, "pairedProof"));
    let key = pairing::pairing_key(&sk, code, &t);
    assert_eq!(key, h(v, "pairingKey"));
    assert_eq!(pairing::proof(&key, pairing::Role::Sender, &t), h(v, "proofSender"));
    assert_eq!(pairing::proof(&key, pairing::Role::Receiver, &t), h(v, "proofReceiver"));
}

#[test]
fn transcript_parts_cannot_shift() {
    let mk = |a: &str, b: &str| pairing::Transcript { sender_id: a.into(), receiver_id: b.into(), ..Default::default() };
    assert_ne!(mk("ab", "c").bytes(), mk("a", "bc").bytes());
}

#[test]
fn proofs_bind_role_and_nonces() {
    let key = [pairing::nonce(), pairing::nonce()].concat();
    let mut t = pairing::Transcript { sender_id: "mac".into(), receiver_id: "imac".into(),
        sender_nonce: pairing::nonce(), receiver_nonce: pairing::nonce(), ..Default::default() };
    let p = pairing::proof(&key, pairing::Role::Sender, &t);
    assert!(pairing::matches(&p, &pairing::proof(&key, pairing::Role::Sender, &t)));
    assert!(!pairing::matches(&p, &pairing::proof(&key, pairing::Role::Receiver, &t)));
    t.receiver_nonce = pairing::nonce();
    assert!(!pairing::matches(&p, &pairing::proof(&key, pairing::Role::Sender, &t)));
    assert_eq!(pairing::code().len(), 6);
}

#[test]
fn handover_matches_reference() {
    let v = &vectors()["handover"];
    let (token, key, sn, rn) = (h(v, "token"), h(v, "key"), h(v, "senderNonce"), h(v, "receiverNonce"));
    let sec = handover::secret(Some(&key), &token);
    assert_eq!(sec, h(v, "secretKeyed"));
    let open = handover::secret(None, &token);
    assert_eq!(open, h(v, "secretOpen"));
    assert_eq!(handover::proof(&sec, handover::Role::Sender, &sn, &rn), h(v, "proofSender"));
    assert_eq!(handover::proof(&sec, handover::Role::Receiver, &sn, &rn), h(v, "proofReceiver"));
    assert_eq!(handover::proof(&open, handover::Role::Sender, &sn, &rn), h(v, "proofSenderOpen"));
}

#[test]
fn framing_matches_reference() {
    for f in vectors()["framing"].as_array().unwrap() {
        let kind = MessageType::from_u8(f["type"].as_u64().unwrap() as u8).unwrap();
        let fr = Frame::with_flags(kind, f["flags"].as_u64().unwrap() as u8, hex(f["payload"].as_str().unwrap()));
        let bytes = hex(f["frame"].as_str().unwrap());
        assert_eq!(fr.encode(), bytes);
        assert_eq!(Frame::decode(&bytes).unwrap(), fr);
    }
}

#[test]
fn frame_reader_streams_and_rejects() {
    let a = Frame::new(MessageType::Ping, vec![1, 2, 3]).encode();
    let b = Frame::new(MessageType::Pong, vec![4]).encode();
    let data = [a.clone(), b].concat();
    let mut r = FrameReader::new(&data[..]);
    assert_eq!(r.next().unwrap().unwrap().kind, MessageType::Ping);
    assert_eq!(r.next().unwrap().unwrap().payload, vec![4]);
    assert!(r.next().unwrap().is_none());
    assert_eq!(FrameReader::new(&a[..5]).next(), Err(FramingError::Truncated));
    assert_eq!(Frame::decode(&[0x99, 0, 0, 0, 0, 0, 0, 0]), Err(FramingError::UnknownType(0x99)));
    let mut big = vec![0x01, 0, 0, 0];
    big.extend_from_slice(&(65u32 << 20).to_le_bytes());
    assert!(matches!(Frame::decode(&big), Err(FramingError::Oversized(_))));
}

#[test]
fn tile_frames_match_reference() {
    let v = &vectors()["tileFrame"];
    let g = tf::TileGeometry::new(2880, 1620);
    assert_eq!(tf::empty(7, &g), h(v, "empty_2880x1620_7"));
    assert_eq!(tf::video_present(3, &tf::TileGeometry::new(128, 128)), h(v, "videoPresent_128x128_3"));
    assert_eq!(tf::video_mask(9, &tf::TileGeometry::new(128, 64), &[0, 1]), h(v, "videoMask_128x64_9_marks_0_1"));
    let g = tf::TileGeometry::new(192, 64);
    let runs = [tf::TileRun::new(0, 0, 1, tf::TileFormat::Bc7), tf::TileRun::new(0, 2, 1, tf::TileFormat::Bc1)];
    assert_eq!(tf::encode(11, &g, &runs, &[(1024, 0), (512, 300)], &[0xAA, 0xBB]), h(v, "mixed_192x64_runs_chunks"));
}

#[test]
fn tile_runs_from_marks() {
    let g = tf::TileGeometry::new(192, 64);
    let runs = tf::TileRun::from_marks(&[1, 0, 1], &g);
    assert_eq!(runs, vec![tf::TileRun::new(0, 0, 1, tf::TileFormat::Bc7), tf::TileRun::new(0, 2, 1, tf::TileFormat::Bc7)]);
    let g = tf::TileGeometry::new(2880, 1620);
    assert_eq!((g.tiles_x(), g.tiles_y(), g.blocks_y()), (45, 26, 405));
    // last row is clipped: 405 - 25*16 = 5 block rows
    assert_eq!(tf::TileRun::new(25, 0, 1, tf::TileFormat::Bc7).blocks(&g), (16, 5));
}

#[test]
fn wire_matches_reference() {
    let v = &vectors()["wire"];
    assert_eq!(wire::channel_token(0x01020304), h(v, "channelToken_0x01020304"));
    assert_eq!(wire::cursor_pos(12.5, -3.0, true), h(v, "cursorPos"));
    assert_eq!(wire::cursor_image(32, 32, 1, 2, b"PNG"), h(v, "cursorImage"));
    assert_eq!(wire::brightness_encode(wire::PanelLight { nits: None, level: 0.75 }), h(v, "brightness_unknown_0.75"));
    assert_eq!(wire::brightness_encode(wire::PanelLight { nits: Some(400.0), level: 1.0 }), h(v, "brightness_400_1.0"));
    let d = wire::brightness_decode(&h(v, "brightness_unknown_0.75")).unwrap();
    assert_eq!((d.nits, d.level), (None, 0.75));
    assert_eq!(wire::video_params(VideoCodec::Hevc, &[&[1, 2, 3], &[4]]), h(v, "videoParams_hevc"));
    assert_eq!(wire::video_frame(true, &[0, 0, 0, 2, b'a', b'b']), h(v, "videoFrame_key"));
}
