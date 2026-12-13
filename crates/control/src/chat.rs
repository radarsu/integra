//! Words said to a home ([`ControlRequest::SayHome`](integra_cluster::ControlRequest)): passed
//! from the node the speaker plays on to every node one of its home's people plays on, at most
//! once and kept nowhere. Who plays where (the accounts' claims) and who lives where (the
//! directory's homes) is all that decides who hears them, so this could be a service of its own.

use std::collections::BTreeMap;

use integra_cluster::{ControlPush, ControlReply, Epoch, NodeId};
use integra_kernel::words;
use integra_protocol::{MAX_SAY_BYTES, Unsaid};

use crate::accounts::Accounts;
use crate::directory::Directory;

/// `account`, playing on node `from`, says `text` to its home: everyone playing whose character
/// the place its own character lives in calls home (itself too) hears it, under its character's
/// name and cleaned up (`words::clean`), each node one of them plays on told once
/// ([`ControlPush::Heard`]) if its link has room for it now.
pub(crate) fn say_home(
    accounts: &Accounts,
    dir: &mut Directory,
    from: NodeId,
    account: &str,
    text: &str,
) -> ControlReply {
    let speaker = accounts.accounts.get(&account.to_ascii_lowercase()).filter(|a| a.claim_node == Some(from));
    let Some(character) = speaker.and_then(|a| a.playing) else {
        return ControlReply::Error(format!("`{account}` does not play on {from}"));
    };
    let Some(people) = dir.home(character).and_then(|home| dir.parts.get(&home)).map(|p| p.homes.clone()) else {
        return ControlReply::Unsaid(Unsaid::Homeless);
    };
    let text = words::clean(text, MAX_SAY_BYTES);
    let Some(name) = accounts.characters.get(&character).map(|c| c.name.clone()).filter(|_| !text.is_empty()) else {
        return ControlReply::Ok;
    };
    let mut nodes: BTreeMap<NodeId, Vec<(String, Epoch)>> = BTreeMap::new();
    for identity in people {
        let Some(owner) = accounts.owner(identity).filter(|a| a.playing == Some(identity)) else { continue };
        if let Some(node) = owner.claim_node {
            nodes.entry(node).or_default().push((owner.name.clone(), owner.claim));
        }
    }
    for (node, to) in nodes {
        if let Some(node) = dir.nodes.get_mut(&node) {
            node.offer(ControlPush::Heard { to, from: name.clone(), text: text.clone() });
        }
    }
    ControlReply::Ok
}
