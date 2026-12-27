//! Streaming cells round a focus: what a scene builds as the camera moves (squares of the ground's
//! cover and details, a town's chunks), asked of the builds ([`Builder`]: a `cache::Builds`) the
//! nearest first, taken as they come, and let go once left behind.
//!
//! - **Where the cells are** is a [`Layout`]: a [`Grid`] of squares from the origin, or [`Points`]
//!   (a town's chunks, each by its centre).
//! - **Reach with hysteresis** ([`Reach`]): cells are asked within `load` of the focus and let go
//!   only past `drop`, further, so a camera walking to and fro along an edge does not ask and drop
//!   the same cells again and again.
//! - **The nearest first, and kept so**: each cell is asked at its distance as its priority, and
//!   what is asked and not had yet is moved as the focus moves ([`Builder::prioritise`]), so the
//!   workers always take what is now nearest; what falls past `drop` before it is had is forgotten
//!   (its build called off if nobody else waits).
//! - **Budgets** ([`Budget`]): at most `out` cells asked and not had at once (a couple per worker:
//!   `Builds::in_flight`), so what is asked next still follows the camera, and at most
//!   `installs` taken a frame, so what comes at once is installed over frames rather than in one
//!   long frame.
//!
//! What a cell holds once taken is the caller's ([`Step`]: what to free, what to install); the
//! streamer keeps only which cells are asked and which held. It reads no clock: the same focus and
//! the same answers taken (the journal's taps, replaying) make the same steps.

use std::collections::{BTreeMap, BTreeSet};

use crate::cache::Recipe;

/// What a streamer asks its builds of (a `cache::Builds`; anything alike in a test).
pub trait Builder {
    fn ask<R: Recipe>(&self, key: &str, recipe: &R, priority: f64);
    fn prioritise(&self, key: &str, priority: f64);
    fn take(&self, key: &str) -> Option<Result<Vec<u8>, String>>;
    fn asked(&self, key: &str) -> bool;
    fn forget(&self, prefix: &str);
}

impl Builder for crate::cache::Builds {
    fn ask<R: Recipe>(&self, key: &str, recipe: &R, priority: f64) {
        crate::cache::Builds::ask(self, key, recipe, priority);
    }
    fn prioritise(&self, key: &str, priority: f64) {
        crate::cache::Builds::prioritise(self, key, priority);
    }
    fn take(&self, key: &str) -> Option<Result<Vec<u8>, String>> {
        crate::cache::Builds::take(self, key)
    }
    fn asked(&self, key: &str) -> bool {
        crate::cache::Builds::asked(self, key)
    }
    fn forget(&self, prefix: &str) {
        crate::cache::Builds::forget(self, prefix);
    }
}

/// Where a streamer's cells are.
pub trait Layout {
    type Cell: Ord + Copy;
    /// The cells within `radius` of `focus` on the ground, each with its distance, the nearest
    /// first.
    fn cells(&self, focus: [f32; 3], radius: f32) -> Vec<(Self::Cell, f32)>;
    /// The distance on the ground from `focus` to `cell`.
    fn distance(&self, cell: Self::Cell, focus: [f32; 3]) -> f32;
    /// How `cell` is named in its key.
    fn name(&self, cell: Self::Cell) -> String;
}

/// Squares `size` metres a side, on a grid from the origin, each by its corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub size: u32,
}

impl Grid {
    /// The distance on the ground from `eye` to the nearest point of the square at `corner`.
    pub fn distance_to(&self, corner: [i32; 2], eye: [f32; 3]) -> f32 {
        let size = self.size as f32;
        let (x0, z0) = (corner[0] as f32, corner[1] as f32);
        let dx = (x0 - eye[0]).max(0.0).max(eye[0] - x0 - size);
        let dz = (z0 - eye[2]).max(0.0).max(eye[2] - z0 - size);
        (dx * dx + dz * dz).sqrt()
    }

    /// The corners of the squares coming within `reach` of `eye`, the nearest first.
    pub fn corners(&self, eye: [f32; 3], reach: f32) -> Vec<[i32; 2]> {
        self.cells(eye, reach).into_iter().map(|(c, _)| c).collect()
    }
}

impl Layout for Grid {
    type Cell = [i32; 2];

