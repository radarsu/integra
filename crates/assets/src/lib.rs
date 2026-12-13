//! # integra-assets
//!
//! What a game's client fetches rather than builds, made offline from the game's data: model
//! assets baked from recipes and scans ([`model`]: `model pack`), recordings packed as FLAC
//! ([`sound`]: `sound pack`) and gzip and brotli sidecars for a web root ([`web`]: `web
//! precompress`) and the VFX library's layers as BC7 ([`vfx`]: `vfx compress`). Nothing here knows a game, so the `integra-assets` binary builds once and stays
//! built while the game changes: a build script that packs a game's assets (the browser client's
//! `scripts/build-web.sh`) runs it instead of the game's `integra` CLI, which links the whole game.
//! `integra-cli` offers the same commands, with the same arguments ([`model::Pack`],
//! [`sound::Pack`], [`web::Precompress`]).

pub mod blocks;
pub mod model;
pub mod sound;
pub mod vfx;
pub mod web;

use std::process::ExitCode;

/// Print a command's answer as JSON; the exit code says whether it went well.
pub fn finish(result: Result<serde_json::Value, String>) -> ExitCode {
    match result {
        Ok(serde_json::Value::Null) => ExitCode::SUCCESS,
        Ok(output) => {
            println!("{}", serde_json::to_string_pretty(&output).expect("JSON values serialise"));
            if output.get("ok") == Some(&serde_json::Value::Bool(false)) {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(error) => {
            println!("{}", serde_json::json!({ "ok": false, "error": error }));
            ExitCode::FAILURE
        }
    }
}
