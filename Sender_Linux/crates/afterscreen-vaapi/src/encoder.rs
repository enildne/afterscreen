//! BGRx picture in, HEVC Main10 low-delay stream out, on the Intel GPU (VPP then VDEnc).

use crate::device::{check, Device, VaError};
use crate::hevc::{self, Geometry};
use crate::sys::*;
use std::sync::Arc;

const fn fourcc(a: u8, b: u8, c: u8, d: u8) -> u32 { (a as u32) | (b as u32) << 8 | (c as u32) << 16 | (d as u32) << 24 }
pub const FOURCC_NV12: u32 = fourcc(b'N', b'V', b'1', b'2');
pub const FOURCC_P010: u32 = fourcc(b'P', b'0', b'1', b'0');
pub const FOURCC_BGRX: u32 = fourcc(b'B', b'G', b'R', b'X');

#[derive(Debug, Clone, Copy)]
pub struct EncoderConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Target bitrate for constant-bitrate control; ignored with `qp`.
    pub bitrate_bps: u32,
    /// Fixed quantiser (constant QP): predictable quality, bitrate follows the content.
    pub qp: Option<u32>,
    /// HEVC Main 10 (P010) when true; Main (8-bit NV12) for receivers that cannot decode 10-bit.
    pub ten_bit: bool,
}

/// One encoded picture, ready for a VideoFrame message.
#[derive(Debug, Clone)]
pub struct EncodedFrame {
    pub keyframe: bool,
    /// 4-byte big-endian length before each slice NAL; parameter sets, AUD and SEI left out.
    pub avcc: Vec<u8>,
    /// The Annex-B stream as the driver produced it, with our parameter sets in front on a keyframe.
    pub annexb: Vec<u8>,
}

/// A DMA-BUF holding a BGRx picture (what the capture hands over), described for import.
#[derive(Debug, Clone, Copy)]
pub struct DmaBufDesc {
    pub fd: i32,
    /// Identifies the buffer across frames (the DMA-BUF's inode); imported surfaces are cached by it.
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub offset: u32,
    pub size: u32,
    pub modifier: u64,
}

const FOURCC_XRGB8888: u32 = fourcc(b'X', b'R', b'2', b'4');

pub struct HevcEncoder {
    dev: Arc<Device>,
    cfg: EncoderConfig,
    geometry: Geometry,
    coded: (u32, u32),
    vpp_cfg: VAConfigID,
    vpp_ctx: VAContextID,
    enc_cfg: VAConfigID,
    enc_ctx: VAContextID,
    rgb: VASurfaceID,
    yuv: VASurfaceID,
    recon: [VASurfaceID; 2],
    coded_buf: VABufferID,
    rgb_image: VAImage,
    frame_in_gop: u32,
    cur_recon: usize,
    sent_rc: bool,
    pending_bitrate: Option<u32>,
    /// Quantiser for constant-QP control; changeable between pictures.
    qp: u32,
    /// Imported capture buffers by id: (surface, encode counter when last used).
    imported: std::collections::HashMap<(u64, u32, u32), (VASurfaceID, u64)>,
    encodes: u64,
}

unsafe impl Send for HevcEncoder {}

fn pic_ref(id: VASurfaceID, poc: i32, flags: u32) -> VAPictureHEVC {
    let mut p: VAPictureHEVC = unsafe { std::mem::zeroed() };
    p.picture_id = id;
    p.pic_order_cnt = poc;
    p.flags = flags;
    p
}

fn surface(dev: &Device, rt: u32, fourcc: u32, w: u32, h: u32) -> Result<VASurfaceID, VaError> {
    unsafe {
        let mut attr: VASurfaceAttrib = std::mem::zeroed();
        attr.type_ = VASurfaceAttribType_VASurfaceAttribPixelFormat;
        attr.flags = VA_SURFACE_ATTRIB_SETTABLE;
        attr.value.type_ = VAGenericValueType_VAGenericValueTypeInteger;
        attr.value.value.i = fourcc as i32;
        let mut id = 0;
        check("vaCreateSurfaces", vaCreateSurfaces(dev.dpy, rt, w, h, &mut id, 1, &mut attr, 1))?;
        Ok(id)
    }
}

fn buffer(dev: &Device, ctx: VAContextID, kind: VABufferType, size: usize, data: *const u8) -> Result<VABufferID, VaError> {
    unsafe {
        let mut id = 0;
        check("vaCreateBuffer", vaCreateBuffer(dev.dpy, ctx, kind, size as u32, 1, data as *mut _, &mut id))?;
        Ok(id)
    }
}

