//! Asking the navigation about a world as one profile walks it ([`Query`]): a path
//! ([`Query::path`], or a [`Search`] advanced a slice at a time), whether a straight line is
//! walked ([`Query::raycast`]), the nearest floor it stands on ([`Query::nearest`]) and whether
//! there is floor under a point at all ([`Query::floor`]).

use crate::layer::barrier;
use crate::profile::{Link, Profile};
use crate::search::{Limits, Search};
use crate::source::Source;
use crate::tile::column_at;
use crate::{Asked, Desk, Mesh};
use integra_kernel::math::Vec3;
use std::cell::{RefCell, RefMut};

/// A corner of a path: where (on the floor), and how it is reached from the one before.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    pub at: Vec3,
    pub link: Link,
}

/// A path's corners after where it starts, and whether it reaches the goal (else it leads as
/// near as the search got), with how many entrances the search expanded.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    pub corners: Vec<Corner>,
    pub whole: bool,
    pub expanded: u32,
}

/// How far a straight line is walked ([`Query::raycast`]): to its end (`clear`), or to `reached`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    pub clear: bool,
    pub reached: Vec3,
}

/// The navigation of one world (its [`Source`]) as one [`Profile`] walks it. Made per question
/// or per tick; what it finds it keeps in its [`Mesh`].
pub struct Query<'a> {
    mesh: &'a Mesh,
    source: &'a dyn Source,
    profile: Profile,
    /// There until it is dropped, when it goes back to the mesh.
    desk: RefCell<Option<Box<Desk>>>,
}

impl Drop for Query<'_> {
    fn drop(&mut self) {
        if let Some(desk) = self.desk.take() {
            self.mesh.leave(desk);
        }
    }
}

impl<'a> Query<'a> {
    pub(crate) fn new(mesh: &'a Mesh, source: &'a dyn Source, profile: Profile) -> Query<'a> {
        let desk = mesh.sit(source.epoch(), &profile);
        Query { mesh, source, profile, desk: RefCell::new(Some(desk)) }
    }

    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// A column's width, metres.
    pub fn cell(&self) -> f32 {
        self.mesh.config.cell
    }

    /// What it asks, and the desk to work it out at.
    pub(crate) fn work(&self) -> (Asked<'_>, RefMut<'_, Desk>) {
        let asked = Asked { mesh: self.mesh, source: self.source, profile: &self.profile };
        (asked, RefMut::map(self.desk.borrow_mut(), |desk| &mut **desk.as_mut().expect("kept until it is dropped")))
    }

    /// How far the profile walks in a straight line from `from` (an agent's feet) towards `to`:
    /// all the way (`clear`: onto a floor within a step, or a metre, of `to`'s height), or as far as
    /// `reached` (where the first step it does not walk begins: a wall, a ledge, a drop, too
    /// narrow, or narrower than its berth: [`Profile::berth`]). A start on no floor it stands on reaches nothing.
    pub fn raycast(&self, from: Vec3, to: Vec3) -> Ray {
        let (asked, mut desk) = self.work();
        let land = &mut desk.land;
        let Some(start) = land.locate(asked, from, 0.0) else { return Ray { clear: false, reached: from } };
        let (end, all) = land.walk_line(asked, start, column_at(to.x, self.cell()), column_at(to.z, self.cell()), 0);
        let reached = land.point(asked, end);
        let clear = all && (reached.y - to.y).abs() <= self.profile.step.max(1.0);
        Ray { clear, reached: if clear { Vec3::new(to.x, reached.y, to.z) } else { reached } }
    }

    /// The nearest point to `at` the profile stands on, within `radius` across.
    pub fn nearest(&self, at: Vec3, radius: f32) -> Option<Vec3> {
        let (asked, mut desk) = self.work();
        let spot = desk.land.locate(asked, at, radius)?;
        Some(desk.land.point(asked, spot))
    }

    /// The highest floor under `(at.x, at.z)` from `up` over `at` down to `down` under it, if any
    /// (any floor, whoever stands on it; a barrier's top is none).
    pub fn floor(&self, at: Vec3, up: f32, down: f32) -> Option<f32> {
        let (asked, mut desk) = self.work();
        let (i, k) = (column_at(at.x, self.cell()), column_at(at.z, self.cell()));
        let tile = desk.land.tile(asked, self.mesh.config.tile_of(i, k));
        let floors = &tile.floors[tile.column(tile.column_of(i - tile.origin.0, k - tile.origin.1))];
        floors.iter().rfind(|f| !barrier(f) && f.y <= at.y + up && f.y >= at.y - down).map(|f| f.y)
    }

    /// A path from `from` to `to` (both an agent's feet), searched as far as `limits` say.
    pub fn path(&self, from: Vec3, to: Vec3, limits: Limits) -> Path {
        let (asked, mut desk) = self.work();
        let Desk { land, walk, search, cells } = &mut *desk;
        let mut way = Search::set_off(asked, land, walk, cells, std::mem::take(search), from, to, limits);
        way.go_on(asked, land, walk, limits.nodes);
        let path = way.wrap_up(asked, land, walk, cells);
        *search = way.work;
        path
    }
}