    fn cells(&self, eye: [f32; 3], reach: f32) -> Vec<([i32; 2], f32)> {
        let side = self.size as i32;
        let (cx, cz) = ((eye[0] / side as f32).floor() as i32, (eye[2] / side as f32).floor() as i32);
        let span = (reach / side as f32).ceil() as i32 + 1;
        let mut out = Vec::new();
        for j in cz - span..=cz + span {
            for i in cx - span..=cx + span {
                let corner = [i * side, j * side];
                let d = self.distance_to(corner, eye);
                if d < reach {
                    out.push((corner, d));
                }
            }
        }
        out.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        out
    }

    fn distance(&self, corner: [i32; 2], eye: [f32; 3]) -> f32 {
        self.distance_to(corner, eye)
    }

    fn name(&self, corner: [i32; 2]) -> String {
        format!("{}:{}", corner[0], corner[1])
    }
}

/// Cells at points on the ground (`[x, z]`), each by its index, counted as reaching `margin`
/// metres round its point (a chunk's half side, say).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Points {
    pub points: Vec<[f32; 2]>,
    pub margin: f32,
}

impl Layout for Points {
    type Cell = usize;

    fn cells(&self, focus: [f32; 3], radius: f32) -> Vec<(usize, f32)> {
        nearest(self.points.iter().enumerate().map(|(i, p)| (i, *p)), focus)
            .into_iter()
            .map(|(i, d)| (i, (d - self.margin).max(0.0)))
            .filter(|(_, d)| *d < radius)
            .collect()
    }

    fn distance(&self, i: usize, focus: [f32; 3]) -> f32 {
        let p = self.points[i];
        ((p[0] - focus[0]).hypot(p[1] - focus[2]) - self.margin).max(0.0)
    }

    fn name(&self, i: usize) -> String {
        i.to_string()
    }
}

/// `items` (each with its point on the ground, `[x, z]`) with their distance from `focus`, the
/// nearest first (ties in the order given).
pub fn nearest<T>(items: impl IntoIterator<Item = (T, [f32; 2])>, focus: [f32; 3]) -> Vec<(T, f32)> {
    let mut out: Vec<(T, f32)> = items.into_iter().map(|(t, p)| (t, (p[0] - focus[0]).hypot(p[1] - focus[2]))).collect();
    out.sort_by(|a, b| a.1.total_cmp(&b.1));
    out
}

/// How far round the focus cells are asked (`load`) and kept (`drop`, at least `load`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reach {
    pub load: f32,
    pub drop: f32,
}

impl Reach {
    /// Asked within `load`, kept `keep` metres further.
    pub fn new(load: f32, keep: f32) -> Reach {
        Reach { load, drop: load + keep.max(0.0) }
    }
}

/// What a streamer may do a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Budget {
    /// Cells asked and not had at most.
    pub out: usize,
    /// Cells taken (installed) at most.
    pub installs: usize,
}

/// What a step of streaming did: the cells let go (to free), and those that came, each with its
/// answer (to install; one that could not be built is the caller's to draw bare or not).
#[derive(Debug, PartialEq)]
pub struct Step<C> {
    pub dropped: Vec<C>,
    pub arrived: Vec<(C, Result<Vec<u8>, String>)>,
}

/// A priority moved only when the distance changed by more than this, metres: what a camera
/// standing still does not keep sending.
const MOVED: f32 = 0.5;

/// Cells streamed round a focus (see the module's docs).
#[derive(Debug)]
pub struct Streamer<L: Layout> {
    layout: L,
    /// What its keys start with: its own, then the round (a round ends when what a cell is asked
    /// with changes: what was asked before is forgotten).
    prefix: String,
    round: u32,
    /// Asked and not had: each's key and the priority it was last given.
    asked: BTreeMap<L::Cell, (String, f32)>,
    held: BTreeSet<L::Cell>,
    /// Those of them to be had again ([`Streamer::renew_where`]), held as they were until they are.
    renew: BTreeSet<L::Cell>,
}

impl<L: Layout> Streamer<L> {
    /// A streamer over `layout`, its keys starting with `prefix` (its own: no other's may start
    /// with it).
    pub fn new(prefix: impl Into<String>, layout: L) -> Streamer<L> {
        Streamer { layout, prefix: prefix.into(), round: 0, asked: BTreeMap::new(), held: BTreeSet::new(), renew: BTreeSet::new() }
    }

