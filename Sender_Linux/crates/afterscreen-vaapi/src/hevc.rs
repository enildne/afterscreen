//! HEVC parameter sets and slice headers for a low-delay stream: Main10, 4:2:0, one slice per
//! picture, I then P with a single reference, no B frames, no reordering (what the receiver needs).

use crate::bits::{annexb_nal, raw_nal, BitWriter};

pub const NAL_TRAIL_R: u8 = 1;
pub const NAL_IDR_W_RADL: u8 = 19;
pub const NAL_VPS: u8 = 32;
pub const NAL_SPS: u8 = 33;
pub const NAL_PPS: u8 = 34;

/// Level 5.1: up to 8.9 M luma samples at 534 M samples/s (4K at 60 fps fits).
pub const LEVEL_IDC: u8 = 153;
pub const LOG2_CTB: u32 = 6; // 64x64
pub const LOG2_MIN_CB: u32 = 3; // 8x8
pub const LOG2_MAX_POC_LSB: u32 = 8;
pub const DEFAULT_INIT_QP: i32 = 26;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Geometry {
    /// Picture size shown.
    pub width: u32,
    pub height: u32,
    /// Main 10 (10-bit video) when true, Main (8-bit) otherwise.
    pub ten_bit: bool,
}

impl Geometry {
    /// Coded size: a multiple of the minimum coding block.
    pub fn coded(&self) -> (u32, u32) {
        let a = 1 << LOG2_MIN_CB;
        (self.width.div_ceil(a) * a, self.height.div_ceil(a) * a)
    }
    pub fn ctus(&self) -> u32 {
        let (cw, ch) = self.coded();
        cw.div_ceil(1 << LOG2_CTB) * ch.div_ceil(1 << LOG2_CTB)
    }
}

fn profile_tier_level(w: &mut BitWriter, ten_bit: bool) {
    w.u(0, 2); // general_profile_space
    w.flag(false); // general_tier_flag
    let idc = if ten_bit { 2 } else { 1 }; // Main 10 or Main
    w.u(idc, 5); // general_profile_idc
    // general_profile_compatibility_flag[0..32): only our own profile is claimed
    for j in 0..32 { w.flag(j == idc as usize); }
    w.flag(true); // progressive_source_flag
    w.flag(false); // interlaced_source_flag
    w.flag(false); // non_packed_constraint_flag
    w.flag(true); // frame_only_constraint_flag
    w.u(0, 32); w.u(0, 12); // 44 reserved bits
    w.u(LEVEL_IDC as u64, 8);
}

pub fn vps_rbsp(ten_bit: bool) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(0, 4); // vps_video_parameter_set_id
    w.flag(true); // vps_base_layer_internal_flag
    w.flag(true); // vps_base_layer_available_flag
    w.u(0, 6); // vps_max_layers_minus1
    w.u(0, 3); // vps_max_sub_layers_minus1
    w.flag(true); // vps_temporal_id_nesting_flag
    w.u(0xffff, 16);
    profile_tier_level(&mut w, ten_bit);
    w.flag(true); // vps_sub_layer_ordering_info_present_flag
    w.ue(1); // vps_max_dec_pic_buffering_minus1: current + one reference
    w.ue(0); // vps_max_num_reorder_pics
    w.ue(0); // vps_max_latency_increase_plus1
    w.u(0, 6); // vps_max_layer_id
    w.ue(0); // vps_num_layer_sets_minus1
    w.flag(false); // vps_timing_info_present_flag
    w.flag(false); // vps_extension_flag
    w.trailing();
    w.finish()
}

