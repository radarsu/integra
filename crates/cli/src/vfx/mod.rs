//! `integra vfx`: the loop an agent makes an effect in (`integra-vfx`: effects as data). Write
//! the effect's JSON under the library (`data/vfx/effects/<name>.json`), then
//!
//! - `integra vfx check [dir]` reads every effect of the library and lists every error (a
//!   misspelt field, an unknown texture, ramp, sprite or used effect, an empty window) with the
//!   effect it is in, and each effect's static findings; it fails if there is any error. The
//!   textures' layer files are decoded too ([`library`]).
//! - `integra vfx lint [effect…]` says what is likely wrong with an effect from its data alone
//!   ([`lint`]: `integra_vfx::lint`); it fails on a warning.
//! - `integra vfx explain <effect>` is the effect as the engine sees it ([`explain`]): its file
//!   worked out, where each layer came from, a text timeline, what each quality draws of it and
//!   what that costs ([`drawn`]). No renderer.
//! - `integra vfx catalog` lists everything an author can name ([`catalog`]: the library's
//!   effects, textures and ramps, the format's sprites, shapes, sources, eases and qualities), and
//!   with `--sheets` draws pictures to pick from ([`sheets`]). `integra vfx schema` is the JSON
//!   Schema of an effect file.
//! - `integra vfx preview <effect>` draws it headlessly on a neutral stage ([`stage`]: ground, sky,
//!   sun; a figure for scale, the game's own character for an effect that spawns on a body (its
//!   debris thrown onto the stage's ground and drawn as its meshes); a moving origin for one that
//!   trails, the camera following it) at
//!   evenly spaced ages over its life, at each quality asked for (the game's presets), over a dark
//!   and a bright backdrop: a contact sheet per quality, one sheet of the qualities side by side,
//!   a film per quality (`ffmpeg`), a cost report per quality, and what it **looks** like in
//!   numbers and findings ([`look`]: every picture measured against the empty stage from the same
//!   camera, since an agent cannot watch motion and judges stills poorly; [`shoot`] takes the
//!   pictures). An effect that declares its visual target (`beats`, `low`) is held to it
//!   ([`beats`]): a beat that loses is a finding with its moment, camera, numbers and frame.
//! - `integra vfx bench` times effects on a real GPU, pass by pass ([`bench`]): the stage with 0,
//!   1, 4 and 16 volumes and with a heavy load of effects, at each size and preset asked for;
//!   every effect alone at its densest age (`--each`, its marginal milliseconds, held to a
//!   `--baseline`), each kind of thing the heavy load hands over (`--features`), and milliseconds
//!   per unit of `integra_vfx::Cost` fitted (`--calibrate`).
//! - `integra vfx weigh [name…]` says what is heavy ([`weigh`]): everything of the game that plays an
//!   effect ([`Game::things`]), by what its effects take of a frame, and which heavy one could not come
//!   on gently in a crowd; it fails if any could not.
//! - `integra vfx compare <a> <b>` (or `<effect> --rev <git-rev>`) draws two effects on the same
//!   stage: a sheet with one's row above the other's, a film of them side by side, and both's
//!   look with what changed between them ([`compare`]).
//!
//! `preview` and `compare` play an effect's `volume` layers at the qualities whose renderer draws
//! volumes and its `fog` layers at those whose renderer has volumetric light, and what stands in
//! for either at the others, and list the static findings beside what they measured (`source`:
//! `static` or `measured`), each once at its most severe. Both say whether the effect is within
//! the bar (`warn`, `note`, `over`: how many warnings and notes stand and how many things are
//! over budget) and, with `--strict`, fail unless it is (`ok`), as `lint` fails on a warning.
//!
//! No rebuild: the library is read from disk each run. Generic over the game: its binary hands
//! over where its library is and how a quality's renderer settings are made ([`Game`]).

mod beats;
mod bench;
mod catalog;
mod compare;
mod drawn;
mod explain;
mod library;
mod lint;
mod look;
mod preview;
mod sheets;
mod shoot;
mod stage;
mod weigh;

use std::path::PathBuf;

use integra_render::Settings;
use integra_vfx::Quality;
use serde_json::{Value, json};

pub use bench::BenchArgs;
pub use catalog::CatalogArgs;
pub use compare::CompareArgs;
pub use explain::ExplainArgs;
pub use lint::LintArgs;
pub use preview::PreviewArgs;
pub use stage::{Backdrop, StageArgs};
pub use weigh::WeighArgs;

