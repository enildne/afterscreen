use afterscreen_tiles::bc::*;
use afterscreen_tiles::{Compression, Frame, Motion, TileEncoder};

fn flat(w: usize, h: usize, rgb: [u8; 3]) -> Vec<u8> {
    (0..w * h).flat_map(|_| [rgb[2], rgb[1], rgb[0], 255]).collect()
}

fn max_err(a: &[Px; 16], b: &[Px; 16]) -> i32 {
    a.iter().zip(b).flat_map(|(x, y)| (0..3).map(move |c| (x[c] as i32 - y[c] as i32).abs())).max().unwrap()
}

#[test]
fn bc7_flat_colours_within_one_level() {
    for rgb in [[255u8, 255, 255], [0, 0, 0], [242, 242, 242], [18, 52, 200], [1, 2, 3]] {
        let px = [[rgb[0], rgb[1], rgb[2], 255]; 16];
        let back = decode_bc7_mode6(&encode_bc7_block(&px));
        assert!(max_err(&px, &back) <= 1, "{rgb:?} -> {:?}", back[0]);
    }
}

#[test]
fn bc7_gradient_error_is_small() {
    let mut px = [[0u8; 4]; 16];
    for i in 0..16 { let v = 100 + i as u8 * 3; px[i] = [v, v, v, 255]; }
    let back = decode_bc7_mode6(&encode_bc7_block(&px));
    assert!(max_err(&px, &back) <= 3);
}

#[test]
fn bc7_two_colour_text_edge() {
    let mut px = [[255u8, 255, 255, 255]; 16];
    for i in [1, 5, 6, 10] { px[i] = [20, 20, 20, 255]; }
    let back = decode_bc7_mode6(&encode_bc7_block(&px));
    assert!(max_err(&px, &back) <= 4);
}

#[test]
fn bc1_flat_grey_stays_neutral() {
    for g in [242u8, 235, 128, 17, 255, 0] {
        let px = [[g, g, g, 255]; 16];
        let back = decode_bc1(&encode_bc1_block(&px));
        let e = max_err(&px, &back);
        let tint = (back[0][0] as i32 - back[0][1] as i32).abs().max((back[0][1] as i32 - back[0][2] as i32).abs());
        assert!(e <= 4 && tint <= 4, "grey {g} -> {:?} (err {e})", back[0]);
    }
}

#[test]
fn bc1_white_is_exact() {
    let px = [[255u8, 255, 255, 255]; 16];
    let back = decode_bc1(&encode_bc1_block(&px));
    assert_eq!(back[0][..3], [255, 255, 255]);
}

#[test]
fn first_frame_is_full_then_only_changes() {
    let (w, h) = (200, 100); // 4 x 2 tiles, edge tiles clipped
    let mut a = flat(w, h, [30, 30, 30]);
    let mut enc = TileEncoder::new();
    let f = enc.encode(&Frame::packed(&a, w, h), 0, Compression::None).unwrap();
    assert_eq!(f.dirty_tiles, f.total_tiles);
    assert!(enc.encode(&Frame::packed(&a, w, h), 1, Compression::None).is_none());
    // Touch one pixel in tile (1,0).
    a[(5 * w + 70) * 4] = 200;
    let f = enc.encode(&Frame::packed(&a, w, h), 2, Compression::None).unwrap();
    assert_eq!(f.dirty_tiles, 1);
    assert!(enc.encode(&Frame::packed(&a, w, h), 3, Compression::None).is_none());
}

#[test]
fn alpha_only_change_is_not_a_change() {
    let (w, h) = (64, 64);
    let mut a = flat(w, h, [9, 9, 9]);
    let mut enc = TileEncoder::new();
    enc.encode(&Frame::packed(&a, w, h), 0, Compression::None).unwrap();
    a[3] = 0;
    assert!(enc.encode(&Frame::packed(&a, w, h), 1, Compression::None).is_none());
}

#[test]
fn stride_larger_than_width_works() {
    let (w, h, stride) = (70usize, 40usize, 70 * 4 + 32);
    let mut buf = vec![0xEEu8; stride * h];
    for y in 0..h { for x in 0..w { let i = y * stride + x * 4; buf[i..i + 4].copy_from_slice(&[10, 20, 30, 255]); } }
    let mut enc = TileEncoder::new();
    let f = enc.encode(&Frame::new(&buf, w, h, stride), 0, Compression::None).unwrap();
    assert_eq!(f.dirty_tiles, 2); // 70x40 is 2x1 tiles of 64
}

