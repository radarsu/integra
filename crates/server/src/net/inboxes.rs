//! Where words said to a home reach the sessions of this node (`ControlPush::Heard`, handed here
//! by `fleet::run_control`): every session the control plane holds a claim for here, by its
//! account and claim, with the way to tell it something. The simulation thread knows nothing of
//! it: words said to a home are never a world's.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::Mutex;

use integra_cluster::Epoch;
use integra_protocol::ServerMsg;
use tokio::sync::mpsc;

use super::{CONTROLS, Control};

/// Every session in play here, by its account's lowercase name: its claim, and its control queue.
#[derive(Default)]
pub(crate) struct Inboxes {
    sessions: Mutex<HashMap<String, (Epoch, mpsc::Sender<Control>)>>,
}

impl Inboxes {
    /// The session of `account` under `claim` is told what is said to it through `control` for as
    /// long as the [`Inbox`] answered is kept (in place of an older claim's session; never of a
    /// newer's).
    pub(crate) fn open(&self, account: &str, claim: Epoch, control: mpsc::Sender<Control>) -> Inbox<'_> {
        let key = account.to_ascii_lowercase();
        match self.sessions.lock().unwrap().entry(key.clone()) {
            Entry::Occupied(newer) if newer.get().0 > claim => {}
            Entry::Occupied(mut older) => _ = older.insert((claim, control)),
            Entry::Vacant(free) => _ = free.insert((claim, control)),
        }
        Inbox { inboxes: self, key, claim }
    }

    /// Tell each session `to` names (by account and claim, and still in play here under that
    /// claim) that the character called `from` said `text`. Words take at most half of a
    /// session's control queue and are dropped past that: what it must be told (a move, a
    /// screening) always has room.
    pub(crate) fn heard(&self, to: &[(String, Epoch)], from: &str, text: &str) {
        let sessions = self.sessions.lock().unwrap();
        for (account, claim) in to {
            let Some((kept, control)) = sessions.get(&account.to_ascii_lowercase()) else { continue };
            if kept == claim && control.capacity() > CONTROLS / 2 {
                let heard = ServerMsg::Heard { from: from.to_string(), text: text.to_string() };
                let _ = control.try_send(Control::Message(heard));
            }
        }
    }
}

/// A session's place in [`Inboxes`], given up when dropped (unless a newer claim's session of
/// the account took it meanwhile).
pub(crate) struct Inbox<'a> {
    inboxes: &'a Inboxes,
    key: String,
    claim: Epoch,
}

impl Drop for Inbox<'_> {
    fn drop(&mut self) {
        let mut sessions = self.inboxes.sessions.lock().unwrap();
        if sessions.get(&self.key).is_some_and(|(claim, _)| *claim == self.claim) {
            sessions.remove(&self.key);
        }
    }
}