#[derive(clap::Subcommand)]
pub enum VfxCommand {
    /// Read every effect of a library (`<dir>/ramps.json`, `<dir>/textures/*.json` and their
    /// layer PNGs, `<dir>/effects/*.json`) and list every error, and each effect's static
    /// findings; fails if there is any error.
    Check {
        /// The library (default: the game's).
        dir: Option<PathBuf>,
    },
    /// What is likely wrong with the effects named (or every one), found from their data alone:
    /// each finding with its effect, layer, severity, code and what to change; fails on a `warn`.
    Lint(LintArgs),
    /// The JSON Schema of an effect file: for an editor's validation, or to hold a model's output
    /// to the format.
    Schema,
    /// Everything an author can name: the library's effects (params, uses, cost at each quality),
    /// textures and ramps, and the format's sprites, shapes, sources, eases, roles and qualities;
    /// with `--sheets`, pictures of the ramps, the flipbooks and every effect to pick from.
    Catalog(CatalogArgs),
    /// An effect as the engine sees it: its file worked out (params put in, used effects laid
    /// in), where each layer came from, a text timeline, what each quality draws and what it
    /// costs against the budget, and its static findings. No renderer.
    Explain(ExplainArgs),
    /// Draw an effect headlessly at evenly spaced ages over its life, at each quality asked for,
    /// over a dark and a bright backdrop: contact sheets, films, a cost report, and what it looks
    /// like in numbers and findings (each picture measured against the empty stage). With
    /// `--strict`, fails if a `warn` finding stands or anything is over budget.
    Preview(PreviewArgs),
    /// Draw two effects on the same stage (or one against itself at a git revision, `--rev`): a
    /// sheet with one's row above the other's, a film side by side, both's look and what changed.
    /// With `--strict`, fails if a `warn` finding of the second stands or it is over budget.
    Compare(CompareArgs),
    /// What is heavy: everything of the game that plays an effect (a skill, a monster, a prop, a weather,
    /// the world itself), weighed by what its effects take of a frame at their dearest; fails if a heavy
    /// one could not come on gently in a crowd. No renderer.
    Weigh(WeighArgs),
    /// What effects cost a GPU, pass by pass, from timestamp queries, at each size and preset: the
    /// stage with 0, 1, 4 and 16 volumes and with a heavy load of effects; with `--each`, every
    /// effect alone at its densest age (its marginal milliseconds over the empty stage); with
    /// `--features`, what each kind of thing the heavy load hands over costs; with `--calibrate`,
    /// milliseconds per unit of what `integra_vfx::Cost` counts, fitted. `--out` writes the report,
    /// `--baseline` fails on an effect that got dearer. Needs a real GPU (on WSL:
    /// through `scripts/render.sh`).
    Bench(BenchArgs),
}

/// What the game hands the command: where its library is, and the renderer's settings and the
/// effects' quality of one of its presets by name.
pub struct Game {
    pub library: PathBuf,
    pub preset: Box<dyn Fn(&str) -> Result<(Settings, Quality), String>>,
    /// The character an effect that spawns on a body (`"shape": { "body": ... }`) is staged on:
    /// baked from its recipe and standing in its moveset's idle (none: such an effect is staged
    /// with no body, and spawns nothing there).
    pub figure: Option<Figure>,
    /// The biggest size, metres, any of the game's skills plays each effect for (by name, at its
    /// biggest surge; an effect no skill names is not in it): what `vfx bench --each` plays an
    /// effect at besides its authored size ([`integra_vfx::Effect::scale_for`]).
    pub sizes: Box<dyn Fn() -> std::collections::BTreeMap<String, f32>>,
    /// Everything of the game that plays an effect, and what it plays: what `vfx weigh` weighs.
    pub things: Box<dyn Fn() -> Vec<integra_vfx::Thing>>,
}

/// A character to stage effects on: its recipe, and the moveset its idle is the gait of.
pub struct Figure {
    pub recipe: PathBuf,
    pub style: Option<PathBuf>,
}

pub fn run(command: VfxCommand, game: &Game) -> Result<Value, String> {
    match command {
        VfxCommand::Check { dir } => library::check(dir.as_deref().unwrap_or(&game.library)),
        VfxCommand::Lint(args) => lint::lint(args, game),
        VfxCommand::Schema => Ok(integra_vfx::schema()),
        VfxCommand::Catalog(args) => catalog::catalog(args, game),
        VfxCommand::Explain(args) => explain::explain(args, game),
        VfxCommand::Preview(args) => preview::preview(args, game),
        VfxCommand::Compare(args) => compare::compare(args, game),
        VfxCommand::Weigh(args) => weigh::weigh(args, game),
        VfxCommand::Bench(args) => bench::bench(args, game),
    }
}

fn finite(v: f32) -> Value {
    if v.is_finite() { json!(round(v as f64, 3)) } else { Value::Null }
}

fn round(value: f64, digits: i32) -> f64 {
    let k = 10f64.powi(digits);
    (value * k).round() / k
}
