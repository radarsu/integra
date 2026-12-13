//! The **toolkit**: how a game reads to agents and generic tools speaking JSON (server status, the
//! CLI, its RPC, netcheck): a one-glance [`Toolkit::summary`] of a world, and commands written as
//! JSON ([`Toolkit::parse_command`], [`Toolkit::describe_command`]). The operator tools themselves
//! ([`Game::tools`], [`Game::apply`]) are the core's: they are applied inside the simulation, from
//! the ops a tick's input carries, in every replay.
//!
//! None of these touch the simulation, and every method has a neutral default: a game implements
//! `Toolkit` empty to take the command's own serde form.

use crate::game::Game;
use crate::world::World;

/// What agents and generic tools ask of a game: see the [module docs](self).
pub trait Toolkit: Game {
    /// A one-glance summary of a world (a scoreboard, say), shown by server status and by tools
    /// after runs. The default shows nothing.
    fn summary(_world: &World) -> serde_json::Value {
        serde_json::Value::Null
    }

    /// A command from the JSON agents and tools write. The default accepts the command's own
    /// serde form; a game may also accept a friendlier shorthand.
    fn parse_command(value: &serde_json::Value) -> Result<Self::Command, String> {
        serde_json::from_value(value.clone()).map_err(|e| e.to_string())
    }

    /// How to write a command, for `schema` output. The default shows the default command.
    fn describe_command() -> serde_json::Value {
        serde_json::json!({ "example": Self::Command::default() })
    }
}