    pub fn layout(&self) -> &L {
        &self.layout
    }

    pub fn layout_mut(&mut self) -> &mut L {
        &mut self.layout
    }

    /// What its keys start with: what else is asked under it is forgotten with them
    /// ([`Streamer::release`]).
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    fn key(&self, cell: L::Cell) -> String {
        format!("{}{}:{};", self.prefix, self.round, self.layout.name(cell))
    }

    /// A frame's streaming round `focus`: let go what is past `reach.drop` (held: [`Step::dropped`];
    /// asked: forgotten), take what came (the nearest first, at most `budget.installs`), move
    /// what is asked to its distance now, and ask the nearest missing within `reach.load` (at
    /// most `budget.out` out), each as `job` builds it (none: not now).
    pub fn update<B: Builder, R: Recipe>(
        &mut self,
        builds: &B,
        focus: [f32; 3],
        reach: Reach,
        budget: Budget,
        mut job: impl FnMut(L::Cell) -> Option<R>,
    ) -> Step<L::Cell> {
        let layout = &self.layout;
        let far = |cell: L::Cell| layout.distance(cell, focus) > reach.drop;
        let dropped: Vec<L::Cell> = self.held.iter().copied().filter(|&c| far(c)).collect();
        for cell in &dropped {
            self.held.remove(cell);
            self.renew.remove(cell);
        }
        self.asked.retain(|&cell, (key, _)| {
            let kept = !far(cell);
            if !kept {
                builds.forget(key);
            }
            kept
        });
        let mut by_distance: Vec<(L::Cell, f32)> =
            self.asked.keys().map(|&c| (c, self.layout.distance(c, focus))).collect();
        by_distance.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        let mut arrived = Vec::new();
        for (cell, distance) in by_distance {
            let (key, given) = self.asked.get_mut(&cell).expect("asked");
            if arrived.len() < budget.installs
                && let Some(built) = builds.take(key)
            {
                arrived.push((cell, built));
                self.asked.remove(&cell);
                self.renew.remove(&cell);
                self.held.insert(cell);
            } else if !builds.asked(key) {
                // Lost on the way (a worker that could not be kept): asked again below.
                self.asked.remove(&cell);
            } else if (distance - *given).abs() > MOVED {
                *given = distance;
                builds.prioritise(key, f64::from(distance));
            }
        }
        // Enumerating and sorting the neighbourhood is only useful if we can ask for a cell.
        // Take arrivals and reprioritise existing requests first, even when the queue was full.
        if self.asked.len() >= budget.out {
            return Step { dropped, arrived };
        }
        for (cell, distance) in self.layout.cells(focus, reach.load) {
            if self.asked.len() >= budget.out {
                break;
            }
            if self.held.contains(&cell) && !self.renew.contains(&cell) || self.asked.contains_key(&cell) {
                continue;
            }
            let Some(recipe) = job(cell) else { continue };
            let key = self.key(cell);
            builds.ask(&key, &recipe, f64::from(distance));
            self.asked.insert(cell, (key, distance));
        }
        Step { dropped, arrived }
    }

    /// Whether `cell` is held.
    pub fn held(&self, cell: L::Cell) -> bool {
        self.held.contains(&cell)
    }

