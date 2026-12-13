//! Deterministic navigation over plain geometry: where an agent can go, and how it gets there.
//! No game components: a game hands it its solids and ground through a [`Source`] and its
//! walkers as [`Profile`]s, and keeps what an agent is doing in a [`Route`] of its own state.
//!
//! ```text
//! Source (hulls · ground runs · inputs of an area)
//!   └► Tile (a square of columns, each column's floors: the tops of its runs, with the room over them)
//!        └► Layer (per Profile: clearance · steps, drops, climbs, jumps · entrances · costs between them)
//!             └► Query: path (HPA* over entrances, refined in tiles, string-pulled) · raycast · nearest · floor · flow
//!                  └► Route (Pod: the next corners, the goal, when it was planned) · Budget (expansions a tick) · steer
//! ```
//!
//! **A layered grid, not a polygon mesh.** The world is cut into upright columns [`Config::cell`]
//! across (a quarter metre: the size of a matter voxel, so a wall as thin as a town's, 0.3 m, always
//! stands on a column's middle and a doorway is found to within an eighth of a metre). Every
//! column's floors are the tops of the runs of solid on its middle line, with the room over each
//! (Recast's spans, used directly as the graph's nodes instead of being traced into polygons): a
//! house's storeys, a bridge over a road, a dug pit's floor and the ground round it are floors of
//! the same columns. Solids that are boxes and quarter turns, ground that is a heightfield and
//! matter that is voxels lose nothing to a grid that matches them, and a grid rebuilds a tile in a
//! fixed number of steps of integer and basic float arithmetic, the same on every target: what a
//! polygon mesh would save in nodes it would spend in contour tracing and triangulation, on every
//! change to the ground.
//!
//! **Tiles, rebuilt only where the world changed.** Columns come in square tiles
//! ([`Config::tile`] across, 8 m), each built with a margin round it ([`Config::margin`]). A tile
//! is kept with the words its window was built from ([`Source::inputs`]: the solids' planes, the
//! ground's key there); a world whose epoch ([`Source::epoch`]) is new has each tile it asks for
//! checked against those words once, and only a tile whose words changed (a wall wrecked, a pit
//! dug, a house rebuilt within it) is built again. What is kept is a memo of pure functions in
//! the process ([`Mesh`]), never state: a world stepped with it warm, cold or half warm walks the
//! same paths to the bit, and nothing of it is snapshotted.
//!
//! **Profiles and links.** A [`Profile`] says how wide and tall an agent is and what it steps up,
//! walks up, drops, climbs and jumps. Each is walked over its own [`layer`] of a tile: the floors
//! it stands on with room round it (clearance, counted in rings of columns), and between
//! neighbouring columns a walk, a drop, or a climb (a wall from its feet up, or down); across gaps
//! jumps, found when the tile is built. A path says how each corner is reached ([`Link`]).
//!
//! **Hierarchical search.** Each layer finds the entrances along the sides of its tile (HPA*), and
//! the cost between two of them inside it the first time a search reaches one; every move from
//! every floor of its core is found once, as the layer is made, and packed in a word. A path is searched over the entrances (A*, octile
//! distance, ties by node), from the start's tile to the goal's, then refined tile by tile into
//! columns (only as far ahead as asked: [`Limits::refine`]) and pulled straight wherever a line
//! between two of its columns is walked straight ([`Query::raycast`]'s test), its corners kept
//! where it bends or where a link begins or ends. With no way to the goal it leads as near as the
//! search got ([`Path::whole`] false).
//!
//! **Time-sliced.** A search counts the entrances it expands; a [`Budget`] says how many a tick
//! may expand (every search counting [`Budget::SEARCH`] more), handed out in the order the game asks (its agents in entity order), so a crowd
//! asking at once spreads its searches over ticks rather than spiking one. A [`Search`] can also
//! be advanced a slice at a time and picked up again (a client drawing a long route over frames).
//!
//! **Flow fields and steering.** Many agents bound for one place (a crowd making for a gate) can ask
//! one [`flow::Flow`] instead of a path each; for a place a whole map away, a [`flow::Beacon`] is
//! the same over the entrances only, its tiles' floors worked out where an agent asks. Agents keep out of each other with
//! [`steer::avoid`]: velocities sampled round the one wanted and scored by how soon they would
//! meet each neighbour, reciprocally (RVO), ties to the first sample. ORCA's linear programs
//! would answer as well for a few agents and less predictably at the edges of their feasible
//! regions; sampling costs a fixed number of tests and needs nothing but basic arithmetic.
//!
//! **Deterministic like the rules.** Integer costs, integer line walks, `BinaryHeap`s ordered by
//! cost then node, maps used only for lookups, basic float operations and `sqrt`: a server and
//! every client walk the same paths.