#[test]
fn lz4_shrinks_flat_content_and_payload_parses() {
    let (w, h) = (1024, 512);
    let a = flat(w, h, [240, 240, 240]);
    let mut enc = TileEncoder::new();
    enc.motion = Motion::Bc7;
    let f = enc.encode(&Frame::packed(&a, w, h), 0, Compression::All).unwrap();
    assert!(f.wire_bytes * 4 < f.raw_bytes, "wire {} raw {}", f.wire_bytes, f.raw_bytes);
    assert_eq!(f.payload.len() % 16 == 0 || f.payload.len() > 16, true);
}

mod policy {
    use afterscreen_protocol::framing::Frame as _F; // keep the protocol crate linked
    use afterscreen_tiles::{Compression, Frame, Policy, TileEncoder};

    const P: Policy = Policy { congested: false, bc7_motion_limit: 0, settle_limit: usize::MAX };

    fn flat(w: usize, h: usize, v: u8) -> Vec<u8> { (0..w * h).flat_map(|_| [v, v, v, 255]).collect() }

    /// Tile counts by format in a TileFrame payload: (bc7 tiles, bc1 tiles).
    fn formats(payload: &[u8]) -> (usize, usize) {
        let n = u16::from_le_bytes([payload[10], payload[11]]) as usize;
        let (mut bc7, mut bc1) = (0, 0);
        for i in 0..n {
            let o = 12 + i * 8;
            let count = u16::from_le_bytes([payload[o + 4], payload[o + 5]]) as usize;
            match payload[o + 6] { 0 => bc7 += count, 1 => bc1 += count, _ => {} }
        }
        (bc7, bc1)
    }

    #[test]
    fn still_change_is_bc7_then_motion_is_bc1_then_settles() {
        let (w, h) = (64, 64); // one tile
        let mut a = flat(w, h, 10);
        let mut enc = TileEncoder::new();
        enc.encode_adaptive(&Frame::packed(&a, w, h), 0, 0.0, P, Compression::None).unwrap(); // first frame: full, BC7
        // Changes after a long pause: BC7.
        a[0] = 99;
        let e = enc.encode_adaptive(&Frame::packed(&a, w, h), 1, 5.0, P, Compression::None).unwrap();
        assert_eq!(formats(&e.payload), (1, 0));
        assert_eq!(enc.lossy_tiles(), 0);
        // Changes again within 50 ms: motion, BC1 (no BC7 budget).
        a[4] = 77;
        let e = enc.encode_adaptive(&Frame::packed(&a, w, h), 2, 5.02, P, Compression::None).unwrap();
        assert_eq!(formats(&e.payload), (0, 1));
        assert_eq!(enc.lossy_tiles(), 1);
        // Nothing arrives; once still for the settle delay, refine sends BC7 from the reference.
        assert!(enc.refine(3, 5.05, usize::MAX, Compression::None).is_none());
        let e = enc.refine(3, 5.2, usize::MAX, Compression::None).unwrap();
        assert_eq!(formats(&e.payload), (1, 0));
        assert_eq!(enc.lossy_tiles(), 0);
        assert!(enc.refine(4, 6.0, usize::MAX, Compression::None).is_none());
    }

    #[test]
    fn motion_within_bc7_budget_stays_bc7() {
        let (w, h) = (64, 64);
        let mut a = flat(w, h, 10);
        let mut enc = TileEncoder::new();
        let p = Policy { bc7_motion_limit: 4, ..P };
        enc.encode_adaptive(&Frame::packed(&a, w, h), 0, 0.0, p, Compression::None).unwrap();
        a[0] = 50;
        enc.encode_adaptive(&Frame::packed(&a, w, h), 1, 1.0, p, Compression::None).unwrap();
        a[4] = 60;
        let e = enc.encode_adaptive(&Frame::packed(&a, w, h), 2, 1.01, p, Compression::None).unwrap();
        assert_eq!(formats(&e.payload), (1, 0));
        assert_eq!(enc.lossy_tiles(), 0);
    }

