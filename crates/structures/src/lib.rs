//! Deterministic destructible structure mechanisms over plain catalogs and state.
//! The host owns content, placement permission, damage sources, ECS components and side effects.
use integra_kernel::Pattern;
use integra_kernel::math::{Aabb, Vec3};
use integra_kernel::serde::Deserialize;
pub use integra_spatial::{Hull, Plane};
use std::collections::BTreeMap;

/// What a piece is made of.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialData {
    /// What blueprints call it.
    pub id: String,
    pub name: String,
    /// What a piece of it takes before it breaks.
    pub health: f32,
    /// Linear RGB albedo and roughness: how it is drawn.
    pub color: [f32; 3],
    pub roughness: f32,
    /// What its faces are dressed as, and the dressing's module in metres (a board's width, a
    /// course of stone).
    pub pattern: Pattern,
    pub scale: f32,
    /// How fast the burning status wears it down (times the status's harm); 0: it does not burn
    /// and never catches.
    pub burn: f32,
    /// The rubble heap a broken piece leaves, metres (0: nothing).
    pub ruin_height: f32,
}

impl MaterialData {
    pub fn flammable(&self) -> bool {
        self.burn > 0.0
    }
}

#[derive(Deserialize)]
#[serde(crate = "integra_kernel::serde", deny_unknown_fields)]
struct MaterialFile {
    name: String,
    health: f32,
    color: [f32; 3],
    #[serde(default = "rough")]
    roughness: f32,
    pattern: Pattern,
    scale: f32,
    #[serde(default)]
    burn: f32,
    #[serde(default)]
    ruin_height: f32,
}

fn rough() -> f32 {
    0.8
}

/// What a broken piece leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(crate = "integra_kernel::serde", rename_all = "lowercase")]
pub enum Ruin {
    /// A low heap of rubble (its material's `ruin_height`), still in the way.
    Heap,
    /// Nothing (a roof that fell in, a lintel).
    Vanish,
}

/// One piece of a blueprint.
#[derive(Clone, Debug, PartialEq)]
pub struct PieceData {
    pub name: String,
    /// In the blueprint's frame: y up from floor level. The box of its hull ([`piece_hull`]).
    pub bounds: Aabb,
    /// The piece's solid in the blueprint's frame: `bounds` cut by the planes of what it is (a
    /// roof's slopes, a round wall's faces), cut once here so that placing it ([`piece_hull`])
    /// only moves it. `bounds` itself for a box (every file blueprint's piece is one).
    pub hull: Hull,
    /// Index into the host material catalog.
    pub material: usize,
    /// Pieces (indices, 0 the foundation) it stands on: it collapses when all are gone.
    pub rests_on: Vec<usize>,
    pub ruin: Ruin,
}

/// A blueprint as its file describes it, with the foundation added as piece 0.
#[derive(Clone, Debug, PartialEq)]
pub struct Blueprint {
    /// The file's name without `.json`: what levels and skills call it.
    pub id: String,
    /// What a stored world calls it: FNV-1a of `id`.
    pub stable: u64,
    pub name: String,
    pub description: String,
    pub pieces: Vec<PieceData>,
    /// The footprint in the blueprint's frame (x and z; y is 0).
    pub footprint: Aabb,
    /// Ticks it stands before crumbling by itself (0: until taken down).
    pub decay_ticks: u32,
    /// Its pieces already stand where they are (a generated building, not a file's): the frame
    /// does not turn them, there is no foundation, and a piece resting on nothing stands on the
    /// ground.
    pub placed: bool,
    /// Where a placed blueprint's pieces were put: a structure of it whose origin is elsewhere
    /// stands moved by the difference (a building the ground fell away under). Zero for a file's.
    pub anchor: Vec3,
}

#[derive(Deserialize)]
#[serde(crate = "integra_kernel::serde", deny_unknown_fields)]
struct BlueprintFile {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    foundation: Option<String>,
    #[serde(default)]
    decay_ticks: u32,
    pieces: Vec<PieceFile>,
}