use integra_kernel::math::Vec3;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Arc, Mutex};

pub mod flow;
mod layer;
mod profile;
mod query;
mod route;
pub mod source;
pub mod steer;
mod tile;

pub use profile::{Link, Profile};
pub use query::{Corner, Limits, Path, Query, Ray, Search};
pub use route::{Budget, Replan, Route};
pub use source::{Area, Columns, Run, Source};

use layer::Layer;
use tile::Tile;

/// How the world is cut into columns and tiles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    /// A column's width, metres.
    pub cell: f32,
    /// A tile's width, in columns.
    pub tile: u32,
    /// How many rings of columns clearance is counted out to: the widest profile it serves is
    /// `reach * cell` either way.
    pub reach: u32,
}

impl Config {
    /// How many columns past a tile's core its window reaches: clearance's reach and two more,
    /// so the clearance of the columns on either side of a tile's edge is the same counted from
    /// either tile.
    pub const fn margin(&self) -> u32 {
        self.reach + 2
    }
}

/// Quarter-metre columns, 8 m tiles, profiles up to 1.25 m either way.
pub const DEFAULT: Config = Config { cell: 0.25, tile: 32, reach: 5 };

/// A floor anywhere: its column and which of the column's floors, bottom up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Spot {
    pub i: i32,
    pub k: i32,
    pub n: u8,
}

impl Spot {
    /// One number for it, ordered as nothing in particular but the same everywhere.
    pub fn key(self) -> u64 {
        (u64::from(self.i as u32) & 0xFF_FFFF) << 40 | (u64::from(self.k as u32) & 0xFF_FFFF) << 16 | u64::from(self.n)
    }

    pub fn of_key(key: u64) -> Spot {
        let wide = |v: u64| ((v as u32) << 8) as i32 >> 8;
        Spot { i: wide(key >> 40 & 0xFF_FFFF), k: wide(key >> 16 & 0xFF_FFFF), n: (key & 0xFF) as u8 }
    }
}

/// A hasher for keys that are already well mixed integers (lookups only: nothing iterates a map).
#[derive(Default)]
pub(crate) struct Mix(u64);

impl Hasher for Mix {
    fn finish(&self) -> u64 {
        let mut h = self.0;
        h ^= h >> 33;
        h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
        h ^ (h >> 33)
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0 ^ v).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29);
    }
    fn write_u32(&mut self, v: u32) {
        self.write_u64(u64::from(v));
    }
    fn write_i32(&mut self, v: i32) {
        self.write_u64(u64::from(v as u32));
    }
}

pub(crate) type Map<K, V> = HashMap<K, V, BuildHasherDefault<Mix>>;

/// The most tiles and layers a [`Mesh`] keeps: past these the least lately used go (only time
/// depends on what is kept). Enough for a whole battlefield's (some 900 tiles: its beacons read
/// every one, [`flow::Beacon`]) with room for the other partitions' walkers.
const MOST_TILES: usize = 1536;
const MOST_LAYERS: usize = 2048;
/// The numbers tiles are given as they are built.
static TILE_IDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// How many epochs' tiles are kept found (a server's partitions, a client's predictions).
const EPOCHS: usize = 16;

/// Navigation's memo for one [`Config`]: the tiles built and the layers found, kept by what they
/// were made from, shared by every world asked of it (whichever thread asks). Asking through it
/// gives the same answers as building everything anew every time; it only saves the time.
pub struct Mesh {
    config: Config,
    cache: Mutex<Cache>,
}

/// The tiles found for an epoch, by tile.
type Found = Map<[i32; 2], Arc<Tile>>;

/// Something kept, and when it was last used (the memo's clock).
type Used<T> = (Arc<T>, u64);

#[derive(Default)]
struct Cache {
    /// Tiles built, by tile, each with when it was last used.
    tiles: Map<[i32; 2], Vec<Used<Tile>>>,
    count: usize,
    /// The tiles found for recent epochs.
    epochs: Vec<(u64, Found)>,
    layers: Map<(u64, [u32; 8]), Used<Layer>>,
    clock: u64,
    /// How many tiles and layers were built.
    built: (u64, u64),
}

/// What a [`Mesh`] has done, for benches and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Tiles and layers built so far.
    pub tiles_built: u64,
    pub layers_built: u64,
    /// Tiles and layers kept now.
    pub tiles: usize,
    pub layers: usize,
}