pub fn sps_rbsp(g: Geometry) -> Vec<u8> {
    let (cw, ch) = g.coded();
    let mut w = BitWriter::new();
    w.u(0, 4); // sps_video_parameter_set_id
    w.u(0, 3); // sps_max_sub_layers_minus1
    w.flag(true); // sps_temporal_id_nesting_flag
    profile_tier_level(&mut w, g.ten_bit);
    w.ue(0); // sps_seq_parameter_set_id
    w.ue(1); // chroma_format_idc: 4:2:0
    w.ue(cw);
    w.ue(ch);
    // Conformance window, in chroma units (2 luma samples): crop what the coded size adds.
    let (right, bottom) = ((cw - g.width) / 2, (ch - g.height) / 2);
    if right != 0 || bottom != 0 {
        w.flag(true);
        w.ue(0); w.ue(right); w.ue(0); w.ue(bottom);
    } else {
        w.flag(false);
    }
    let depth = if g.ten_bit { 2 } else { 0 };
    w.ue(depth); // bit_depth_luma_minus8
    w.ue(depth); // bit_depth_chroma_minus8
    w.ue(LOG2_MAX_POC_LSB - 4);
    w.flag(true); // sps_sub_layer_ordering_info_present_flag
    w.ue(1); // sps_max_dec_pic_buffering_minus1
    w.ue(0); // sps_max_num_reorder_pics: no reordering
    w.ue(0); // sps_max_latency_increase_plus1
    w.ue(LOG2_MIN_CB - 3); // log2_min_luma_coding_block_size_minus3
    w.ue(LOG2_CTB - LOG2_MIN_CB); // log2_diff_max_min_luma_coding_block_size
    w.ue(0); // log2_min_luma_transform_block_size_minus2
    w.ue(3); // log2_diff_max_min_luma_transform_block_size: 32x32
    w.ue(2); // max_transform_hierarchy_depth_inter
    w.ue(2); // max_transform_hierarchy_depth_intra
    w.flag(false); // scaling_list_enabled_flag
    w.flag(true); // amp_enabled_flag
    w.flag(false); // sample_adaptive_offset_enabled_flag
    w.flag(false); // pcm_enabled_flag
    w.ue(0); // num_short_term_ref_pic_sets
    w.flag(false); // long_term_ref_pics_present_flag
    w.flag(false); // sps_temporal_mvp_enabled_flag
    w.flag(false); // strong_intra_smoothing_enabled_flag: the GPU encoder does not support it
    w.flag(false); // vui_parameters_present_flag: the receiver reads no colour tags
    w.flag(false); // sps_extension_present_flag
    w.trailing();
    w.finish()
}

pub fn pps_rbsp(init_qp: i32) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.ue(0); // pps_pic_parameter_set_id
    w.ue(0); // pps_seq_parameter_set_id
    w.flag(false); // dependent_slice_segments_enabled_flag
    w.flag(false); // output_flag_present_flag
    w.u(0, 3); // num_extra_slice_header_bits
    w.flag(false); // sign_data_hiding_enabled_flag
    w.flag(false); // cabac_init_present_flag
    w.ue(0); // num_ref_idx_l0_default_active_minus1
    w.ue(0); // num_ref_idx_l1_default_active_minus1
    w.se(init_qp - 26); // init_qp_minus26
    w.flag(false); // constrained_intra_pred_flag
    w.flag(false); // transform_skip_enabled_flag
    w.flag(true); // cu_qp_delta_enabled_flag: rate control moves QP per block
    w.ue(0); // diff_cu_qp_delta_depth
    w.se(0); // pps_cb_qp_offset
    w.se(0); // pps_cr_qp_offset
    w.flag(false); // pps_slice_chroma_qp_offsets_present_flag
    w.flag(false); // weighted_pred_flag
    w.flag(false); // weighted_bipred_flag
    w.flag(false); // transquant_bypass_enabled_flag
    w.flag(false); // tiles_enabled_flag
    w.flag(false); // entropy_coding_sync_enabled_flag
    w.flag(false); // pps_loop_filter_across_slices_enabled_flag
    w.flag(false); // deblocking_filter_control_present_flag
    w.flag(false); // pps_scaling_list_data_present_flag
    w.flag(false); // lists_modification_present_flag
    w.ue(0); // log2_parallel_merge_level_minus2
    w.flag(false); // slice_segment_header_extension_present_flag
    w.flag(false); // pps_extension_present_flag
    w.trailing();
    w.finish()
}

