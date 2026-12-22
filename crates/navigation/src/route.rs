//! What an agent is doing about getting somewhere, as world state ([`Route`]: plain data, a few
//! dozen bytes), when it plans again ([`Replan`]), and how much planning a tick may do
//! ([`Budget`]).
//!
//! The navigation itself is never state: it is worked out from the world, the same everywhere.
//! What an agent found, though, it keeps from one tick to the next (a path is not searched every
//! tick), and that is the game's state like any other: in its snapshots, hashed, sent where the
//! game says, predicted by its clients. So a route holds only what following it needs: the goal it
//! was planned to, the next two corners and how each is reached, and the tick it was planned on.

use crate::profile::Link;
use crate::query::Path;
use bytemuck::{Pod, Zeroable};
use integra_kernel::math::Vec3;
use serde::{Deserialize, Serialize};
use std::cell::Cell;

/// An agent's way somewhere, as far as it keeps it (see the module docs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Route {
    /// Where it was planned to.
    pub goal: Vec3,
    /// The next corners, nearest first; [`Route::count`] of them.
    pub corners: [Vec3; 2],
    /// How each corner is reached ([`Link`]).
    pub links: [u8; 2],
    pub count: u8,
    /// [`Route::WHOLE`], [`Route::PLANNED`].
    pub flags: u8,
    /// The tick it was planned on (its low 32 bits).
    pub planned: u32,
}

impl Route {
    /// The path reached its goal (else it leads as near as there was a way).
    pub const WHOLE: u8 = 1;
    /// It has been planned at all.
    pub const PLANNED: u8 = 2;
    /// The path had more corners than it keeps: once past them it plans again at once.
    pub const MORE: u8 = 4;

    /// The corner it heads for now, and how it gets there.
    pub fn next(&self) -> Option<(Vec3, Link)> {
        (self.count > 0).then(|| (self.corners[0], Link::from_u8(self.links[0])))
    }

    /// The corner after that one, if it keeps one.
    pub fn after(&self) -> Option<(Vec3, Link)> {
        (self.count > 1).then(|| (self.corners[1], Link::from_u8(self.links[1])))
    }

    /// Whether the last plan reached its goal.
    pub fn whole(&self) -> bool {
        self.flags & Route::WHOLE != 0
    }

    /// Keep `path`, planned at `tick` to `goal`.
    pub fn set(&mut self, tick: u64, goal: Vec3, path: &Path) {
        let mut route = Route { goal, planned: tick as u32, flags: Route::PLANNED, ..Route::default() };
        if path.whole {
            route.flags |= Route::WHOLE;
        }
        if path.corners.len() > 2 {
            route.flags |= Route::MORE;
        }
        for (i, c) in path.corners.iter().take(2).enumerate() {
            route.corners[i] = c.at;
            route.links[i] = c.link as u8;
            route.count += 1;
        }
        *self = route;
    }

    /// Past the corner it heads for, once `feet` are within `reach` of it across and within
    /// `rise` of its height: the next one is headed for (and one it no longer keeps is due to be
    /// planned: [`Replan::due`]).
    pub fn advance(&mut self, feet: Vec3, reach: f32, rise: f32) {
        while let Some((at, _)) = self.next() {
            let d = (at - feet).horizontal().length();
            if d > reach || (at.y - feet.y).abs() > rise {
                break;
            }
            self.corners[0] = self.corners[1];
            self.links[0] = self.links[usize::from(!integra_kernel::fault!("navigation.advance_keeps_old_link"))];
            self.corners[1] = Vec3::ZERO;
            self.links[1] = 0;
            self.count -= 1;
        }
    }

    /// Forget it (nowhere to go).
    pub fn clear(&mut self) {
        *self = Route::default();
    }
}

/// When an agent plans its route again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Replan {
    /// Every this many ticks whatever happened (so a wall wrecked or a hole dug since is seen).
    pub every: u32,
    /// Once the goal is further than this from where it was planned to, metres...
    pub moved: f32,
    /// ...or than this share of the way left to it.
    pub share: f32,
}

impl Replan {
    /// Whether an agent at `feet` with `route` plans again at `tick` towards `goal`: never
    /// planned; past the corners it kept of a longer path; its goal elsewhere ([`Replan::moved`],
    /// [`Replan::share`]); out of corners of a path that did not reach its goal, a quarter of
    /// [`Replan::every`] after it planned (a goal there is no way to is not searched for every
    /// tick); or due ([`Replan::every`]). A crowd that planned together and so falls due together is
    /// spread over ticks by the [`Budget`].
    pub fn due(&self, route: &Route, tick: u64, feet: Vec3, goal: Vec3) -> bool {
        if route.flags & Route::PLANNED == 0 || (route.count == 0 && route.flags & Route::MORE != 0) {
            return true;
        }
        let since = (tick as u32).wrapping_sub(route.planned);
        if route.count == 0 && !route.whole() && since >= self.every / 4 {
            return true;
        }
        let shift = (goal - route.goal).length();
        let left = (goal - feet).length();
        if shift > self.moved && shift > left * self.share {
            return true;
        }
        since > self.every || (since == self.every && !integra_kernel::fault!("navigation.replan_a_tick_late"))
    }
}

/// How many entrances the searches of one tick may expand together, handed out in the order they
/// are asked for (a game asks for its agents in entity order): a search that does not fit waits
/// for a later tick, its agent following the route it has. The cost of a search is known once it
/// is run (what it expanded), so the one that crosses the budget still finishes; nothing after it
/// begins.
#[derive(Debug)]
pub struct Budget {
    left: Cell<u32>,
    /// The most one search may expand.
    pub each: u32,
}

impl Budget {
    /// What a search costs of a budget besides the entrances it expands, in entrances: the work
    /// every search does (its fields at both ends, refining its first stretch, pulling it
    /// straight) is about what expanding this many costs.
    pub const SEARCH: u32 = 48;

    pub fn new(total: u32, each: u32) -> Budget {
        Budget { left: Cell::new(total), each }
    }

    /// Whether a search may begin now.
    pub fn open(&self) -> bool {
        self.left.get() > 0
    }

    /// Count what a search expanded, and what every search costs whatever it expands
    /// ([`Budget::SEARCH`]).
    pub fn spend(&self, expanded: u32) {
        self.left.set(self.left.get().saturating_sub(expanded + Budget::SEARCH));
    }

    /// What is left this tick.
    pub fn left(&self) -> u32 {
        self.left.get()
    }
}
