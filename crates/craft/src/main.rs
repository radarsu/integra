//! `integra-craft`: make man-made things from their recipes, and bake surfaces other tools have made. A binary of
//! its own, so a tool that calls it never builds a game. Every command prints JSON.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use clap::Parser;
use integra_craft::{job, recipe::Recipe};
use serde_json::{Value, json};

#[derive(Parser)]
#[command(name = "integra-craft", version, about = "Make man-made things: shapes, layered surfaces and baked maps as a GLB. Every command prints JSON.")]
struct Cli {
    #[command(subcommand)]
    what: What,
}

#[derive(clap::Subcommand)]
enum What {
    /// Make things: their models (GLB, and the game's recipe beside each) where their recipes say, under this folder.
    Make {
        /// The things' recipes (JSON).
        #[arg(required = true)]
        recipes: Vec<PathBuf>,
        /// Under this folder instead, with the maps in it to look at.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Half-size maps and a few rays, in seconds: to look at, so only with `--out`.
        #[arg(long, requires = "out")]
        draft: bool,
    },
    /// Bake a surface another tool made: `JOB.json` beside `JOB.bin` (integra_craft::job says what they hold).
    Bake { job: PathBuf },
}

fn main() -> ExitCode {
    match run(Cli::parse().what) {
        Ok(said) => {
            println!("{said}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            println!("{}", json!({ "error": e }));
            ExitCode::FAILURE
        }
    }
}

fn run(what: What) -> Result<Value, String> {
    match what {
        What::Make { recipes, out, draft } => {
            let made = recipes.iter().map(|file| make(file, out.as_deref(), draft)).collect::<Result<Vec<Value>, String>>()?;
            Ok(json!({ "made": made }))
        }
        What::Bake { job } => job::run(&job),
    }
}

fn make(file: &Path, out: Option<&Path>, draft: bool) -> Result<Value, String> {
    let started = Instant::now();
    let recipe = Recipe::read(file)?;
    let made = recipe.make(file.parent().unwrap_or(Path::new(".")), draft)?;
    if let Some(out) = out {
        std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
        for (what, bytes) in ["base", "normal", "orm"].iter().zip(&made.pictures) {
            let path = out.join(format!("{}-{what}.jpg", recipe.name));
            std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    let models = recipe.write(&made, &file.display().to_string(), out.unwrap_or(Path::new(".")))?;
    Ok(json!({
        "name": recipe.name, "models": models, "maps": made.baked.maps.width, "texels_per_metre": made.baked.laid.texels,
        "used": made.baked.laid.used, "seconds": started.elapsed().as_secs_f32(),
    }))
}
