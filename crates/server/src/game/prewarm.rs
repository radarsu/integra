//! Building instances ahead of the travellers who are about to go there.
//!
//! An instance (`Hosting::instance`) is built the first time the rules send an actor there, and
//! the actor waits where it is while it is built or loaded (`moves`): a road's territory is
//! loaded from its last save, its journal replayed, or generated from its seed, which a player
//! sees as a loading screen. So about once a second, with the rest of the server's chores, every
//! partition that stepped is asked which instances its actors go to soon (`Hosting::soon`: a
//! player walking up to a village's road gate), and each one named that is neither hosted nor
//! being made here, nor asked for already, is *prewarmed*: its place in the fleet is asked for as
//! a departure's would be (located, else placed by the control plane, in this node's region,
//! [`ToFleet::Prewarm`]), and when it is this node's, it is built here exactly as for a departure
//! (under the lease's epoch, on a thread of its own, loaded if the game keeps it), with nobody
//! waiting for it. The departure that follows finds it hosted and moves its actor in the same
//! tick, or finds it being made and waits for it as always. One placed on another node is left
//! to that node, which the control plane told to host it (and is not asked about again for
//! [`COOL_DOWN`], as one that could not be placed is not).
//!
//! **What it must not do.** Prewarming is a hint and costs the simulation thread a little once a
//! second: the game's answer per partition that stepped, and a few lookups. At most
//! [`MAX_PREWARMS`] are asked for or being made at once (a village full of players at its gates
//! does not start a build per road at once); an answer the fleet never gives is forgotten after
//! [`ANSWER_WAIT`]. A prewarmed instance nobody arrives in is vacant from the start, so it is let
//! go as any vacant instance is (`release`: after `release::LET_GO_AFTER`, saved first if it is
//! kept), and an instance let go that way is not prewarmed again for [`COOL_DOWN`]: a player
//! lingering at a gate rebuilds it at most once per `LET_GO_AFTER` + `COOL_DOWN`, never every
//! second. A departure there is never held back by any of this.

use super::*;

/// The most instances asked for or being made for a prewarm at once.
pub(crate) const MAX_PREWARMS: usize = 2;
/// How long an instance let go for being vacant is not prewarmed again.
pub(crate) const COOL_DOWN: Duration = Duration::from_secs(60);
/// How long the fleet's answer to a prewarm is waited for before it no longer counts towards
/// [`MAX_PREWARMS`].
pub(crate) const ANSWER_WAIT: Duration = Duration::from_secs(10);

impl<G: Observed + Hosting + Toolkit> Server<G> {
    /// Prewarm what the partitions that stepped say their actors go to soon (see the module
    /// docs), at the server's tick `ticks`.
    pub(crate) fn prewarm(&mut self, ticks: u64) {
        let hz = G::TICK_HZ.max(1) as u64;
        let cool = COOL_DOWN.as_secs() * hz;
        self.cooling.retain(|_, at| ticks.saturating_sub(*at) < cool);
        // Being made for a prewarm, or asked about within the answer's wait.
        let wait = ANSWER_WAIT.as_secs() * hz;
        let building = &self.building;
        self.prewarming.retain(|name, at| ticks.saturating_sub(*at) < wait || building.iter().any(|b| &b.name == name));
        if self.prewarming.len() >= MAX_PREWARMS {
            return;
        }
        let soon: BTreeSet<String> =
            self.hosted.iter().filter(|h| h.stepped).flat_map(|h| G::soon(h.authority.partition().world())).collect();
        for name in soon {
            if self.prewarming.len() >= MAX_PREWARMS {
                break;
            }
            if self.prewarming.contains_key(&name)
                || self.cooling.contains_key(&name)
                || self.index_of(&name).is_some()
                || self.building.iter().any(|b| b.name == name)
            {
                continue;
            }
            let Some(instance) = G::instance(&name) else { continue };
            let origin = self.me.as_ref().map_or(Origin::UNKNOWN, Me::origin);
            let instance = (instance.level, instance.seed, instance.keep);
            if self.to_fleet(ToFleet::Prewarm { to: name.clone(), instance, origin }) {
                self.prewarming.insert(name, ticks);
            }
        }
    }

    /// The fleet's answer to the prewarm of `to`: hosted on this node under `epoch` (build it
    /// here, unless it is hosted already), or not this node's (nothing to do here, and not asked
    /// again for [`COOL_DOWN`]).
    pub(crate) fn prewarmed(&mut self, to: String, epoch: Option<Epoch>) {
        let instance = G::instance(&to);
        let (Some(epoch), Some(instance)) = (epoch, instance) else {
            if let Some(asked) = self.prewarming.remove(&to) {
                self.cooling.insert(to, asked);
            }
            return;
        };
        if self.index_of(&to).is_some() {
            self.prewarming.remove(&to);
            return;
        }
        // Being made already (a departure got there first): it only takes the lease's epoch.
        let make = self.make(&to, instance.keep, epoch);
        let (level, seed) = (instance.level, instance.seed);
        let plan = Plan { name: to.clone(), level, seed, make, epoch: Some(epoch), on_demand: true, founded: false };
        if let Err((why, _)) = self.build(plan, Vec::new(), "a prewarm (players near the way there)") {
            eprintln!("integra-server: {why}");
            self.prewarming.remove(&to);
        }
    }
}