/// Pack bit fields declared least-significant first, as the C bit-fields are laid out.
fn pack(fields: &[(u32, u32)]) -> u32 {
    let (mut v, mut shift) = (0u32, 0u32);
    for &(val, bits) in fields {
        debug_assert!(val < (1 << bits) || bits == 32, "field value {val} does not fit {bits} bits");
        v |= (val & ((1u64 << bits) - 1) as u32) << shift;
        shift += bits;
    }
    v
}

impl HevcEncoder {
    pub fn new(dev: Arc<Device>, cfg: EncoderConfig) -> Result<Self, VaError> {
        let geometry = Geometry { width: cfg.width, height: cfg.height, ten_bit: cfg.ten_bit };
        let coded = geometry.coded();
        let (rt, fourcc, profile) = if cfg.ten_bit { (VA_RT_FORMAT_YUV420_10, FOURCC_P010, VAProfile_VAProfileHEVCMain10) }
                                    else { (VA_RT_FORMAT_YUV420, FOURCC_NV12, VAProfile_VAProfileHEVCMain) };
        unsafe {
            // Video processing: BGRx -> P010.
            let mut vpp_cfg = 0;
            check("vaCreateConfig(vpp)", vaCreateConfig(dev.dpy, VAProfile_VAProfileNone, VAEntrypoint_VAEntrypointVideoProc, std::ptr::null_mut(), 0, &mut vpp_cfg))?;
            let mut vpp_ctx = 0;
            check("vaCreateContext(vpp)", vaCreateContext(dev.dpy, vpp_cfg, coded.0 as i32, coded.1 as i32, VA_PROGRESSIVE as i32, std::ptr::null_mut(), 0, &mut vpp_ctx))?;

            let rgb = surface(&dev, VA_RT_FORMAT_RGB32, FOURCC_BGRX, cfg.width, cfg.height)?;
            let yuv = surface(&dev, rt, fourcc, coded.0, coded.1)?;
            let recon = [
                surface(&dev, rt, fourcc, coded.0, coded.1)?,
                surface(&dev, rt, fourcc, coded.0, coded.1)?,
            ];

            // Encode: HEVC Main10, low power (VDEnc), CBR, with packed headers from us.
            let mut attribs = [
                VAConfigAttrib { type_: VAConfigAttribType_VAConfigAttribRTFormat, value: rt },
                VAConfigAttrib { type_: VAConfigAttribType_VAConfigAttribRateControl, value: if cfg.qp.is_some() { VA_RC_CQP } else { VA_RC_CBR } },
                VAConfigAttrib { type_: VAConfigAttribType_VAConfigAttribEncPackedHeaders,
                                 value: VA_ENC_PACKED_HEADER_SEQUENCE | VA_ENC_PACKED_HEADER_PICTURE | VA_ENC_PACKED_HEADER_SLICE },
            ];
            let mut enc_cfg = 0;
            check("vaCreateConfig(enc)", vaCreateConfig(dev.dpy, profile, VAEntrypoint_VAEntrypointEncSliceLP,
                attribs.as_mut_ptr(), attribs.len() as i32, &mut enc_cfg))?;
            let mut targets = [yuv, recon[0], recon[1]];
            let mut enc_ctx = 0;
            check("vaCreateContext(enc)", vaCreateContext(dev.dpy, enc_cfg, coded.0 as i32, coded.1 as i32, VA_PROGRESSIVE as i32,
                targets.as_mut_ptr(), targets.len() as i32, &mut enc_ctx))?;
            let coded_buf = buffer(&dev, enc_ctx, VABufferType_VAEncCodedBufferType, (coded.0 * coded.1) as usize, std::ptr::null())?;

            let mut fmt: VAImageFormat = std::mem::zeroed();
            fmt.fourcc = FOURCC_BGRX;
            fmt.byte_order = VA_LSB_FIRST;
            fmt.bits_per_pixel = 32;
            fmt.depth = 24;
            fmt.red_mask = 0x00ff_0000;
            fmt.green_mask = 0x0000_ff00;
            fmt.blue_mask = 0x0000_00ff;
            let mut rgb_image: VAImage = std::mem::zeroed();
            check("vaCreateImage", vaCreateImage(dev.dpy, &mut fmt, cfg.width as i32, cfg.height as i32, &mut rgb_image))?;

            Ok(Self { dev, cfg, geometry, coded, vpp_cfg, vpp_ctx, enc_cfg, enc_ctx, rgb, yuv, recon, coded_buf, rgb_image,
                      frame_in_gop: 0, cur_recon: 0, sent_rc: false, pending_bitrate: None, qp: cfg.qp.unwrap_or(20),
                      imported: Default::default(), encodes: 0 })
        }
    }