#[derive(Deserialize)]
#[serde(crate = "integra_kernel::serde", deny_unknown_fields)]
struct PieceFile {
    name: String,
    min: [f32; 3],
    max: [f32; 3],
    material: String,
    #[serde(default)]
    rests_on: Vec<String>,
    #[serde(default = "heap")]
    ruin: Ruin,
}

fn heap() -> Ruin {
    Ruin::Heap
}

/// What a stored world calls the content named `name`: its FNV-1a ([`integra_math::hash::fnv64`]),
/// so content may change while ids do not.
pub fn stable_id(name: &str) -> u64 {
    integra_math::hash::fnv64(name.as_bytes())
}

/// Parse a material catalog, ordered by id.
pub fn load_materials(json: &str) -> Result<Vec<MaterialData>, String> {
    let mut raw: BTreeMap<String, integra_kernel::serde_json::Value> =
        integra_kernel::serde_json::from_str(json).map_err(|e| e.to_string())?;
    raw.remove("note");
    let mut materials = Vec::new();
    for (id, value) in raw {
        let file: MaterialFile = integra_kernel::serde_json::from_value(value).map_err(|e| format!("`{id}`: {e}"))?;
        if file.health <= 0.0 {
            return Err(format!("`{id}`: health must be positive"));
        }
        if file.scale <= 0.0 {
            return Err(format!("`{id}`: scale must be positive"));
        }
        materials.push(MaterialData {
            id,
            name: file.name,
            health: file.health,
            color: file.color,
            roughness: file.roughness,
            pattern: file.pattern,
            scale: file.scale,
            burn: file.burn,
            ruin_height: file.ruin_height,
        });
    }
    Ok(materials)
}

/// Parse and order blueprint files; the host supplies its default foundation material.
pub fn load_blueprints(
    files: &[(&str, &str)],
    materials: &[MaterialData],
    default_foundation: &str,
) -> Result<Vec<Blueprint>, String> {
    let mut blueprints =
        files.iter().map(|(p, j)| parse(p, j, materials, default_foundation)).collect::<Result<Vec<_>, _>>()?;
    blueprints.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(blueprints)
}

/// Parse one blueprint without imposing host input or rendering limits.
pub fn parse(
    path: &str,
    json: &str,
    materials: &[MaterialData],
    default_foundation: &str,
) -> Result<Blueprint, String> {
    let id = path.strip_suffix(".json").unwrap_or(path).to_string();
    let file: BlueprintFile = integra_kernel::serde_json::from_str(json).map_err(|e| format!("{path}: {e}"))?;
    let _ = file.note;
    let material = |name: &str| {
        materials.iter().position(|m| m.id == name).ok_or_else(|| {
            let known: Vec<&str> = materials.iter().map(|m| m.id.as_str()).collect();
            format!("{path}: no material `{name}` (one of {})", known.join(", "))
        })
    };
    let bounds = |min: [f32; 3], max: [f32; 3], what: &str| {
        if (0..3).any(|a| min[a] >= max[a]) {
            return Err(format!("{path}: {what} has min >= max"));
        }
        Ok(Aabb { min: Vec3::from_array(min), max: Vec3::from_array(max) })
    };
    if file.pieces.is_empty() {
        return Err(format!("{path}: a blueprint needs pieces"));
    }
    let mut pieces = vec![PieceData {
        name: "foundation".into(),
        bounds: Aabb::default(),
        hull: Hull::boxed(Aabb::default()),
        material: material(file.foundation.as_deref().unwrap_or(default_foundation))?,
        rests_on: Vec::new(),
        ruin: Ruin::Heap,
    }];
    for p in &file.pieces {
        let b = bounds(p.min, p.max, &format!("piece `{}`", p.name))?;
        if b.min.y < -1e-3 {
            return Err(format!("{path}: piece `{}` goes below floor level", p.name));
        }
        if pieces.iter().any(|q| q.name == p.name) {
            return Err(format!("{path}: two pieces called `{}`", p.name));
        }
        let mut rests_on = Vec::new();
        for support in &p.rests_on {
            let index = pieces.iter().position(|q| &q.name == support).ok_or_else(|| {
                format!("{path}: piece `{}` rests on `{support}`, which is not an earlier piece", p.name)
            })?;
            rests_on.push(index);
        }
        if rests_on.is_empty() {
            rests_on.push(0);
        }
        pieces.push(PieceData {
            name: p.name.clone(),
            bounds: b,
            hull: Hull::boxed(b),
            material: material(&p.material)?,
            rests_on,
            ruin: p.ruin,
        });
    }
    let mut footprint = pieces[1].bounds;
    for p in &pieces[1..] {
        footprint.min = footprint.min.min(p.bounds.min);
        footprint.max = footprint.max.max(p.bounds.max);
    }
    footprint.min.y = 0.0;
    footprint.max.y = 0.0;
    pieces[0].bounds = Aabb { min: footprint.min, max: footprint.max };
    Ok(Blueprint {
        stable: stable_id(&id),
        id,
        name: file.name,
        description: file.description,
        pieces,
        footprint,
        decay_ticks: file.decay_ticks,
        placed: false,
        anchor: Vec3::ZERO,
    })
}

