use crate::sys::*;
use std::ffi::CStr;
use std::fs::File;
use std::os::fd::AsRawFd;

#[derive(Debug, thiserror::Error)]
pub enum VaError {
    #[error("{call}: {msg} ({code})")]
    Va { call: &'static str, code: i32, msg: String },
    #[error("open {0}: {1}")]
    Open(String, std::io::Error),
    #[error("{0}")]
    Other(String),
}

pub(crate) fn check(call: &'static str, st: VAStatus) -> Result<(), VaError> {
    if st == VA_STATUS_SUCCESS as VAStatus {
        return Ok(());
    }
    let msg = unsafe { CStr::from_ptr(vaErrorStr(st)) }.to_string_lossy().into_owned();
    Err(VaError::Va { call, code: st, msg })
}

/// An initialised VA display on a DRM render node.
pub struct Device {
    pub(crate) dpy: VADisplay,
    _file: File,
    pub vendor: String,
}

unsafe impl Send for Device {}
unsafe impl Sync for Device {}

#[derive(Debug, Default, Clone)]
pub struct Capabilities {
    pub vendor: String,
    /// (profile name, entrypoint name)
    pub encode: Vec<(String, String)>,
    pub hevc_main10_rate_control: Vec<&'static str>,
    pub hevc_main10_packed_headers: Vec<&'static str>,
    pub hevc_main10_max_size: Option<(u32, u32)>,
    pub vpp_bgrx_to_p010: bool,
}

impl Device {
    /// Open a render node such as `/dev/dri/renderD128`.
    pub fn open(path: &str) -> Result<Device, VaError> {
        let file = std::fs::OpenOptions::new().read(true).write(true).open(path)
            .map_err(|e| VaError::Open(path.to_string(), e))?;
        unsafe {
            let dpy = vaGetDisplayDRM(file.as_raw_fd());
            if dpy.is_null() {
                return Err(VaError::Other("vaGetDisplayDRM returned null".into()));
            }
            let (mut major, mut minor) = (0, 0);
            check("vaInitialize", vaInitialize(dpy, &mut major, &mut minor))?;
            let vendor = CStr::from_ptr(vaQueryVendorString(dpy)).to_string_lossy().into_owned();
            Ok(Device { dpy, _file: file, vendor })
        }
    }

    /// Find the render node of the Intel GPU (vendor 0x8086), if any.
    pub fn open_intel() -> Result<Device, VaError> {
        let mut nodes: Vec<_> = std::fs::read_dir("/dev/dri").map_err(|e| VaError::Open("/dev/dri".into(), e))?
            .filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("renderD")).collect();
        nodes.sort();
        for n in &nodes {
            let vendor = std::fs::read_to_string(format!("/sys/class/drm/{n}/device/vendor")).unwrap_or_default();
            if vendor.trim() == "0x8086" {
                return Device::open(&format!("/dev/dri/{n}"));
            }
        }
        Err(VaError::Other("no Intel render node found".into()))
    }

    /// The raw VADisplay, for queries not wrapped here.
    pub fn raw_display(&self) -> VADisplay { self.dpy }

