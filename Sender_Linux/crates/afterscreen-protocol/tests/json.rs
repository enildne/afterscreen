use afterscreen_protocol::cable_score as cs;
use afterscreen_protocol::messages::*;
use afterscreen_protocol::receiver_messages::*;

#[test]
fn hello_encodes_swift_style() {
    let h = Hello { protocol_version: 11, name: "a".into(), model: "b".into(), os_version: "c".into(),
        sender_id: Some("s1".into()), nonce: Some(vec![0; 16]), reads_options: Some(true), ..Default::default() };
    let j: serde_json::Value = serde_json::from_slice(&encode_json(&h)).unwrap();
    assert_eq!(j["senderID"], "s1");
    assert_eq!(j["nonce"], "AAAAAAAAAAAAAAAAAAAAAA==");
    assert_eq!(j["readsOptions"], true);
    assert!(j.get("paired").is_none() && j.get("repair").is_none());
    assert!(j.get("remoteInput").is_none());
    assert_eq!(decode_json::<Hello>(&encode_json(&h)).unwrap(), h);
    let on = Hello { remote_input: Some(true), ..h };
    let on_json = String::from_utf8(encode_json(&on)).unwrap();
    assert!(on_json.contains(r#""remoteInput":true"#));
    assert_eq!(decode_json::<Hello>(&encode_json(&on)).unwrap().remote_input, Some(true));
}

#[test]
fn welcome_decodes_receiver_json() {
    let json = br#"{"protocolVersion":11,"name":"iMac","modelID":"iMac21,1","marketingName":"iMac",
      "osVersion":"15.0","gpuNames":["Apple M1"],"panelPixels":{"width":5120,"height":2880},
      "panelPoints":{"width":2560,"height":1440},"hevcDecode":true,"h264Decode":true,"bc7":true,
      "hevcMain10Decode":true,"audioPlayback":true,"channelToken":42,"receiverID":"recv-1",
      "auth":{"mode":"pair","nonce":"AAAAAAAAAAAAAAAAAAAAAA==","publicKey":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="}}"#;
    let w: Welcome = decode_json(json).unwrap();
    assert_eq!(w.model_id, "iMac21,1");
    assert_eq!(w.auth.as_ref().unwrap().mode, AuthMode::Pair);
    assert_eq!(w.auth.as_ref().unwrap().public_key.as_ref().unwrap().len(), 32);
    assert_eq!(w.channel_token, 42);
    assert_eq!(w.frame_rate(), 60.0);
    let out = String::from_utf8(encode_json(&w)).unwrap();
    assert!(!out.contains("handoverToken"));
}

#[test]
fn welcome_handover_token_roundtrip() {
    let w = Welcome { handover_token: Some(vec![9; 16]), ..Default::default() };
    assert_eq!(decode_json::<Welcome>(&encode_json(&w)).unwrap().handover_token, Some(vec![9; 16]));
}

#[test]
fn config_and_stats_keys() {
    let c = StreamConfig { path: StreamPath::Hybrid, stream_pixels: PixelSize::new(2880, 1620),
        video: Some(VideoLayer { codec: VideoCodec::Hevc, pixels: PixelSize::new(2880, 1620), bitrate: 40_000_000, ten_bit: true }),
        link_kind: LinkKind::Ethernet, test: false, frame_rate: 60.0 };
    let j: serde_json::Value = serde_json::from_slice(&encode_json(&c)).unwrap();
    assert_eq!(j["linkKind"], "ethernet");
    assert_eq!(j["video"]["tenBit"], true);
    assert_eq!(j["path"], "hybrid");
    let s = SenderStats { capture_fps: 60.0, sent_fps: 59.0, ..Default::default() };
    let j: serde_json::Value = serde_json::from_slice(&encode_json(&s)).unwrap();
    assert!(j.get("captureFPS").is_some() && j.get("sentFPS").is_some());
    let r: ReceiverStats = decode_json(br#"{"receivedFPS":1,"displayedFPS":2}"#).unwrap();
    assert_eq!((r.received_fps, r.displayed_fps), (1.0, 2.0));
}

#[test]
fn bye_power_names() {
    let b = Bye { reason: "x".into(), power: Some(ReceiverPower::ShutDown), ..Default::default() };
    let j: serde_json::Value = serde_json::from_slice(&encode_json(&b)).unwrap();
    assert_eq!(j["power"], "shutDown");
}

#[test]
fn cable_score_matches_mac() {
    let near = |a: f64, b: f64| (a - b).abs() < 0.01;
    assert!(near(cs::tile_capacity_gbps(5120, 2880, 60.0), 2.48));
    assert!(near(cs::tile_capacity_gbps(1920, 1080, 60.0), 0.35));
    assert!(near(cs::tile_capacity_gbps(5120, 2880, 120.0), 4.95));
    assert_eq!(cs::score(0.0, 0.0, None, 0.0), 100);
    assert_eq!(cs::score(10.0, 0.0, None, 0.0), 60);
    assert_eq!(cs::score(0.0, 10.0, None, 0.0), 70);
    assert_eq!(cs::score(10.0, 10.0, None, 0.0), 30);
    assert_eq!(cs::score(0.0, 0.0, Some(1.0), 2.0), 85);
    assert_eq!(cs::score(0.0, 0.0, Some(0.0), 2.0), 70);
}

#[test]
fn receiver_options_applying() {
    let o = ReceiverOptions { screens: vec![ScreenInfo { key: "a".into(), ..Default::default() }], screen: Some("a".into()), ..Default::default() };
    let n = o.applying(&ReceiverOptionsChange { screen: Some(String::new()), hud: Some(true), ..Default::default() });
    assert!(n.hud && n.screen.is_none());
    let n = o.applying(&ReceiverOptionsChange { screen: Some("zzz".into()), ..Default::default() });
    assert_eq!(n.screen.as_deref(), Some("a"));
}

#[test]
fn welcome_says_whether_the_receiver_plays_input() {
    let on: Welcome = decode_json(br#"{"inputInjection":true}"#).unwrap();
    assert!(on.plays_input());
    // Older receivers send nothing, and a receiver with it off says false: neither plays input
    assert!(!decode_json::<Welcome>(br#"{}"#).unwrap().plays_input());
    assert!(!decode_json::<Welcome>(br#"{"inputInjection":false}"#).unwrap().plays_input());
    // Nothing is written when it is not known
    assert!(!String::from_utf8(encode_json(&Welcome::default())).unwrap().contains("inputInjection"));
    assert!(String::from_utf8(encode_json(&on)).unwrap().contains(r#""inputInjection":true"#));
}

#[test]
fn receiver_options_know_the_window_presentation_and_full_screen() {
    // The Mac receiver's window presentation must not make the whole options message unreadable
    let window: ReceiverOptions = decode_json(br#"{"presentation":"window"}"#).unwrap();
    assert_eq!(window.presentation, ReceiverPresentation::Window);
    assert!(!window.is_full_screen(), "a window is not full screen unless the receiver says so");
    let full: ReceiverOptions = decode_json(br#"{"presentation":"window","fullScreen":true}"#).unwrap();
    assert!(full.is_full_screen());
    // Older receivers send no fullScreen: the presentation decides
    assert!(decode_json::<ReceiverOptions>(br#"{"presentation":"space"}"#).unwrap().is_full_screen());
    assert!(decode_json::<ReceiverOptions>(br#"{"presentation":"cover"}"#).unwrap().is_full_screen());
    let cover_not_full: ReceiverOptions = decode_json(br#"{"presentation":"cover","fullScreen":false}"#).unwrap();
    assert!(!cover_not_full.is_full_screen());
    let change = ReceiverOptionsChange { presentation: Some(ReceiverPresentation::Window), ..Default::default() };
    assert!(String::from_utf8(encode_json(&change)).unwrap().contains(r#""presentation":"window""#));
}
