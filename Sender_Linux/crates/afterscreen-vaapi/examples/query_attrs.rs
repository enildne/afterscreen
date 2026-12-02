use afterscreen_vaapi::sys::*;
use afterscreen_vaapi::Device;
fn main() {
    let dev = Device::open_intel().unwrap();
    unsafe {
        for (name, ty) in [
            ("EncMaxRefFrames", VAConfigAttribType_VAConfigAttribEncMaxRefFrames),
            ("EncQualityRange", VAConfigAttribType_VAConfigAttribEncQualityRange),
            ("EncSliceStructure", VAConfigAttribType_VAConfigAttribEncSliceStructure),
            ("EncMaxSlices", VAConfigAttribType_VAConfigAttribEncMaxSlices),
            ("EncHEVCFeatures", VAConfigAttribType_VAConfigAttribEncHEVCFeatures),
            ("EncHEVCBlockSizes", VAConfigAttribType_VAConfigAttribEncHEVCBlockSizes),
            ("EncDirtyRect", VAConfigAttribType_VAConfigAttribEncDirtyRect),
            ("EncROI", VAConfigAttribType_VAConfigAttribEncROI),
        ] {
            let mut a = [VAConfigAttrib { type_: ty, value: 0 }];
            let r = vaGetConfigAttributes(dev.raw_display(), VAProfile_VAProfileHEVCMain10, VAEntrypoint_VAEntrypointEncSliceLP, a.as_mut_ptr(), 1);
            let v = a[0].value;
            if r == 0 && v != VA_ATTRIB_NOT_SUPPORTED { println!("{name:20} = {v:#010x}"); } else { println!("{name:20} = not supported"); }
        }
    }
}
