//! `integra-assets`: the asset commands of the `integra` CLI, without a game (see the crate's
//! docs). Every command prints JSON.

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use integra_assets::{finish, model, sound, vfx, web};

#[derive(Parser)]
#[command(name = "integra-assets", version, about = "Make what a game's client fetches. Every command prints JSON.")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Model recipes and scans (integra-model).
    Model {
        #[command(subcommand)]
        command: ModelCommand,
    },
    /// Recorded sounds (integra-audio).
    Sound {
        #[command(subcommand)]
        command: SoundCommand,
    },
    /// The VFX library's layers (BC7 beside each PNG).
    Vfx {
        #[command(subcommand)]
        command: VfxCommand,
    },
    /// A game's web root.
    Web {
        #[command(subcommand)]
        command: WebCommand,
    },
}

#[derive(Subcommand)]
enum ModelCommand {
    Pack(model::Pack),
}

#[derive(Subcommand)]
enum SoundCommand {
    Pack(sound::Pack),
}

#[derive(Subcommand)]
enum VfxCommand {
    Compress(vfx::Compress),
}

#[derive(Subcommand)]
enum WebCommand {
    Precompress(web::Precompress),
}

fn main() -> ExitCode {
    finish(match Cli::parse().command {
        Command::Model { command: ModelCommand::Pack(job) } => model::pack(job),
        Command::Sound { command: SoundCommand::Pack(job) } => sound::pack(job),
        Command::Vfx { command: VfxCommand::Compress(job) } => vfx::compress(job),
        Command::Web { command: WebCommand::Precompress(job) } => web::precompress(job),
    })
}