    pub fn geometry(&self) -> Geometry { self.geometry }
    pub fn coded_size(&self) -> (u32, u32) { self.coded }

    /// VPS, SPS, PPS as VideoParams carries them (no start codes).
    pub fn parameter_sets(&self) -> Vec<Vec<u8>> { hevc::parameter_sets(self.geometry, self.init_qp()) }

    /// The PPS never changes; the quantiser moves through slice_qp_delta.
    fn init_qp(&self) -> i32 { hevc::DEFAULT_INIT_QP }

    /// Quantiser for the next pictures (constant-QP control only): lower is sharper and bigger.
    pub fn set_qp(&mut self, qp: u32) { self.qp = qp.clamp(10, 40); }
    pub fn qp(&self) -> u32 { self.qp }

    /// New target bitrate, applied from the next frame.
    pub fn set_bitrate(&mut self, bps: u32) { self.pending_bitrate = Some(bps); }

    /// Upload a BGRx picture (`stride` bytes per row) into the RGB surface.
    fn upload(&mut self, bgrx: &[u8], stride: usize) -> Result<(), VaError> {
        let (w, h) = (self.cfg.width as usize, self.cfg.height as usize);
        if stride < w * 4 || bgrx.len() < stride * (h - 1) + w * 4 {
            return Err(VaError::Other("picture smaller than the encoder size".into()));
        }
        unsafe {
            let mut p: *mut std::ffi::c_void = std::ptr::null_mut();
            check("vaMapBuffer(image)", vaMapBuffer(self.dev.dpy, self.rgb_image.buf, &mut p))?;
            let pitch = self.rgb_image.pitches[0] as usize;
            let base = (p as *mut u8).add(self.rgb_image.offsets[0] as usize);
            for y in 0..h {
                std::ptr::copy_nonoverlapping(bgrx.as_ptr().add(y * stride), base.add(y * pitch), w * 4);
            }
            check("vaUnmapBuffer(image)", vaUnmapBuffer(self.dev.dpy, self.rgb_image.buf))?;
            check("vaPutImage", vaPutImage(self.dev.dpy, self.rgb, self.rgb_image.image_id, 0, 0, w as u32, h as u32, 0, 0, w as u32, h as u32))?;
        }
        Ok(())
    }

    /// RGB -> P010 on the GPU with BT.709 and limited range stated explicitly: the receiver reads
    /// every video stream as BT.709 video range (white = 940 in 10 bit).
    fn convert(&mut self, src_surface: VASurfaceID) -> Result<(), VaError> {
        unsafe {
            let src = VARectangle { x: 0, y: 0, width: self.cfg.width as u16, height: self.cfg.height as u16 };
            let mut p: VAProcPipelineParameterBuffer = std::mem::zeroed();
            p.surface = src_surface;
            p.surface_region = &src;
            p.output_region = &src;
            p.surface_color_standard = _VAProcColorStandardType_VAProcColorStandardBT709;
            p.output_color_standard = _VAProcColorStandardType_VAProcColorStandardBT709;
            p.input_color_properties.color_range = VA_SOURCE_RANGE_FULL as u8;
            p.output_color_properties.color_range = VA_SOURCE_RANGE_REDUCED as u8;
            p.input_color_properties.colour_primaries = 1;
            p.input_color_properties.transfer_characteristics = 13; // sRGB
            p.input_color_properties.matrix_coefficients = 0; // RGB
            p.output_color_properties.colour_primaries = 1;
            p.output_color_properties.transfer_characteristics = 13;
            p.output_color_properties.matrix_coefficients = 1; // BT.709
            let buf = buffer(&self.dev, self.vpp_ctx, VABufferType_VAProcPipelineParameterBufferType,
                std::mem::size_of::<VAProcPipelineParameterBuffer>(), &p as *const _ as *const u8)?;
            let r = (|| {
                check("vaBeginPicture(vpp)", vaBeginPicture(self.dev.dpy, self.vpp_ctx, self.yuv))?;
                let mut b = buf;
                check("vaRenderPicture(vpp)", vaRenderPicture(self.dev.dpy, self.vpp_ctx, &mut b, 1))?;
                check("vaEndPicture(vpp)", vaEndPicture(self.dev.dpy, self.vpp_ctx))?;
                check("vaSyncSurface(vpp)", vaSyncSurface(self.dev.dpy, self.yuv))
            })();
            vaDestroyBuffer(self.dev.dpy, buf);
            r
        }
    }