/// Slice segment header up to and including byte alignment. `poc_lsb` counts pictures since the IDR.
/// `gpb`: code the inter picture as a B slice whose two reference lists are the same single picture
/// (generalized P and B), which is what the Intel low-power encoder accepts instead of a P slice.
pub fn slice_header_rbsp(idr: bool, poc_lsb: u32, gpb: bool, qp_delta: i32) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.flag(true); // first_slice_segment_in_pic_flag
    if idr {
        w.flag(false); // no_output_of_prior_pics_flag
    }
    w.ue(0); // slice_pic_parameter_set_id
    w.ue(if idr { 2 } else if gpb { 0 } else { 1 }); // slice_type: I, B or P
    if !idr {
        w.u((poc_lsb & ((1 << LOG2_MAX_POC_LSB) - 1)) as u64, LOG2_MAX_POC_LSB); // slice_pic_order_cnt_lsb
        w.flag(false); // short_term_ref_pic_set_sps_flag: coded here
        w.ue(1); // num_negative_pics
        w.ue(0); // num_positive_pics
        w.ue(0); // delta_poc_s0_minus1: the previous picture
        w.flag(true); // used_by_curr_pic_s0_flag
        w.flag(false); // num_ref_idx_active_override_flag
        if gpb {
            w.flag(false); // mvd_l1_zero_flag
        }
        w.ue(0); // five_minus_max_num_merge_cand: 5 candidates
    }
    w.se(qp_delta); // slice_qp_delta
    // byte_alignment(): a one, then zeros
    w.trailing();
    w.finish()
}

pub fn vps_annexb(ten_bit: bool) -> Vec<u8> { annexb_nal(NAL_VPS, &vps_rbsp(ten_bit)) }
pub fn sps_annexb(g: Geometry) -> Vec<u8> { annexb_nal(NAL_SPS, &sps_rbsp(g)) }
pub fn pps_annexb(init_qp: i32) -> Vec<u8> { annexb_nal(NAL_PPS, &pps_rbsp(init_qp)) }
pub fn slice_annexb(idr: bool, poc_lsb: u32, gpb: bool, qp_delta: i32) -> Vec<u8> {
    annexb_nal(if idr { NAL_IDR_W_RADL } else { NAL_TRAIL_R }, &slice_header_rbsp(idr, poc_lsb, gpb, qp_delta))
}

/// VPS, SPS, PPS without start codes, in the order VideoParams carries them.
pub fn parameter_sets(g: Geometry, init_qp: i32) -> Vec<Vec<u8>> {
    vec![raw_nal(NAL_VPS, &vps_rbsp(g.ten_bit)), raw_nal(NAL_SPS, &sps_rbsp(g)), raw_nal(NAL_PPS, &pps_rbsp(init_qp))]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coded_size_and_conformance_window() {
        assert_eq!(Geometry { width: 2560, height: 1600, ten_bit: true }.coded(), (2560, 1600));
        assert_eq!(Geometry { width: 2880, height: 1620, ten_bit: true }.coded(), (2880, 1624));
        assert_eq!(Geometry { width: 2880, height: 1620, ten_bit: true }.ctus(), 45 * 26);
    }

    #[test]
    fn nals_have_start_code_and_type() {
        let sps = sps_annexb(Geometry { width: 2880, height: 1620, ten_bit: true });
        assert_eq!(&sps[..6], &[0, 0, 0, 1, 33 << 1, 1]);
        assert_eq!(vps_annexb(true)[4] >> 1, 32);
        assert_eq!(pps_annexb(26)[4] >> 1, 34);
        assert_eq!(slice_annexb(true, 0, true, 0)[4] >> 1, 19);
        assert_eq!(slice_annexb(false, 1, true, -6)[4] >> 1, 1);
    }

    #[test]
    fn no_unescaped_start_codes_inside_nals() {
        for nal in [vps_annexb(true), sps_annexb(Geometry { width: 2560, height: 1600, ten_bit: true }), pps_annexb(26)] {
            let body = &nal[4..];
            assert!(!body.windows(3).any(|w| w == [0, 0, 1] || w == [0, 0, 0]));
        }
    }

    #[test]
    fn main_and_main10_differ_in_profile_and_bit_depth() {
        let g = |ten_bit| Geometry { width: 2560, height: 1600, ten_bit };
        let (v10, v8) = (vps_rbsp(true), vps_rbsp(false));
        assert_ne!(v10, v8);
        // profile_idc is the 5 bits after profile_space (2) and tier (1) in the first byte of profile_tier_level
        let (s10, s8) = (sps_rbsp(g(true)), sps_rbsp(g(false)));
        assert_ne!(s10, s8);
        assert_eq!(parameter_sets(g(false), 26).len(), 3);
        // The profile byte sits right after the 1-byte header of the SPS rbsp: 4+3+1 bits, then 2+1+5.
        assert_eq!(s10[1] & 0x1f, 2, "Main 10");
        assert_eq!(s8[1] & 0x1f, 1, "Main");
    }
}