/// Placement frame; independent of the host's persistent structure component.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub origin: Vec3,
    pub base: f32,
    pub facing: u32,
}
/// `v` turned `facing` quarter turns about +Y (0: as is; 1: +z goes to +x).
pub fn rotate(v: Vec3, facing: u32) -> Vec3 {
    match facing & 3 {
        0 => v,
        1 => Vec3::new(v.z, v.y, -v.x),
        2 => Vec3::new(-v.x, v.y, -v.z),
        _ => Vec3::new(-v.z, v.y, v.x),
    }
}

/// The way a structure with `facing` faces (its local +z), in the world.
pub fn forward(facing: u32) -> Vec3 {
    rotate(Vec3::new(0.0, 0.0, 1.0), facing)
}

/// A box of the blueprint's frame placed at `origin`, turned `facing`.
pub fn to_world(local: &Aabb, origin: Vec3, facing: u32) -> Aabb {
    let a = rotate(local.min, facing);
    let b = rotate(local.max, facing);
    Aabb { min: a.min(b) + origin, max: a.max(b) + origin }
}

/// Where piece `index` of a structure stands, whole.
pub fn piece_bounds(blueprint: &Blueprint, index: usize, s: &Frame) -> Aabb {
    if blueprint.placed {
        let bounds = blueprint.pieces[index].bounds;
        return if s.origin == blueprint.anchor { bounds } else { bounds.translated(s.origin - blueprint.anchor) };
    }
    to_world(&local_bounds(blueprint, index, s), s.origin, s.facing)
}

/// Piece `index` of a structure as the solid it is, where it stands: [`piece_bounds`]'s box cut
/// by the piece's cuts, turned and moved exactly as its box is (a quarter turn is swaps and signs,
/// so the hull's box is [`piece_bounds`] bit for bit). A placed blueprint's piece is its hull as
/// stored (moved with its structure). A piece without cuts is its box.
///
/// Called for every block that is a structure's piece wherever solids are gathered (several
/// times a tick, and again for every tick a client predicts), so a placed piece's hull is never
/// cut again here: only moved.
pub fn piece_hull(blueprint: &Blueprint, index: usize, s: &Frame) -> Hull {
    let piece = &blueprint.pieces[index];
    if piece.hull.is_box() {
        return Hull::boxed(piece_bounds(blueprint, index, s));
    }
    if blueprint.placed {
        return if s.origin == blueprint.anchor {
            piece.hull
        } else {
            piece.hull.translated(s.origin - blueprint.anchor)
        };
    }
    let local = local_bounds(blueprint, index, s);
    Hull::cut(local, piece.hull.cuts()).unwrap_or(Hull::boxed(local)).turned(s.facing).translated(s.origin)
}

/// Piece `index`'s box in the blueprint's frame, the foundation's filled down to the ground.
fn local_bounds(blueprint: &Blueprint, index: usize, s: &Frame) -> Aabb {
    let mut local = blueprint.pieces[index].bounds;
    if index == 0 {
        // The foundation fills from the lowest ground up to the floor: at least a thin slab.
        local.min.y = (s.base - s.origin.y).min(-0.1);
        local.max.y = 0.0;
    }
    local
}