    /// Read back the converted picture's Y plane (10-bit values, row-major, visible size) and the
    /// first Cb/Cr pair. For tests: this is what the encoder will compress.
    pub fn read_converted(&mut self) -> Result<(Vec<u16>, (u16, u16)), VaError> {
        if !self.cfg.ten_bit { return Err(VaError::Other("read_converted is for the 10-bit encoder".into())); }
        unsafe {
            let mut fmt: VAImageFormat = std::mem::zeroed();
            fmt.fourcc = FOURCC_P010;
            fmt.byte_order = VA_LSB_FIRST;
            fmt.bits_per_pixel = 24;
            let mut img: VAImage = std::mem::zeroed();
            check("vaCreateImage(p010)", vaCreateImage(self.dev.dpy, &mut fmt, self.coded.0 as i32, self.coded.1 as i32, &mut img))?;
            let r = (|| {
                check("vaGetImage", vaGetImage(self.dev.dpy, self.yuv, 0, 0, self.coded.0, self.coded.1, img.image_id))?;
                let mut p: *mut std::ffi::c_void = std::ptr::null_mut();
                check("vaMapBuffer", vaMapBuffer(self.dev.dpy, img.buf, &mut p))?;
                let (w, h) = (self.cfg.width as usize, self.cfg.height as usize);
                let y_base = (p as *const u8).add(img.offsets[0] as usize);
                let mut y = Vec::with_capacity(w * h);
                for row in 0..h {
                    let line = std::slice::from_raw_parts(y_base.add(row * img.pitches[0] as usize) as *const u16, w);
                    // P010 keeps the 10 bits in the high bits of each 16-bit word.
                    y.extend(line.iter().map(|v| v >> 6));
                }
                let uv = (p as *const u8).add(img.offsets[1] as usize) as *const u16;
                let c = (*uv >> 6, *uv.add(1) >> 6);
                vaUnmapBuffer(self.dev.dpy, img.buf);
                Ok((y, c))
            })();
            vaDestroyImage(self.dev.dpy, img.image_id);
            r
        }
    }

    /// Convert only (no encode), for checking colour handling.
    pub fn convert_picture(&mut self, bgrx: &[u8], stride: usize) -> Result<(Vec<u16>, (u16, u16)), VaError> {
        self.upload(bgrx, stride)?;
        let src = self.rgb;
        self.convert(src)?;
        self.read_converted()
    }

    /// Encode one picture from CPU memory. `force_idr` starts a new GOP; the first picture is always an IDR.
    pub fn encode(&mut self, bgrx: &[u8], stride: usize, force_idr: bool) -> Result<EncodedFrame, VaError> {
        self.upload(bgrx, stride)?;
        let src = self.rgb;
        self.convert(src)?;
        self.encode_converted(force_idr)
    }

    /// Encode one picture straight from a DMA-BUF: no copy through CPU memory.
    pub fn encode_dmabuf(&mut self, d: &DmaBufDesc, force_idr: bool) -> Result<EncodedFrame, VaError> {
        if d.width != self.cfg.width || d.height != self.cfg.height {
            return Err(VaError::Other("DMA-BUF size differs from the encoder size".into()));
        }
        let src = self.import(d)?;
        self.convert(src)?;
        self.encode_converted(force_idr)
    }

