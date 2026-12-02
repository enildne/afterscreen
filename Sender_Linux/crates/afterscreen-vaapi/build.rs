use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rustc-link-lib=va");
    println!("cargo:rustc-link-lib=va-drm");
    println!("cargo:rerun-if-changed=wrapper.h");
    let bindings = bindgen::Builder::default()
        .header("wrapper.h")
        .allowlist_function("va.*")
        .allowlist_type("VA.*")
        .allowlist_var("VA_.*")
        .derive_default(true)
        .generate_comments(false)
        .generate()
        .expect("bindgen failed on libva headers");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    bindings.write_to_file(out.join("va_bindings.rs")).unwrap();
}
