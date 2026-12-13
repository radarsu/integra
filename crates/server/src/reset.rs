//! Starting the whole game over: what belongs to a node of it.
//!
//! A reset is the control plane's (an admin's `reset_game`, `ControlRequest::Reset`): it erases
//! the accounts and tells every node (`ControlPush::Reset`), which lets every partition go
//! without saving and erases every world the stored worlds hold ([`erase`], on the save writer's
//! thread, so nothing is loaded before it is gone). A standalone server also starts over by
//! itself when what it keeps does not fit this build ([`unfit_worlds`], or a control plane's
//! database another game or build wrote).
//!
//! A stored world is everything under its partition's name (`<name>/<epoch>/…`,
//! `integra_host::Store`): every name in the worlds is one, and nothing else is kept there.

use std::collections::BTreeSet;
use std::io;
use std::sync::Arc;

use integra_host::{Backend, Store};
use integra_kernel::{Epoch, Game, Param, Tool};

pub const TOOL: &str = "reset_game";

pub fn tool() -> Tool {
    Tool::new(TOOL, "server", "Erase all worlds, accounts, characters and progress; re-seed admin with the same login")
        .param(Param::text(
            "confirm",
            "Type RESET to erase all game data and disconnect everyone. Reload to sign in again.",
            5,
        ))
}

/// Every partition name `worlds` holds anything under (a key's first part, before a `/`).
fn names(worlds: &Arc<dyn Backend>) -> io::Result<BTreeSet<String>> {
    Ok(worlds.list("")?.into_iter().filter_map(|key| Some(key.split_once('/')?.0.to_string())).collect())
}

/// Erase every partition `worlds` keeps, every epoch of each.
pub(crate) fn erase(worlds: &Arc<dyn Backend>) -> io::Result<()> {
    for name in names(worlds)? {
        Store::new(worlds.clone(), &name, Epoch(0)).erase()?;
    }
    Ok(())
}

/// Why a world `worlds` keeps cannot be loaded by this build of game `G`, if one cannot: it was
/// saved by another game, in another store format (or a layout before epochs), or with another
/// schema.
pub(crate) fn unfit_worlds<G: Game>(worlds: &Arc<dyn Backend>) -> Option<String> {
    let schema = format!("{:016x}", G::schema().fingerprint());
    let names = match names(worlds) {
        Ok(names) => names,
        Err(e) => return Some(format!("the worlds in {} cannot be listed: {e}", worlds.location())),
    };
    for name in names {
        // Read as the newest epoch there could be: the newest complete save of all.
        let store = Store::new(worlds.clone(), &name, Epoch(u64::MAX));
        match store.newest() {
            Ok(Some((_, meta))) if meta.game != G::NAME => return Some(format!("`{name}` is a world of `{}`", meta.game)),
            Ok(Some((_, meta))) if meta.schema != schema => {
                return Some(format!("`{name}` was saved with another schema"));
            }
            Ok(Some(_)) => {}
            // Nothing complete under any epoch: a layout before epochs, or a first save cut short.
            Ok(None) => match store.exists() {
                Ok(true) => {}
                Ok(false) => return Some(format!("`{name}` is stored in a layout this build does not read")),
                Err(e) => return Some(format!("`{name}`: {e}")),
            },
            Err(e) => return Some(format!("`{name}`: {e}")),
        }
    }
    None
}