impl Mesh {
    pub fn new(config: Config) -> Mesh {
        Mesh { config, cache: Mutex::new(Cache::default()) }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Ask about `source` as `profile` walks it.
    pub fn query<'a>(&'a self, source: &'a dyn Source, profile: Profile) -> Query<'a> {
        Query::new(self, source, profile)
    }

    /// What it has built and keeps.
    pub fn stats(&self) -> Stats {
        let c = self.cache.lock().expect("no panic holds it");
        Stats { tiles_built: c.built.0, layers_built: c.built.1, tiles: c.count, layers: c.layers.len() }
    }

    /// Forget everything (a test's cold start).
    pub fn clear(&self) {
        *self.cache.lock().expect("no panic holds it") = Cache::default();
    }

    /// Tile `coord` of `source` as it is now: found for its epoch, else kept with the same words,
    /// else built.
    fn tile(&self, source: &dyn Source, coord: [i32; 2]) -> Arc<Tile> {
        let epoch = source.epoch();
        {
            let mut c = self.cache.lock().expect("no panic holds it");
            if let Some(t) = c.epochs.iter().find(|(e, _)| *e == epoch).and_then(|(_, m)| m.get(&coord)).cloned() {
                return t;
            }
            let _ = &mut c;
        }
        let mut inputs = Vec::new();
        source.inputs(tile::window(&self.config, coord), &mut inputs);
        let kept = {
            let mut c = self.cache.lock().expect("no panic holds it");
            c.clock += 1;
            let clock = c.clock;
            c.tiles.get_mut(&coord).and_then(|list| {
                list.iter_mut().find(|(t, _)| t.inputs == inputs).map(|(t, used)| {
                    *used = clock;
                    t.clone()
                })
            })
        };
        let tile = match kept {
            Some(t) => t,
            None => {
                // Never the same number twice in the process, even past a clear: a tile kept by
                // number elsewhere (`flow::Beacon`) is never taken for another.
                let id = TILE_IDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let built = Arc::new(tile::build(&self.config, coord, source, inputs, id));
                let mut c = self.cache.lock().expect("no panic holds it");
                c.built.0 += 1;
                c.clock += 1;
                let clock = c.clock;
                c.tiles.entry(coord).or_default().push((built.clone(), clock));
                c.count += 1;
                if c.count > MOST_TILES {
                    c.forget_tile();
                }
                built
            }
        };
        let mut c = self.cache.lock().expect("no panic holds it");
        let at = match c.epochs.iter().position(|(e, _)| *e == epoch) {
            Some(at) => at,
            None => {
                if c.epochs.len() >= EPOCHS {
                    c.epochs.remove(0);
                }
                c.epochs.push((epoch, Map::default()));
                c.epochs.len() - 1
            }
        };
        c.epochs[at].1.insert(coord, tile.clone());
        tile
    }

    /// Tile `coord` of `source` as `profile` walks it.
    fn layer(&self, source: &dyn Source, coord: [i32; 2], profile: &Profile) -> Arc<Layer> {
        let tile = self.tile(source, coord);
        let key = (tile.id, profile.key());
        {
            let mut c = self.cache.lock().expect("no panic holds it");
            c.clock += 1;
            let clock = c.clock;
            if let Some((l, used)) = c.layers.get_mut(&key) {
                *used = clock;
                return l.clone();
            }
        }
        let layer = Arc::new(Layer::new(&self.config, tile, *profile));
        let mut c = self.cache.lock().expect("no panic holds it");
        c.built.1 += 1;
        c.clock += 1;
        let clock = c.clock;
        c.layers.insert(key, (layer.clone(), clock));
        if c.layers.len() > MOST_LAYERS
            && let Some(oldest) = c.layers.iter().min_by_key(|(_, (_, used))| *used).map(|(k, _)| *k)
        {
            c.layers.remove(&oldest);
        }
        layer
    }
}

impl Cache {
    /// Let the least lately used tile go (and every epoch's finding of it).
    fn forget_tile(&mut self) {
        let Some((coord, at)) = self
            .tiles
            .iter()
            .flat_map(|(coord, list)| list.iter().enumerate().map(move |(i, (_, used))| (*used, *coord, i)))
            .min()
            .map(|(_, coord, i)| (coord, i))
        else {
            return;
        };
        let list = self.tiles.get_mut(&coord).expect("found");
        let (gone, _) = list.remove(at);
        if list.is_empty() {
            self.tiles.remove(&coord);
        }
        self.count -= 1;
        for (_, found) in &mut self.epochs {
            if found.get(&coord).is_some_and(|t| Arc::ptr_eq(t, &gone)) {
                found.remove(&coord);
            }
        }
    }
}

/// The point `p` with its height replaced (a corner at a floor's height).
pub(crate) fn at_height(p: Vec3, y: f32) -> Vec3 {
    Vec3::new(p.x, y, p.z)
}

#[cfg(test)]
mod tests;