    /// The VA surface for a DMA-BUF, imported once and kept while the buffer keeps coming back.
    fn import(&mut self, d: &DmaBufDesc) -> Result<VASurfaceID, VaError> {
        self.encodes += 1;
        let key = (d.id, d.width, d.height);
        if let Some(e) = self.imported.get_mut(&key) {
            e.1 = self.encodes;
            return Ok(e.0);
        }
        // Buffers the capture stopped using: free their surfaces.
        let (dpy, now) = (self.dev.dpy, self.encodes);
        self.imported.retain(|_, (surf, last)| {
            let keep = now - *last < 64;
            if !keep { unsafe { let mut s = *surf; vaDestroySurfaces(dpy, &mut s, 1); } }
            keep
        });
        unsafe {
            let mut desc: VADRMPRIMESurfaceDescriptor = std::mem::zeroed();
            desc.fourcc = FOURCC_BGRX; // the VA pixel format of the whole surface; the DRM code goes on the layer
            desc.width = d.width;
            desc.height = d.height;
            desc.num_objects = 1;
            desc.objects[0].fd = d.fd;
            desc.objects[0].size = d.size;
            desc.objects[0].drm_format_modifier = d.modifier;
            desc.num_layers = 1;
            desc.layers[0].drm_format = FOURCC_XRGB8888;
            desc.layers[0].num_planes = 1;
            desc.layers[0].object_index[0] = 0;
            desc.layers[0].offset[0] = d.offset;
            desc.layers[0].pitch[0] = d.stride;
            let mut attribs: [VASurfaceAttrib; 2] = std::mem::zeroed();
            attribs[0].type_ = VASurfaceAttribType_VASurfaceAttribMemoryType;
            attribs[0].flags = VA_SURFACE_ATTRIB_SETTABLE;
            attribs[0].value.type_ = VAGenericValueType_VAGenericValueTypeInteger;
            attribs[0].value.value.i = VA_SURFACE_ATTRIB_MEM_TYPE_DRM_PRIME_2 as i32;
            attribs[1].type_ = VASurfaceAttribType_VASurfaceAttribExternalBufferDescriptor;
            attribs[1].flags = VA_SURFACE_ATTRIB_SETTABLE;
            attribs[1].value.type_ = VAGenericValueType_VAGenericValueTypePointer;
            attribs[1].value.value.p = &mut desc as *mut _ as *mut std::ffi::c_void;
            let mut id = 0;
            check("vaCreateSurfaces(dmabuf)", vaCreateSurfaces(self.dev.dpy, VA_RT_FORMAT_RGB32, d.width, d.height, &mut id, 1, attribs.as_mut_ptr(), 2))?;
            self.imported.insert(key, (id, self.encodes));
            Ok(id)
        }
    }