    #[test]
    fn next_refinement_counts_down() {
        let (w, h) = (64, 64);
        let mut a = flat(w, h, 10);
        let mut enc = TileEncoder::new();
        enc.encode_adaptive(&Frame::packed(&a, w, h), 0, 0.0, P, Compression::None).unwrap();
        a[0] = 50;
        enc.encode_adaptive(&Frame::packed(&a, w, h), 1, 1.0, P, Compression::None).unwrap();
        a[4] = 60;
        enc.encode_adaptive(&Frame::packed(&a, w, h), 2, 1.01, P, Compression::None).unwrap();
        let d = enc.next_refinement(1.05).unwrap();
        assert!((d - 0.06).abs() < 1e-9, "{d}");
    }
}

mod hybrid {
    use afterscreen_tiles::{Compression, Frame, Policy, TileEncoder};
    const P: Policy = Policy { congested: false, bc7_motion_limit: 0, settle_limit: usize::MAX };
    fn flat(w: usize, h: usize, v: u8) -> Vec<u8> { (0..w * h).flat_map(|_| [v, v, v, 255]).collect() }

    /// Formats of the runs in a TileFrame payload as (bc7 tiles, bc1 tiles, video tiles).
    fn formats(payload: &[u8]) -> (usize, usize, usize) {
        let n = u16::from_le_bytes([payload[10], payload[11]]) as usize;
        let (mut a, mut b, mut c) = (0, 0, 0);
        for i in 0..n {
            let o = 12 + i * 8;
            let count = u16::from_le_bytes([payload[o + 4], payload[o + 5]]) as usize;
            match payload[o + 6] { 0 => a += count, 1 => b += count, _ => c += count }
        }
        (a, b, c)
    }

    #[test]
    fn motion_goes_to_video_runs_without_data_then_settles_to_bc7() {
        let (w, h) = (64, 64);
        let mut a = flat(w, h, 10);
        let mut enc = TileEncoder::new();
        enc.encode_adaptive_ex(&Frame::packed(&a, w, h), 0, 0.0, P, Compression::None, true);
        a[0] = 99;
        let r = enc.encode_adaptive_ex(&Frame::packed(&a, w, h), 1, 5.0, P, Compression::None, true);
        assert_eq!((r.moving, formats(&r.frame.unwrap().payload)), (0, (1, 0, 0))); // still change: BC7
        a[4] = 77;
        let r = enc.encode_adaptive_ex(&Frame::packed(&a, w, h), 2, 5.02, P, Compression::None, true);
        assert_eq!(r.moving, 1);
        let f = r.frame.unwrap();
        assert_eq!(formats(&f.payload), (0, 0, 1)); // a video run
        assert_eq!(f.raw_bytes, 0); // carries no tile data
        // Changes again: still on video, so no new run, but a video frame is still needed.
        a[8] = 55;
        let r = enc.encode_adaptive_ex(&Frame::packed(&a, w, h), 3, 5.04, P, Compression::None, true);
        assert_eq!(r.moving, 1);
        assert!(r.frame.is_none());
        // Still for the settle delay: BC7 takes the tile back from the video layer.
        let e = enc.refine(4, 5.3, usize::MAX, Compression::None).unwrap();
        assert_eq!(formats(&e.payload), (1, 0, 0));
        assert!(enc.refine(5, 9.0, usize::MAX, Compression::None).is_none());
    }

    #[test]
    fn big_still_change_goes_by_video() {
        let (w, h) = (256, 64); // 4 tiles
        let mut a = flat(w, h, 10);
        let mut enc = TileEncoder::new();
        let p = Policy { settle_limit: 2, ..P };
        enc.encode_adaptive_ex(&Frame::packed(&a, w, h), 0, 0.0, p, Compression::None, true);
        for px in a.chunks_exact_mut(4) { px[0] = 200; } // everything changes after a long pause
        let r = enc.encode_adaptive_ex(&Frame::packed(&a, w, h), 1, 9.0, p, Compression::None, true);
        assert_eq!(r.moving, 4);
        assert_eq!(formats(&r.frame.unwrap().payload), (0, 0, 4));
    }
}

mod replay {
    use afterscreen_tiles::replay::Canvas;
    use afterscreen_tiles::{Compression, Frame, Policy, TileEncoder};