    pub fn capabilities(&self) -> Result<Capabilities, VaError> {
        unsafe {
            let n = vaMaxNumProfiles(self.dpy) as usize;
            let mut profiles = vec![0 as VAProfile; n];
            let mut count = 0;
            check("vaQueryConfigProfiles", vaQueryConfigProfiles(self.dpy, profiles.as_mut_ptr(), &mut count))?;
            profiles.truncate(count as usize);
            let mut caps = Capabilities { vendor: self.vendor.clone(), ..Default::default() };
            for &p in &profiles {
                let pn = profile_name(p);
                if !(pn.starts_with("HEVC") || pn.starts_with("H264")) { continue; }
                let ne = vaMaxNumEntrypoints(self.dpy) as usize;
                let mut eps = vec![0 as VAEntrypoint; ne];
                let mut ecount = 0;
                if vaQueryConfigEntrypoints(self.dpy, p, eps.as_mut_ptr(), &mut ecount) != 0 { continue; }
                for &e in &eps[..ecount as usize] {
                    if e == VAEntrypoint_VAEntrypointEncSlice || e == VAEntrypoint_VAEntrypointEncSliceLP {
                        caps.encode.push((pn.to_string(), if e == VAEntrypoint_VAEntrypointEncSliceLP { "EncSliceLP".into() } else { "EncSlice".into() }));
                    }
                }
            }
            // Details for HEVC Main10 low-power encode.
            let (p, e) = (VAProfile_VAProfileHEVCMain10, VAEntrypoint_VAEntrypointEncSliceLP);
            let mut attribs = [
                VAConfigAttrib { type_: VAConfigAttribType_VAConfigAttribRateControl, value: 0 },
                VAConfigAttrib { type_: VAConfigAttribType_VAConfigAttribEncPackedHeaders, value: 0 },
                VAConfigAttrib { type_: VAConfigAttribType_VAConfigAttribMaxPictureWidth, value: 0 },
                VAConfigAttrib { type_: VAConfigAttribType_VAConfigAttribMaxPictureHeight, value: 0 },
            ];
            if vaGetConfigAttributes(self.dpy, p, e, attribs.as_mut_ptr(), attribs.len() as i32) == 0 {
                let rc = attribs[0].value;
                for (bit, name) in [(VA_RC_CBR, "CBR"), (VA_RC_VBR, "VBR"), (VA_RC_CQP, "CQP"), (VA_RC_ICQ, "ICQ"), (VA_RC_VCM, "VCM")] {
                    if rc & bit != 0 { caps.hevc_main10_rate_control.push(name); }
                }
                let ph = attribs[1].value;
                for (bit, name) in [(VA_ENC_PACKED_HEADER_SEQUENCE, "sequence"), (VA_ENC_PACKED_HEADER_PICTURE, "picture"),
                                    (VA_ENC_PACKED_HEADER_SLICE, "slice"), (VA_ENC_PACKED_HEADER_MISC, "misc")] {
                    if ph & bit != 0 { caps.hevc_main10_packed_headers.push(name); }
                }
                if attribs[2].value != VA_ATTRIB_NOT_SUPPORTED && attribs[3].value != VA_ATTRIB_NOT_SUPPORTED {
                    caps.hevc_main10_max_size = Some((attribs[2].value, attribs[3].value));
                }
            }
            // VPP: can the video processing pipeline take BGRx and give P010?
            caps.vpp_bgrx_to_p010 = self.vpp_supports();
            Ok(caps)
        }
    }

    fn vpp_supports(&self) -> bool {
        unsafe {
            let mut cfg = 0;
            if vaCreateConfig(self.dpy, VAProfile_VAProfileNone, VAEntrypoint_VAEntrypointVideoProc, std::ptr::null_mut(), 0, &mut cfg) != 0 {
                return false;
            }
            let mut ctx = 0;
            let ok = vaCreateContext(self.dpy, cfg, 1280, 720, 0, std::ptr::null_mut(), 0, &mut ctx) == 0;
            if ok { vaDestroyContext(self.dpy, ctx); }
            vaDestroyConfig(self.dpy, cfg);
            ok
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) { unsafe { vaTerminate(self.dpy); } }
}

pub fn profile_name(p: VAProfile) -> &'static str {
    match p {
        VAProfile_VAProfileH264ConstrainedBaseline => "H264ConstrainedBaseline",
        VAProfile_VAProfileH264Main => "H264Main",
        VAProfile_VAProfileH264High => "H264High",
        VAProfile_VAProfileHEVCMain => "HEVCMain",
        VAProfile_VAProfileHEVCMain10 => "HEVCMain10",
        _ => "other",
    }
}