    fn encode_converted(&mut self, force_idr: bool) -> Result<EncodedFrame, VaError> {
        let idr = force_idr || self.frame_in_gop == 0;
        if idr { self.frame_in_gop = 0; }

        let dev = self.dev.clone();
        let dpy = dev.dpy;
        let ctx = self.enc_ctx;
        let (cw, ch) = self.coded;
        let cur = self.recon[self.cur_recon];
        let refp = self.recon[1 - self.cur_recon];
        let poc = self.frame_in_gop;
        let mut bufs: Vec<VABufferID> = Vec::new();
        let mut to_free: Vec<VABufferID> = Vec::new();
        let add = |id: VABufferID, bufs: &mut Vec<VABufferID>, to_free: &mut Vec<VABufferID>| { bufs.push(id); to_free.push(id); };

        unsafe {
            if idr {
                let mut seq: VAEncSequenceParameterBufferHEVC = std::mem::zeroed();
                seq.general_profile_idc = 2;
                seq.general_level_idc = hevc::LEVEL_IDC;
                seq.general_tier_flag = 0;
                // Effectively endless: we ask for an IDR ourselves when the receiver needs one.
                seq.intra_period = 36000;
                seq.intra_idr_period = 36000;
                seq.ip_period = 1; // P frames, no B
                seq.bits_per_second = self.cfg.bitrate_bps;
                seq.pic_width_in_luma_samples = cw as u16;
                seq.pic_height_in_luma_samples = ch as u16;
                seq.seq_fields.value = pack(&[
                    (1, 2),  // chroma_format_idc
                    (0, 1),  // separate_colour_plane_flag
                    (if self.cfg.ten_bit { 2 } else { 0 }, 3),  // bit_depth_luma_minus8
                    (if self.cfg.ten_bit { 2 } else { 0 }, 3),  // bit_depth_chroma_minus8
                    (0, 1),  // scaling_list_enabled_flag
                    (0, 1),  // strong_intra_smoothing_enabled_flag (not supported by the GPU)
                    (1, 1),  // amp_enabled_flag
                    (0, 1),  // sample_adaptive_offset_enabled_flag
                    (0, 1),  // pcm_enabled_flag
                    (0, 1),  // pcm_loop_filter_disabled_flag
                    (0, 1),  // sps_temporal_mvp_enabled_flag
                    (1, 1),  // low_delay_seq
                    (0, 1),  // hierachical_flag
                ]);
                seq.log2_min_luma_coding_block_size_minus3 = (hevc::LOG2_MIN_CB - 3) as u8;
                seq.log2_diff_max_min_luma_coding_block_size = (hevc::LOG2_CTB - hevc::LOG2_MIN_CB) as u8;
                seq.log2_min_transform_block_size_minus2 = 0;
                seq.log2_diff_max_min_transform_block_size = 3;
                seq.max_transform_hierarchy_depth_inter = 2;
                seq.max_transform_hierarchy_depth_intra = 2;
                seq.vui_parameters_present_flag = 0;
                let id = buffer(&dev, ctx, VABufferType_VAEncSequenceParameterBufferType,
                    std::mem::size_of::<VAEncSequenceParameterBufferHEVC>(), &seq as *const _ as *const u8)?;
                add(id, &mut bufs, &mut to_free);
            }

            // Rate control, frame rate, HRD: on the first picture and whenever the bitrate changes.
            if !self.sent_rc || self.pending_bitrate.is_some() {
                if let Some(b) = self.pending_bitrate.take() { self.cfg.bitrate_bps = b; }
                self.sent_rc = true;
                let misc = |kind: VAEncMiscParameterType, payload: &[u8]| -> Result<VABufferID, VaError> {
                    let head = std::mem::size_of::<VAEncMiscParameterBuffer>();
                    let mut v = vec![0u8; head + payload.len()];
                    // VAEncMiscParameterBuffer { type: u32, data[] }: the payload follows the 4-byte type.
                    v[..4].copy_from_slice(&(kind as u32).to_le_bytes());
                    v[4..4 + payload.len()].copy_from_slice(payload);
                    buffer(&dev, ctx, VABufferType_VAEncMiscParameterBufferType, 4 + payload.len(), v.as_ptr())
                };
                if self.cfg.qp.is_none() {
                    let mut rc: VAEncMiscParameterRateControl = std::mem::zeroed();
                    rc.bits_per_second = self.cfg.bitrate_bps;
                    rc.target_percentage = 100;
                    rc.window_size = 1000;
                    rc.initial_qp = hevc::DEFAULT_INIT_QP as u32;
                    rc.min_qp = 10;
                    let rc_bytes = std::slice::from_raw_parts(&rc as *const _ as *const u8, std::mem::size_of_val(&rc));
                    add(misc(VAEncMiscParameterType_VAEncMiscParameterTypeRateControl, rc_bytes)?, &mut bufs, &mut to_free);
                }
                let mut fr: VAEncMiscParameterFrameRate = std::mem::zeroed();
                fr.framerate = self.cfg.fps | (1 << 16);
                let fr_bytes = std::slice::from_raw_parts(&fr as *const _ as *const u8, std::mem::size_of_val(&fr));
                add(misc(VAEncMiscParameterType_VAEncMiscParameterTypeFrameRate, fr_bytes)?, &mut bufs, &mut to_free);
                if self.cfg.qp.is_none() {
                    let mut hrd: VAEncMiscParameterHRD = std::mem::zeroed();
                    hrd.buffer_size = self.cfg.bitrate_bps; // one second
                    hrd.initial_buffer_fullness = self.cfg.bitrate_bps / 2;
                    let hrd_bytes = std::slice::from_raw_parts(&hrd as *const _ as *const u8, std::mem::size_of_val(&hrd));
                    add(misc(VAEncMiscParameterType_VAEncMiscParameterTypeHRD, hrd_bytes)?, &mut bufs, &mut to_free);
                }
            }

            // Packed parameter sets before the picture parameters, on an IDR.
            let mut stream_head: Vec<u8> = Vec::new();
            let packed = |kind: u32, data: &[u8], bufs: &mut Vec<VABufferID>, to_free: &mut Vec<VABufferID>| -> Result<(), VaError> {
                let mut hp: VAEncPackedHeaderParameterBuffer = std::mem::zeroed();
                hp.type_ = kind;
                hp.bit_length = (data.len() * 8) as u32;
                hp.has_emulation_bytes = 1; // already escaped
                let a = buffer(&dev, ctx, VABufferType_VAEncPackedHeaderParameterBufferType,
                    std::mem::size_of::<VAEncPackedHeaderParameterBuffer>(), &hp as *const _ as *const u8)?;
                let b = buffer(&dev, ctx, VABufferType_VAEncPackedHeaderDataBufferType, data.len(), data.as_ptr())?;
                bufs.push(a); bufs.push(b); to_free.push(a); to_free.push(b);
                Ok(())
            };
            if idr {
                let (v, s, p) = (hevc::vps_annexb(self.geometry.ten_bit), hevc::sps_annexb(self.geometry), hevc::pps_annexb(self.init_qp()));
                packed(VAEncPackedHeaderType_VAEncPackedHeaderSequence, &[v.clone(), s.clone(), p.clone()].concat(), &mut bufs, &mut to_free)?;
                stream_head = [v, s, p].concat();
            }

            let mut pic: VAEncPictureParameterBufferHEVC = std::mem::zeroed();
            let invalid = |s: &mut VAPictureHEVC| { s.picture_id = VA_INVALID_SURFACE; s.flags = VA_PICTURE_HEVC_INVALID; };
            pic.decoded_curr_pic = pic_ref(cur, poc as i32, 0);
            for r in pic.reference_frames.iter_mut() { invalid(r); }
            if !idr {
                pic.reference_frames[0] = pic_ref(refp, poc as i32 - 1, VA_PICTURE_HEVC_RPS_ST_CURR_BEFORE);
            }
            pic.coded_buf = self.coded_buf;
            pic.collocated_ref_pic_index = 0xff;
            pic.last_picture = 0;
            pic.pic_init_qp = self.init_qp() as u8;
            pic.diff_cu_qp_delta_depth = 0;
            pic.log2_parallel_merge_level_minus2 = 0;
            pic.nal_unit_type = if idr { hevc::NAL_IDR_W_RADL } else { hevc::NAL_TRAIL_R };
            pic.pic_fields.value = pack(&[
                (idr as u32, 1),                 // idr_pic_flag
                (if idr { 1 } else { 2 }, 3),    // coding_type: I or P
                (1, 1),                          // reference_pic_flag
                (0, 1), (0, 1), (0, 1), (0, 1),  // dependent slices, sign hiding, constrained intra, transform skip
                (1, 1),                          // cu_qp_delta_enabled_flag
                (0, 1), (0, 1), (0, 1),          // weighted pred, bipred, transquant bypass
                (0, 1), (0, 1), (0, 1),          // tiles, entropy sync, loop filter across tiles
                (0, 1), (0, 1), (0, 1), (0, 1),  // lf across slices, scaling list, screen content, gpu weighted
                (0, 1),                          // no_output_of_prior_pics_flag
            ]);
            let id = buffer(&dev, ctx, VABufferType_VAEncPictureParameterBufferType,
                std::mem::size_of::<VAEncPictureParameterBufferHEVC>(), &pic as *const _ as *const u8)?;
            add(id, &mut bufs, &mut to_free);

            // Slice header (packed) and parameters: one slice for the whole picture.
            let gpb = std::env::var_os("AFTERSCREEN_HEVC_P").is_none();
            let qp_delta = if self.cfg.qp.is_some() { self.qp as i32 - hevc::DEFAULT_INIT_QP } else { 0 };
            let slice_hdr = hevc::slice_annexb(idr, poc, gpb, qp_delta);
            packed(VAEncPackedHeaderType_VAEncPackedHeaderSlice, &slice_hdr, &mut bufs, &mut to_free)?;
            let mut sl: VAEncSliceParameterBufferHEVC = std::mem::zeroed();
            sl.slice_segment_address = 0;
            sl.num_ctu_in_slice = self.geometry.ctus();
            sl.slice_type = if idr { 2 } else if gpb { 0 } else { 1 };
            sl.slice_pic_parameter_set_id = 0;
            for r in sl.ref_pic_list0.iter_mut() { invalid(r); }
            for r in sl.ref_pic_list1.iter_mut() { invalid(r); }
            if !idr {
                sl.ref_pic_list0[0] = pic_ref(refp, poc as i32 - 1, VA_PICTURE_HEVC_RPS_ST_CURR_BEFORE);
                if gpb { sl.ref_pic_list1[0] = sl.ref_pic_list0[0]; }
            }
            sl.max_num_merge_cand = 5;
            sl.slice_qp_delta = qp_delta as i8;
            sl.slice_fields.value = pack(&[
                (1, 1), // last_slice_of_pic_flag
                (0, 1), // dependent_slice_segment_flag
                (0, 2), // colour_plane_id
                (0, 1), // slice_temporal_mvp_enabled_flag
                (0, 1), // slice_sao_luma_flag
                (0, 1), // slice_sao_chroma_flag
                (0, 1), // num_ref_idx_active_override_flag
                (0, 1), // mvd_l1_zero_flag
                (0, 1), // cabac_init_flag
                (0, 1), // slice_deblocking_filter_disabled_flag
                (0, 1), // slice_loop_filter_across_slices_enabled_flag
                (0, 1), // collocated_from_l0_flag
            ]);
            let id = buffer(&dev, ctx, VABufferType_VAEncSliceParameterBufferType,
                std::mem::size_of::<VAEncSliceParameterBufferHEVC>(), &sl as *const _ as *const u8)?;
            add(id, &mut bufs, &mut to_free);

            let r = (|| -> Result<(), VaError> {
                check("vaBeginPicture(enc)", vaBeginPicture(dpy, ctx, self.yuv))?;
                check("vaRenderPicture(enc)", vaRenderPicture(dpy, ctx, bufs.as_mut_ptr(), bufs.len() as i32))?;
                check("vaEndPicture(enc)", vaEndPicture(dpy, ctx))?;
                check("vaSyncSurface(enc)", vaSyncSurface(dpy, self.yuv))
            })();
            for b in to_free { vaDestroyBuffer(dpy, b); }
            r?;

            // Read the coded buffer.
            let mut p: *mut std::ffi::c_void = std::ptr::null_mut();
            check("vaMapBuffer(coded)", vaMapBuffer(dpy, self.coded_buf, &mut p))?;
            let mut stream: Vec<u8> = Vec::new();
            let mut seg = p as *const VACodedBufferSegment;
            while !seg.is_null() {
                let s = &*seg;
                stream.extend_from_slice(std::slice::from_raw_parts(s.buf as *const u8, s.size as usize));
                seg = s.next as *const VACodedBufferSegment;
            }
            vaUnmapBuffer(dpy, self.coded_buf);

            let mut annexb = stream_head;
            annexb.extend_from_slice(&stream);
            self.cur_recon = 1 - self.cur_recon;
            self.frame_in_gop += 1;
            Ok(EncodedFrame { keyframe: idr, avcc: to_avcc(&annexb), annexb })
        }
    }
}