    /// The cells held.
    pub fn holding(&self) -> impl Iterator<Item = L::Cell> + '_ {
        self.held.iter().copied()
    }

    /// Whether `cell` is asked and not had.
    pub fn asked(&self, cell: L::Cell) -> bool {
        self.asked.contains_key(&cell)
    }

    /// How many cells are asked and not had.
    pub fn out(&self) -> usize {
        self.asked.len()
    }

    /// Whether every cell within `radius` of `focus` is held.
    pub fn ready(&self, focus: [f32; 3], radius: f32) -> bool {
        self.layout.cells(focus, radius).iter().all(|(c, _)| self.held.contains(c))
    }

    /// Let `cell` go (held or asked), to be asked again as it then is.
    pub fn forget<B: Builder>(&mut self, builds: &B, cell: L::Cell) {
        self.held.remove(&cell);
        self.renew.remove(&cell);
        if let Some((key, _)) = self.asked.remove(&cell) {
            builds.forget(&key);
        }
    }

    /// Ask the held cells `which` says again as they then are, each held as it was (and counted so)
    /// until it comes: it arrives once more, in its place.
    pub fn renew_where(&mut self, which: impl Fn(L::Cell) -> bool) {
        self.renew.extend(self.held.iter().copied().filter(|&c| which(c)));
    }

    /// Let every cell go, for a new round (what they are asked with changed): those held.
    pub fn clear<B: Builder>(&mut self, builds: &B) -> Vec<L::Cell> {
        builds.forget(&format!("{}{}:", self.prefix, self.round));
        self.asked.clear();
        self.renew.clear();
        self.round += 1;
        std::mem::take(&mut self.held).into_iter().collect()
    }

    /// Forget everything asked under its prefix, for good (its scene is let go).
    pub fn release<B: Builder>(&self, builds: &B) {
        builds.forget(&self.prefix);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use super::*;

    /// Builds that answer what `ready` says, and remember priorities.
    #[derive(Default)]
    struct Fake {
        asked: RefCell<BTreeMap<String, f64>>,
        ready: RefCell<BTreeSet<String>>,
        lost: RefCell<BTreeSet<String>>,
    }

    impl Fake {
        fn finish_all(&self) {
            let keys: Vec<String> = self.asked.borrow().keys().cloned().collect();
            self.ready.borrow_mut().extend(keys);
        }
    }

    struct Square;
    impl Recipe for Square {
        fn kind(&self) -> &'static str {
            "square"
        }
        fn order(&self) -> Vec<u8> {
            Vec::new()
        }
    }

    impl Builder for Fake {
        fn ask<R: Recipe>(&self, key: &str, _recipe: &R, priority: f64) {
            self.asked.borrow_mut().insert(key.to_owned(), priority);
        }
        fn prioritise(&self, key: &str, priority: f64) {
            if let Some(p) = self.asked.borrow_mut().get_mut(key) {
                *p = priority;
            }
        }
        fn take(&self, key: &str) -> Option<Result<Vec<u8>, String>> {
            if !self.ready.borrow_mut().remove(key) {
                return None;
            }
            self.asked.borrow_mut().remove(key);
            Some(Ok(key.as_bytes().to_vec()))
        }
        fn asked(&self, key: &str) -> bool {
            self.asked.borrow().contains_key(key) && !self.lost.borrow().contains(key)
        }
        fn forget(&self, prefix: &str) {
            self.asked.borrow_mut().retain(|k, _| !k.starts_with(prefix));
            self.ready.borrow_mut().retain(|k| !k.starts_with(prefix));
        }
    }

    const BIG: Budget = Budget { out: usize::MAX, installs: usize::MAX };

    fn step(s: &mut Streamer<Grid>, b: &Fake, at: f32, reach: Reach, budget: Budget) -> Step<[i32; 2]> {
        s.update(b, [at, 0.0, 0.5], reach, budget, |_| Some(Square))
    }

    #[test]
    fn a_full_queue_skips_the_search_until_an_install_frees_a_slot() {
        struct Counted(Grid, std::cell::Cell<usize>);
        impl Layout for Counted {
            type Cell = [i32; 2];
            fn cells(&self, focus: [f32; 3], radius: f32) -> Vec<(Self::Cell, f32)> {
                self.1.set(self.1.get() + 1);
                self.0.cells(focus, radius)
            }
            fn distance(&self, cell: Self::Cell, focus: [f32; 3]) -> f32 {
                self.0.distance(cell, focus)
            }
            fn name(&self, cell: Self::Cell) -> String {
                self.0.name(cell)
            }
        }
        let b = Fake::default();
        let mut s = Streamer::new("test", Counted(Grid { size: 10 }, Default::default()));
        let budget = Budget { out: 1, installs: 1 };
        let reach = Reach::new(25.0, 10.0);
        let update = |s: &mut Streamer<Counted>, x| s.update(&b, [x, 0.0, 0.5], reach, budget, |_| Some(Square));
        update(&mut s, 5.0);
        assert_eq!(s.out(), 1);
        let before = b.asked.borrow().clone();
        let waiting = update(&mut s, 15.0);
        assert_eq!(s.layout().1.get(), 1);
        assert!(waiting.arrived.is_empty());
        assert_ne!(*b.asked.borrow(), before);
        b.finish_all();
        let next = update(&mut s, 15.0);
        assert_eq!(s.layout().1.get(), 2);
        assert_eq!(next.arrived.len(), 1);
        assert_eq!(s.out(), 1);
        assert!(s.asked([10, 0]));
    }

    #[test]
    fn a_grid_lists_its_squares_nearest_first() {
        let grid = Grid { size: 16 };
        let cells = grid.cells([8.0, 0.0, 8.0], 20.0);
        assert_eq!(cells[0], ([0, 0], 0.0), "the square under the eye");
        assert!(cells.windows(2).all(|w| w[0].1 <= w[1].1));
        assert!(cells.iter().all(|(c, d)| *d < 20.0 && grid.distance(*c, [8.0, 0.0, 8.0]) == *d));
        assert_eq!(cells.len(), 9, "the eight round it come within 20 m; the next ring does not");
    }

    #[test]
    fn the_nearest_are_asked_first_up_to_the_budget() {
        let (b, mut s) = (Fake::default(), Streamer::new("t:", Grid { size: 10 }));
        let step = step(&mut s, &b, 5.0, Reach::new(25.0, 10.0), Budget { out: 3, installs: 8 });
        assert!(step.arrived.is_empty() && step.dropped.is_empty());
        assert_eq!(s.out(), 3);
        let asked = b.asked.borrow();
        assert_eq!(asked.get("t:0:0:0;"), Some(&0.0), "the square under the focus, at its distance");
        assert!(asked.values().all(|&p| p <= 5.0), "only the nearest: {asked:?}");
    }

    /// Cells are asked within the load radius and let go only past the drop radius: walking to
    /// and fro across the edge neither drops nor asks again.
    #[test]
    fn hysteresis_keeps_cells_at_the_edge() {
        let (b, mut s) = (Fake::default(), Streamer::new("t:", Grid { size: 10 }));
        let reach = Reach::new(15.0, 10.0);
        step(&mut s, &b, 5.0, reach, BIG);
        b.finish_all();
        step(&mut s, &b, 5.0, reach, BIG);
        let held: BTreeSet<[i32; 2]> = s.holding().collect();
        assert!(held.contains(&[-10, 0]) && held.contains(&[10, 0]) && !held.contains(&[20, 0]));
        for at in [8.0, 2.0, 9.0, 1.0] {
            let step = step(&mut s, &b, at, reach, BIG);
            assert!(step.dropped.is_empty(), "within the drop radius at {at}");
            b.finish_all();
        }
        let step = step(&mut s, &b, 30.0, reach, BIG);
        assert!(step.dropped.contains(&[-10, 0]), "past the drop radius it goes");
        assert!(!step.dropped.contains(&[0, 0]), "[0,0] is 20 m off: kept");
        assert!(s.ready([30.0, 0.0, 0.5], 0.0));
    }

    /// As the focus moves, what is asked and not had is moved to its distance now; what falls
    /// past the drop radius is forgotten.
    #[test]
    fn what_is_asked_is_reprioritised_and_forgotten_as_the_focus_moves() {
        let (b, mut s) = (Fake::default(), Streamer::new("t:", Grid { size: 10 }));
        let reach = Reach::new(25.0, 5.0);
        step(&mut s, &b, 5.0, reach, BIG);
        assert_eq!(b.asked.borrow().get("t:0:20:0;"), Some(&15.0));
        step(&mut s, &b, 25.0, reach, Budget { out: 0, installs: 0 });
        assert_eq!(b.asked.borrow().get("t:0:20:0;"), Some(&0.0), "now under the focus");
        assert!(!b.asked.borrow().contains_key("t:0:-20:0;"), "35 m off, past the drop: forgotten");
        assert!(!s.asked([-20, 0]));
    }

    /// What comes is taken a few a frame, the nearest first, the rest the frames after.
    #[test]
    fn installs_are_spread_over_frames() {
        let (b, mut s) = (Fake::default(), Streamer::new("t:", Grid { size: 10 }));
        let reach = Reach::new(25.0, 5.0);
        step(&mut s, &b, 5.0, reach, BIG);
        let asked = b.asked.borrow().len();
        b.finish_all();
        let first = step(&mut s, &b, 5.0, reach, Budget { out: usize::MAX, installs: 2 });
        assert_eq!(first.arrived.len(), 2);
        assert_eq!(first.arrived[0].0, [0, 0], "the nearest first");
        let mut taken = 2;
        while taken < asked {
            let next = step(&mut s, &b, 5.0, reach, Budget { out: usize::MAX, installs: 2 });
            assert!(next.arrived.len() <= 2);
            taken += next.arrived.len();
        }
        assert!(s.ready([5.0, 0.0, 0.5], 25.0));
    }

    #[test]
    fn a_cell_renewed_is_held_until_it_comes_again() {
        let (mut s, b) = (Streamer::new("s", Grid { size: 1 }), Fake::default());
        let reach = Reach::new(0.4, 1.0);
        step(&mut s, &b, 0.5, reach, BIG);
        b.finish_all();
        assert_eq!(step(&mut s, &b, 0.5, reach, BIG).arrived.len(), 1);
        s.renew_where(|c| c == [0, 0]);
        s.renew_where(|c| c == [9, 9]);
        let asked = step(&mut s, &b, 0.5, reach, BIG);
        assert!(asked.dropped.is_empty() && asked.arrived.is_empty());
        assert!(s.held([0, 0]) && s.asked([0, 0]) && s.ready([0.5, 0.0, 0.5], 0.4), "asked, and there meanwhile");
        b.finish_all();
        assert_eq!(step(&mut s, &b, 0.5, reach, BIG).arrived.len(), 1, "it comes once more");
        assert_eq!((step(&mut s, &b, 0.5, reach, BIG).arrived.len(), s.out()), (0, 0), "and only once");
        // Left behind while it is asked again, it is let go like any other.
        s.renew_where(|_| true);
        step(&mut s, &b, 0.5, reach, BIG);
        assert_eq!(step(&mut s, &b, 50.5, reach, BIG).dropped, [[0, 0]]);
        assert!(!s.asked([0, 0]));
    }

    #[test]
    fn a_cell_lost_on_the_way_is_asked_again() {
        let (b, mut s) = (Fake::default(), Streamer::new("t:", Grid { size: 10 }));
        let reach = Reach::new(5.0, 5.0);
        step(&mut s, &b, 5.0, reach, BIG);
        b.lost.borrow_mut().insert("t:0:0:0;".into());
        step(&mut s, &b, 5.0, reach, Budget { out: 0, installs: 1 });
        assert!(!s.asked([0, 0]));
        b.lost.borrow_mut().clear();
        step(&mut s, &b, 5.0, reach, BIG);
        assert!(s.asked([0, 0]), "asked again");
    }

    #[test]
    fn a_gate_holds_a_cell_back_and_a_new_round_asks_everything_again() {
        let (b, mut s) = (Fake::default(), Streamer::new("t:", Grid { size: 10 }));
        let reach = Reach::new(5.0, 5.0);
        s.update(&b, [5.0, 0.0, 5.0], reach, BIG, |_| None::<Square>);
        assert_eq!(s.out(), 0, "the gate said not now");
        step(&mut s, &b, 5.0, reach, BIG);
        b.finish_all();
        step(&mut s, &b, 5.0, reach, BIG);
        assert!(s.held([0, 0]));
        assert!(s.clear(&b).contains(&[0, 0]));
        step(&mut s, &b, 5.0, reach, BIG);
        assert!(b.asked.borrow().contains_key("t:1:0:0;"), "asked again in the new round");
    }

    #[test]
    fn points_are_streamed_by_their_distance_less_their_margin() {
        let points = Points { points: vec![[100.0, 0.0], [0.0, 0.0], [30.0, 0.0]], margin: 8.0 };
        let cells = points.cells([0.0, 0.0, 0.0], 25.0);
        assert_eq!(cells, [(1, 0.0), (2, 22.0)]);
        assert_eq!(points.distance(0, [0.0, 0.0, 0.0]), 92.0);
        assert_eq!(nearest([("a", [3.0, 4.0]), ("b", [1.0, 0.0])], [0.0, 0.0, 0.0]), [("b", 1.0), ("a", 5.0)]);
    }
}
