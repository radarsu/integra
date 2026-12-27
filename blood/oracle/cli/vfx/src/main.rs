//! The Rust engine's `vfx` tools bound to the studio.json of the folder it runs in, as the port's program binds
//! them (`cli/vfx/studio.blood`): what `cli/vfx/golden_tests.blood` and `compare.sh` compare with.
use clap::{FromArgMatches, Subcommand};
use integra_cli::vfx::{Figure, Game, VfxCommand};
use std::collections::BTreeMap;

/// of the port.
#[cfg(not(feature = "platform"))]
mod libm {
    use integra_kernel::math;
    #[unsafe(no_mangle)]
    extern "C" fn sinf(x: f32) -> f32 { math::sin(x) }
    #[unsafe(no_mangle)]
    extern "C" fn cosf(x: f32) -> f32 { math::cos(x) }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn sincosf(x: f32, s: *mut f32, c: *mut f32) { unsafe { (*s, *c) = math::sin_cos(x) } }
    #[unsafe(no_mangle)]
    extern "C" fn tanf(x: f32) -> f32 { math::tan(x) }
    #[unsafe(no_mangle)]
    extern "C" fn acosf(x: f32) -> f32 { math::acos(x) }
    #[unsafe(no_mangle)]
    extern "C" fn asinf(x: f32) -> f32 { math::asin(x) }
    #[unsafe(no_mangle)]
    extern "C" fn atan2f(y: f32, x: f32) -> f32 { math::atan2(y, x) }
    #[unsafe(no_mangle)]
    extern "C" fn expf(x: f32) -> f32 { math::exp(x) }
    #[unsafe(no_mangle)]
    extern "C" fn exp2f(x: f32) -> f32 { math::powf(2.0, x) }
    #[unsafe(no_mangle)]
    extern "C" fn logf(x: f32) -> f32 { math::ln(x) }
    #[unsafe(no_mangle)]
    extern "C" fn log10f(x: f32) -> f32 { math::ln(x) / std::f32::consts::LN_10 }
    #[unsafe(no_mangle)]
    extern "C" fn powf(x: f32, y: f32) -> f32 { math::powf(x, y) }
    #[unsafe(no_mangle)]
    extern "C" fn cbrtf(x: f32) -> f32 { math::powf(x, 1.0 / 3.0) }
    #[unsafe(no_mangle)]
    extern "C" fn hypotf(x: f32, y: f32) -> f32 { math::hypot(x, y) }
}
#[derive(serde::Deserialize)]
struct Studio {
    library: std::path::PathBuf,
    presets: Vec<Preset>,
    figure: Option<Stood>,
    sizes: BTreeMap<String, f32>,
}

#[derive(serde::Deserialize)]
struct Preset {
    name: String,
    vfx: integra_vfx::Quality,
    settings: integra_render::Settings,
}

#[derive(serde::Deserialize)]
struct Stood {
    recipe: std::path::PathBuf,
    style: Option<std::path::PathBuf>,
}

fn main() -> std::process::ExitCode {
    let read = std::fs::read("studio.json").expect("studio.json");
    let studio: Studio = serde_json::from_slice(&read).expect("studio.json");
    let (presets, sizes) = (studio.presets, studio.sizes);
    let game = Game {
        library: studio.library,
        preset: Box::new(move |name| {
            let names = presets.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ");
            let found = presets.iter().find(|p| p.name == name);
            found.map(|p| (p.settings, p.vfx)).ok_or_else(|| format!("studio.json has no preset `{name}` (it has {names})"))
        }),
        figure: studio.figure.map(|f| Figure { recipe: f.recipe, style: f.style }),
        sizes: Box::new(move || sizes.clone()),
        things: Box::new(Vec::new),
    };
    let command = VfxCommand::augment_subcommands(clap::Command::new("vfx").subcommand_required(true));
    let command = VfxCommand::from_arg_matches(&command.get_matches()).expect("the command");
    match integra_cli::vfx::run(command, &game) {
        Ok(value) => {
            println!("{}", serde_json::to_string_pretty(&value).expect("JSON"));
            std::process::ExitCode::from((value["ok"] == false) as u8)
        }
        Err(why) => {
            println!("{}", serde_json::json!({ "ok": false, "error": why }));
            std::process::ExitCode::FAILURE
        }
    }
}