/// What a broken piece `index` leaves, if anything: a heap of its material's `ruin_height`, a box
/// (a broken roof's heap is no roof).
pub fn ruin_bounds(blueprint: &Blueprint, index: usize, s: &Frame, materials: &[MaterialData]) -> Option<Aabb> {
    let piece = &blueprint.pieces[index];
    let height = materials[piece.material].ruin_height;
    if piece.ruin == Ruin::Vanish || height <= 0.0 {
        return None;
    }
    let mut whole = piece_bounds(blueprint, index, s);
    whole.max.y = whole.min.y + height.min(whole.max.y - whole.min.y);
    Some(whole)
}

/// The simulation state of one piece, without its host entity or status components.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PieceState {
    pub index: u32,
    pub flags: u32,
    pub health: f32,
    pub max: f32,
}
impl PieceState {
    pub const PRESENT: u32 = 1;
    pub const BROKEN: u32 = 2;
    pub fn present(&self) -> bool {
        self.flags & Self::PRESENT != 0
    }
    pub fn broken(&self) -> bool {
        self.flags & Self::BROKEN != 0
    }
    /// Not whole: worn, or broken.
    pub fn damaged(&self) -> bool {
        self.health < self.max
    }
    fn break_piece(&mut self) {
        self.flags = Self::BROKEN;
        self.health = 0.0;
    }
}
/// Piece `index` of `blueprint` standing whole: present, with its material's health.
pub fn whole(blueprint: &Blueprint, index: usize, materials: &[MaterialData]) -> PieceState {
    let max = materials[blueprint.pieces[index].material].health;
    PieceState { index: index as u32, flags: PieceState::PRESENT, health: max, max }
}

/// Every piece of `blueprint` as its state, in index order, given the pieces that have states
/// of their own (`own`: each with what holds it, a host's entity), copy on write: a piece with
/// none stands [`whole`]. Each with what holds it, if anything does. What needs every piece's
/// state of a structure whose host keeps only those that changed reads them so ([`collapse`]).
pub fn states<T: Copy>(
    blueprint: &Blueprint,
    materials: &[MaterialData],
    own: impl IntoIterator<Item = (T, PieceState)>,
) -> Vec<(Option<T>, PieceState)> {
    let mut states: Vec<(Option<T>, PieceState)> =
        (0..blueprint.pieces.len()).map(|index| (None, whole(blueprint, index, materials))).collect();
    for (holder, state) in own {
        if let Some(slot) = states.get_mut(state.index as usize) {
            *slot = (Some(holder), state);
        }
    }
    states
}

/// Apply damage, returning true when this hit broke the piece.
pub fn damage(piece: &mut PieceState, amount: f32) -> bool {
    if !piece.present() || amount <= 0.0 {
        return false;
    }
    piece.health -= amount;
    if piece.health > 0.0 || (integra_kernel::fault!("structures.zero_health_survives") && piece.health == 0.0) {
        return false;
    }
    piece.break_piece();
    true
}
/// Break every piece whose supports are all gone, and every piece that leaves without support in
/// turn, until everything left stands on something. Returns positions in `pieces` in break order:
/// the pieces whose supports were all gone already first, then those resting only on them, and
/// so on, each of those rounds in `pieces`' order.
///
/// Multiple supports are alternatives: a piece stands while any support stands; one resting on
/// nothing (a foundation, a placed building's ground floor) stands on the ground, as does piece
/// 0. `pieces` holds every piece of `blueprint`, in index order (`pieces[i].index == i`), and a
/// piece rests only on earlier ones (as [`parse`] and a placed blueprint have it), so one pass in
/// index order settles every piece after all it rests on: O(pieces + supports), where finding
/// the same fixed point by looking again until nothing changes costs a pass per round.
pub fn collapse(blueprint: &Blueprint, pieces: &mut [PieceState]) -> Vec<usize> {
    debug_assert!(pieces.iter().enumerate().all(|(i, p)| p.index as usize == i), "every piece, in index order");
    /// The round a piece is gone by: 0 gone already, `STANDS` never.
    const STANDS: u32 = u32::MAX;
    let mut gone = vec![STANDS; pieces.len()];
    let mut falling = Vec::new();
    for (i, piece) in pieces.iter().enumerate() {
        if !piece.present() {
            gone[i] = 0;
            continue;
        }
        let supports = &blueprint.pieces[i].rests_on;
        if i == 0 || supports.is_empty() {
            continue;
        }
        debug_assert!(supports.iter().all(|&s| s < i), "piece {i} rests on a later one: {supports:?}");
        // It falls the round after its last support went; a support that is no piece is gone.
        let last = supports.iter().map(|&s| gone.get(s).copied().unwrap_or(0)).max().unwrap_or(0);
        if last != STANDS {
            gone[i] = last + u32::from(!integra_kernel::fault!("structures.collapse_order_ignores_rounds"));
            falling.push(i);
        }
    }
    falling.sort_by_key(|&i| gone[i]);
    for &i in &falling {
        pieces[i].break_piece();
    }
    falling
}