/// Annex-B to length-prefixed: keep slice NALs only (types 0-31), as the receiver wants.
pub fn to_avcc(annexb: &[u8]) -> Vec<u8> {
    let mut starts: Vec<(usize, usize)> = Vec::new(); // (nal start, start code len)
    let mut i = 0;
    while i + 3 <= annexb.len() {
        if annexb[i] == 0 && annexb[i + 1] == 0 && annexb[i + 2] == 1 {
            let sc = if i > 0 && annexb[i - 1] == 0 { 4 } else { 3 };
            starts.push((i + 3, sc));
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::new();
    for (k, &(s, _)) in starts.iter().enumerate() {
        let mut e = starts.get(k + 1).map(|&(n, sc)| n - sc).unwrap_or(annexb.len());
        // trailing zero bytes belong to the next start code or padding
        while e > s && annexb[e - 1] == 0 { e -= 1; }
        if e <= s + 1 { continue; }
        let t = (annexb[s] >> 1) & 0x3f;
        if t < 32 {
            out.extend_from_slice(&((e - s) as u32).to_be_bytes());
            out.extend_from_slice(&annexb[s..e]);
        }
    }
    out
}

impl Drop for HevcEncoder {
    fn drop(&mut self) {
        unsafe {
            let d = self.dev.dpy;
            vaDestroyImage(d, self.rgb_image.image_id);
            vaDestroyBuffer(d, self.coded_buf);
            vaDestroyContext(d, self.enc_ctx);
            vaDestroyConfig(d, self.enc_cfg);
            vaDestroyContext(d, self.vpp_ctx);
            vaDestroyConfig(d, self.vpp_cfg);
            for (surf, _) in self.imported.values() { let mut x = *surf; vaDestroySurfaces(d, &mut x, 1); }
            let mut s = [self.rgb, self.yuv, self.recon[0], self.recon[1]];
            vaDestroySurfaces(d, s.as_mut_ptr(), 4);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avcc_keeps_slices_drops_parameter_sets() {
        let stream = [
            vec![0, 0, 0, 1, 0x40, 1, 9, 9], // VPS
            vec![0, 0, 0, 1, 0x42, 1, 8],    // SPS
            vec![0, 0, 0, 1, 0x44, 1, 7],    // PPS
            vec![0, 0, 0, 1, 0x26, 1, 5, 5, 5], // IDR slice
            vec![0, 0, 1, 0x02, 1, 4, 4],    // P slice, 3-byte start code
        ].concat();
        let a = to_avcc(&stream);
        assert_eq!(a, vec![0, 0, 0, 5, 0x26, 1, 5, 5, 5, 0, 0, 0, 4, 0x02, 1, 4, 4]);
    }

    #[test]
    fn bit_packing_is_lsb_first() {
        assert_eq!(pack(&[(1, 1), (2, 3), (1, 1)]), 0b1_010_1);
    }
}
