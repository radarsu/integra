//! The ISPC texture compressor's prebuilt kernels (`intel_tex_2`) need the C++ runtime, which
//! nothing else links in on GNU targets.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        println!("cargo:rustc-link-lib=stdc++");
    }
}