/// When a lifetime of `ticks` begun at tick `now` ends ([`expired`]), as a deadline to store: 0
/// (it never ends) for no lifetime at all (a blueprint's `decay_ticks` of 0).
pub fn deadline(now: u64, ticks: u32) -> u64 {
    if ticks == 0 { 0 } else { now + u64::from(ticks) }
}

/// Whether a lifetime ending at tick `at` ([`deadline`]; 0: never) is over at tick `now`. The
/// deadline is a fact stored once: nothing counts it down, so what holds it is written once, not
/// every tick it lasts, and a client draws what is left of it from the time.
pub fn expired(now: u64, at: u64) -> bool {
    at != 0 && now >= at
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The collapse as it was found before [`collapse`] settled it in one pass: look again until
    /// nothing falls. Kept as the reference the one pass is held to.
    fn collapse_by_rounds(blueprint: &Blueprint, pieces: &mut [PieceState]) -> Vec<usize> {
        let mut broken = Vec::new();
        loop {
            let standing = |index: usize| pieces.iter().any(|p| p.index as usize == index && p.present());
            let falling: Vec<usize> = pieces
                .iter()
                .enumerate()
                .filter(|(_, p)| p.present() && p.index > 0)
                .filter(|(_, p)| {
                    let supports = &blueprint.pieces[p.index as usize].rests_on;
                    !supports.is_empty() && !supports.iter().any(|&i| standing(i))
                })
                .map(|(i, _)| i)
                .collect();
            if falling.is_empty() {
                return broken;
            }
            for i in falling {
                pieces[i].break_piece();
                broken.push(i);
            }
        }
    }

    /// xorshift64*: dice for the structures, the same every run.
    struct Dice(u64);

    impl Dice {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) % n.max(1)
        }
    }

    /// A blueprint of `count` pieces, each after the first resting on up to three earlier ones
    /// (or on the ground), and every piece's state: most standing, some broken, some neither (a
    /// piece cleared away).
    fn random(dice: &mut Dice, count: usize) -> (Blueprint, Vec<PieceState>) {
        let pieces = (0..count)
            .map(|i| {
                let supports = if i == 0 || dice.below(6) == 0 { 0 } else { 1 + dice.below(3) };
                let mut rests_on: Vec<usize> = (0..supports).map(|_| dice.below(i as u64) as usize).collect();
                rests_on.sort_unstable();
                rests_on.dedup();
                PieceData {
                    name: format!("piece {i}"),
                    bounds: Aabb::default(),
                    hull: Hull::boxed(Aabb::default()),
                    material: 0,
                    rests_on,
                    ruin: Ruin::Heap,
                }
            })
            .collect();
        let blueprint = Blueprint {
            id: "random".into(),
            stable: 0,
            name: "random".into(),
            description: String::new(),
            pieces,
            footprint: Aabb::default(),
            decay_ticks: 0,
            placed: false,
            anchor: Vec3::ZERO,
        };
        let states = (0..count)
            .map(|i| {
                let flags = match dice.below(10) {
                    0 | 1 => PieceState::BROKEN,
                    2 => 0,
                    _ => PieceState::PRESENT,
                };
                let health = if flags == PieceState::BROKEN { 0.0 } else { 10.0 };
                PieceState { index: i as u32, flags, health, max: 10.0 }
            })
            .collect();
        (blueprint, states)
    }

    #[test]
    fn one_pass_breaks_what_looking_again_until_nothing_falls_does_in_the_same_order() {
        let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
        let mut fell = 0;
        for round in 0..20_000 {
            let count = 1 + dice.below(if round % 10 == 0 { 400 } else { 40 }) as usize;
            let (blueprint, states) = random(&mut dice, count);
            let (mut once, mut rounds) = (states.clone(), states);
            let broken = collapse(&blueprint, &mut once);
            assert_eq!(broken, collapse_by_rounds(&blueprint, &mut rounds), "structure {round}");
            assert_eq!(once, rounds, "structure {round}");
            fell += broken.len();
        }
        assert!(fell > 50_000, "the structures fall a lot: {fell} pieces");
    }

    #[test]
    fn a_piece_stands_while_any_support_does_and_falls_the_round_after_its_last() {
        let (mut blueprint, _) = random(&mut Dice(1), 6);
        // 1 and 2 on the foundation, 3 on 1 or 2, 4 on 1, 5 on 4.
        for (i, on) in [(1, vec![0]), (2, vec![0]), (3, vec![1, 2]), (4, vec![1]), (5, vec![4])] {
            blueprint.pieces[i].rests_on = on;
        }
        let whole = |i: u32| PieceState { index: i, flags: PieceState::PRESENT, health: 1.0, max: 1.0 };
        let mut pieces: Vec<PieceState> = (0..6).map(whole).collect();
        pieces[1].break_piece();
        assert_eq!(collapse(&blueprint, &mut pieces), [4, 5], "3 stands on 2, 4 and 5 fall in that order");
        pieces[2].break_piece();
        assert_eq!(collapse(&blueprint, &mut pieces), [3]);
        assert!(pieces[0].present(), "the foundation stands on the ground");
    }

    #[test]
    fn a_piece_with_no_state_of_its_own_stands_whole_with_its_material_s_health() {
        let (blueprint, _) = random(&mut Dice(3), 4);
        let materials = load_materials(
            r#"{ "wood": { "name": "Wood", "health": 40, "color": [0.5, 0.4, 0.3], "pattern": "planks", "scale": 1 } }"#,
        )
        .unwrap();
        let worn = PieceState { index: 2, flags: PieceState::PRESENT, health: 5.0, max: 40.0 };
        let all = states(&blueprint, &materials, [('c', worn)]);
        assert_eq!(all.len(), 4);
        assert_eq!(all[2], (Some('c'), worn), "its own state, with what holds it");
        for i in [0, 1, 3] {
            assert_eq!(all[i], (None, whole(&blueprint, i, &materials)));
            assert!(all[i].1.present() && !all[i].1.damaged() && all[i].1.max == 40.0);
        }
    }

    #[test]
    fn a_deadline_is_stored_once_and_over_from_its_tick() {
        assert_eq!(deadline(100, 0), 0, "no lifetime: never");
        assert!(!expired(u64::MAX, 0));
        let at = deadline(100, 30);
        assert_eq!(at, 130);
        assert!(!expired(129, at));
        assert!(expired(130, at) && expired(131, at));
    }

    /// A blow that takes all a piece has left breaks it, the same as one that takes more; a
    /// broken piece takes no more blows.
    #[test]
    fn a_blow_that_takes_all_a_piece_has_left_breaks_it() {
        let mut piece = PieceState { index: 1, flags: PieceState::PRESENT, health: 30.0, max: 40.0 };
        assert!(!damage(&mut piece, 10.0) && piece.present() && piece.health == 20.0);
        assert!(damage(&mut piece, 20.0), "down to nothing: broken");
        assert!(piece.broken() && !piece.present() && piece.health == 0.0);
        assert!(!damage(&mut piece, 5.0), "broken once only");
    }
}