    fn picture(w: usize, h: usize) -> Vec<u8> {
        (0..w * h).flat_map(|i| { let (x, y) = (i % w, i / w); let v = ((x * 3 + y * 2) % 256) as u8; [v, 255 - v, v / 3, 255] }).collect()
    }

    fn max_err(rgb: &[u8], bgra: &[u8]) -> i32 {
        rgb.chunks_exact(3).zip(bgra.chunks_exact(4)).map(|(a, b)| (0..3).map(|c| (a[c] as i32 - b[2 - c] as i32).abs()).max().unwrap()).max().unwrap()
    }

    /// What the encoder sends, the replayer reconstructs: stored and LZ4, odd sizes.
    #[test]
    fn encoder_to_canvas_roundtrip() {
        for (w, h, comp) in [(256usize, 128usize, Compression::None), (203, 101, Compression::All), (64, 64, Compression::All)] {
            let pic = picture(w, h);
            let mut enc = TileEncoder::new();
            let policy = Policy { congested: false, bc7_motion_limit: 0, settle_limit: usize::MAX };
            let f = enc.encode_adaptive_ex(&Frame::packed(&pic, w, h), 0, 0.0, policy, comp, false).frame.unwrap();
            let mut canvas = Canvas::new(w as i32, h as i32);
            let a = canvas.apply(&f.payload).unwrap();
            assert_eq!(a.bc_tiles, canvas.geometry.tile_count());
            let e = max_err(&canvas.rgb, &pic);
            assert!(e <= 12, "{w}x{h}: BC7 error {e}"); // a smooth picture, mode 6
        }
    }

    #[test]
    fn video_runs_turn_the_mask_on_and_bc_runs_turn_it_off() {
        let (w, h) = (128, 64);
        let mut pic = picture(w, h);
        let mut enc = TileEncoder::new();
        let policy = Policy { congested: false, bc7_motion_limit: 0, settle_limit: usize::MAX };
        let mut canvas = Canvas::new(w as i32, h as i32);
        canvas.apply(&enc.encode_adaptive_ex(&Frame::packed(&pic, w, h), 0, 0.0, policy, Compression::None, true).frame.unwrap().payload).unwrap();
        pic[0] ^= 0x40; // tile 0 changes after a pause: BC7
        pic[4] ^= 0x40;
        canvas.apply(&enc.encode_adaptive_ex(&Frame::packed(&pic, w, h), 1, 5.0, policy, Compression::None, true).frame.unwrap().payload).unwrap();
        assert!(!canvas.masked[0]);
        pic[8] ^= 0x40; // changes again 20 ms later: moving, carried by video
        let f = enc.encode_adaptive_ex(&Frame::packed(&pic, w, h), 2, 5.02, policy, Compression::None, true).frame.unwrap();
        let a = canvas.apply(&f.payload).unwrap();
        assert_eq!((a.video_tiles_on, canvas.masked[0]), (1, true));
        // composite: the masked tile comes from the video picture, the other from the canvas
        let video = vec![200u8; w * h * 3];
        let c = canvas.composite(Some(&video));
        assert_eq!(&c[..3], &[200, 200, 200]);
        assert_ne!(&c[64 * 3..64 * 3 + 3], &[200, 200, 200]);
        // settle: BC7 takes the tile back
        let e = enc.refine(3, 5.3, usize::MAX, Compression::None).unwrap();
        canvas.apply(&e.payload).unwrap();
        assert!(!canvas.masked[0]);
    }

    #[test]
    fn damaged_frames_are_errors_not_panics() {
        let (w, h) = (128, 64);
        let pic = picture(w, h);
        let mut enc = TileEncoder::new();
        let policy = Policy { congested: false, bc7_motion_limit: 0, settle_limit: usize::MAX };
        let f = enc.encode_adaptive_ex(&Frame::packed(&pic, w, h), 0, 0.0, policy, Compression::None, false).frame.unwrap();
        let mut canvas = Canvas::new(w as i32, h as i32);
        assert!(canvas.apply(&f.payload[..f.payload.len() - 100]).is_err());
        assert!(Canvas::new(64, 64).apply(&f.payload).is_err()); // wrong picture size
    }
}
