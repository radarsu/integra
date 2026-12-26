//! Writes every shader module exactly as the renderer assembles it, for each tier and for the
//! variants a renderer is built with, into a directory (`<label>.<tier>.<variant>.wgsl`, spaces
//! in labels as `-`), for checks outside the renderer: `scripts/check-wgsl.mjs` compiles them in
//! a browser's WebGPU. Prints the files and each variant's bytes.
//!
//! The variants: everything on (`full`), each feature off on its own, the clouds flat, the
//! Flat path with what it switches off, and everything off (`plain`), so every file of every
//! module is in some dump.
//!
//! ```sh
//! cargo run -p integra-render --example wgsl -- /tmp/wgsl
//! ```

use integra_render::{CloudDetail, EffectDetail, Tier, Variant, shaders};

fn main() {
    let Some(dir) = std::env::args().nth(1) else {
        eprintln!("usage: wgsl <directory>");
        std::process::exit(2);
    };
    let dir = std::path::PathBuf::from(dir);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        println!("{}", json_error(&format!("cannot create {}: {e}", dir.display())));
        std::process::exit(1);
    }
    let full = Variant::FULL;
    let plain = Variant {
        flat: false,
        clouds: CloudDetail::Off,
        shadows: false,
        soft: false,
        ao: false,
        screen: false,
        shelter: false,
        lens: false,
        effects: EffectDetail::Low,
        skin: false,
        packed: false,
    };
    let variants = [
        ("full", full),
        ("no-shadows", Variant { shadows: false, ..full }),
        ("hard-shadows", Variant { soft: false, ..full }),
        ("no-ao", Variant { ao: false, ..full }),
        ("no-screen", Variant { screen: false, ..full }),
        ("no-shelter", Variant { shelter: false, ..full }),
        ("no-lens", Variant { lens: false, ..full }),
        ("flat-clouds", Variant { clouds: CloudDetail::Flat, ..full }),
        ("low-effects", Variant { effects: EffectDetail::Low, ..full }),
        ("flat", Variant { flat: true, clouds: CloudDetail::Flat, ao: false, lens: false, ..full }),
        ("plain", plain),
        ("flat-plain", Variant { flat: true, ..plain }),
    ];
    let mut files = Vec::new();
    let mut sizes = Vec::new();
    for (tier, name) in [(Tier::Fallback, "fallback"), (Tier::High, "high")] {
        for (suffix, variant) in variants {
            let mut bytes = 0;
            for (label, code) in shaders(tier, variant) {
                let path = dir.join(format!("{}.{name}.{suffix}.wgsl", label.replace(' ', "-")));
                if let Err(e) = std::fs::write(&path, &code) {
                    println!("{}", json_error(&format!("cannot write {}: {e}", path.display())));
                    std::process::exit(1);
                }
                bytes += code.len();
                files.push(format!("{:?}", path.display().to_string()));
            }
            sizes.push(format!("\"{name}.{suffix}\": {bytes}"));
        }
    }
    println!("{{\"ok\": true, \"bytes\": {{{}}}, \"files\": [{}]}}", sizes.join(", "), files.join(", "));
}

/// The render crate has no JSON dependency; Rust's debug quoting is JSON's for plain paths.
fn json_error(message: &str) -> String {
    format!("{{\"ok\": false, \"error\": {message:?}}}")
}
