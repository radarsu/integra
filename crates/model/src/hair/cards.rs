//! Guides to cards: every group becomes guide curves (centrelines of locks), every guide one or
//! more textured strips along it.

use std::collections::HashMap;

use integra_math::ease::smoothstep;
use integra_math::hash::fnv64;
use integra_math::random::{GOLDEN, Rng};

use super::strands::{COLUMNS, Column, MARGIN};
use super::{Group, HAIR, Hair, Kind, Scalp};
use crate::bake::{NO_DECAL, TEXTURED, Vertex, quantise_weights};
use crate::math::{Quat, V3};

/// Segments along one generated lock, and the fewest along a hand-placed one.
pub const SEGMENTS: usize = 10;
/// The most segments along a hand-placed lock: one drawn finer than [`SEGMENTS`] (a bend, an end
/// turned under) keeps its own points up to this many.
pub const MAX_SEGMENTS: usize = 32;
const GOLDEN_ANGLE: f32 = 2.399_963;

/// Generated hair: vertices with `uv` local to their strand region (`regions`, one per vertex),
/// triangles, and counts.
#[derive(Clone, Debug, Default)]
pub struct Cards {
    pub vertices: Vec<Vertex>,
    /// Strand texture region (palette) of each vertex.
    pub regions: Vec<u8>,
    pub indices: Vec<u32>,
    pub cards: usize,
    pub warnings: Vec<String>,
}

/// The stream hair grows from for `seed`: small seeds scattered over the whole state and salted
/// with hair's own constant, so nothing else seeded alike draws the same numbers.
pub(crate) fn hair_rng(seed: u64) -> Rng {
    Rng::seeded(seed.wrapping_mul(GOLDEN) ^ 0x4F82_338B_AED8_9116)
}

/// The distinct (root, tip) colour pairs: the hair's own first, then the groups' overrides. Each
/// gets a strand texture region.
pub fn palettes(hair: &Hair) -> Vec<([f32; 3], [f32; 3])> {
    let mut out = vec![(hair.root, hair.tip)];
    for g in &hair.groups {
        if !out.contains(&(g.root, g.tip)) {
            out.push((g.root, g.tip));
        }
    }
    out
}

/// A lock's centreline and what its strips (or strands) need.
#[derive(Clone, Debug)]
pub(crate) struct Guide {
    pub points: Vec<V3>,
    /// Per point, the direction out of the hair's volume (where bent normals lean); `None`: the
    /// strip's own normal.
    pub radial: Option<Vec<V3>>,
    /// Per point, the strip's across direction when the generator decides it.
    pub across: Option<Vec<V3>>,
    pub width: f32,
    pub taper: f32,
    pub column: Column,
    /// 0 against the scalp .. 1 outermost.
    pub depth: f32,
    pub cards: u32,
    pub random: f32,
    pub palette: u8,
    pub tip_bone: usize,
    pub twist: f32,
    /// The group's colours, waves, randomness and clumping (strands use them directly).
    pub root: [f32; 3],
    pub tip: [f32; 3],
    pub curl: f32,
    pub messy: f32,
    pub clump: f32,
    /// Strands per lock, as a multiple of the hair's.
    pub density: f32,
    /// Passes over what the head wears rather than under it.
    pub over: bool,
}

impl Guide {
    /// Defaults for the fields a generator leaves to [`guides`] (colours, waves, clumping).
    fn blank() -> Guide {
        Guide {
            points: Vec::new(),
            radial: None,
            across: None,
            width: 0.0,
            taper: 0.0,
            column: Column::Loose,
            depth: 0.0,
            cards: 1,
            random: 0.0,
            palette: 0,
            tip_bone: 0,
            twist: 0.0,
            root: [0.0; 3],
            tip: [0.0; 3],
            curl: 0.0,
            messy: 0.0,
            clump: 0.0,
            density: 1.0,
            over: false,
        }
    }

    /// Per point, the strip's across direction (unit, square to the lock) as cards are cut, kept
    /// from flipping between neighbours.
    pub fn across_directions(&self) -> Vec<V3> {
        let n = self.points.len();
        let dirs = directions(&self.points);
        let mut out = Vec::with_capacity(n);
        let mut prev: Option<V3> = None;
        for j in 0..n {
            let a = match (&self.across, &self.radial) {
                (Some(across), _) => across[j],
                (None, Some(radial)) => dirs[j].cross(radial[j]),
                (None, None) => dirs[j].cross(V3::Y),
            };
            let a = if a.length() < 1e-4 { prev.unwrap_or_else(|| basis(dirs[j]).0) } else { a.normalize() };
            let a = match prev {
                Some(p) if p.dot(a) < 0.0 => -a,
                _ => a,
            };
            let a = tangential(a, dirs[j]).normalize();
            out.push(a);
            prev = Some(a);
        }
        out
    }
}

fn tangential(v: V3, n: V3) -> V3 {
    v - n * v.dot(n)
}

fn basis(axis: V3) -> (V3, V3) {
    let helper = if axis.y.abs() < 0.9 { V3::Y } else { V3::X };
    let e1 = axis.cross(helper).normalize();
    (e1, axis.cross(e1).normalize())
}

/// The body around the head as points with normals, in a hash grid: locks are kept outside it
/// (where they hang below the scalp's ellipsoid: over ears, nape, neck).
pub struct Collider {
    cell: f32,
    cells: HashMap<(i32, i32, i32), Vec<(V3, V3)>>,
}

impl Collider {
    pub fn new(points: impl IntoIterator<Item = (V3, V3)>, cell: f32) -> Collider {
        let mut cells: HashMap<_, Vec<_>> = HashMap::new();
        for (p, n) in points {
            cells.entry(Collider::key(p, cell)).or_default().push((p, n));
        }
        Collider { cell, cells }
    }

    fn key(p: V3, cell: f32) -> (i32, i32, i32) {
        ((p.x / cell).floor() as i32, (p.y / cell).floor() as i32, (p.z / cell).floor() as i32)
    }

    /// The nearest surface point to `p` within a cell or so, and its normal.
    pub fn nearest(&self, p: V3) -> Option<(V3, V3)> {
        let (x, y, z) = Collider::key(p, self.cell);
        let mut best: Option<(f32, V3, V3)> = None;
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    for &(q, n) in self.cells.get(&(x + dx, y + dy, z + dz)).map_or(&[][..], |v| v.as_slice()) {
                        let d = (p - q).length();
                        if best.is_none_or(|b| d < b.0) {
                            best = Some((d, q, n));
                        }
                    }
                }
            }
        }
        best.map(|(_, q, n)| (q, n))
    }

    /// `p` moved onto the surface (`gap` above it) when it floats within `reach` of it, along the
    /// surface's normal: where a lock grows from the skin rather than from the scalp's
    /// ellipsoid, which stands well off the skull at the temples.
    pub fn settle(&self, p: V3, gap: f32, reach: f32) -> V3 {
        match self.nearest(p) {
            Some((q, n)) => {
                let above = (p - q).dot(n);
                if above > gap && above < reach { p - n * (above - gap) } else { p }
            }
            None => p,
        }
    }

    /// `p` pushed out along the nearest surface point's normal until it is `gap` above it.
    pub fn push_out(&self, p: V3, gap: f32) -> V3 {
        let (x, y, z) = Collider::key(p, self.cell);
        let mut best: Option<(f32, V3, V3)> = None;
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    for &(q, n) in self.cells.get(&(x + dx, y + dy, z + dz)).map_or(&[][..], |v| v.as_slice()) {
                        let d = (p - q).length();
                        if best.is_none_or(|b| d < b.0) {
                            best = Some((d, q, n));
                        }
                    }
                }
            }
        }
        match best {
            Some((_, q, n)) => {
                let above = (p - q).dot(n);
                if above < gap { p + n * (gap - above) } else { p }
            }
            None => p,
        }
    }
}

/// What locks grow around: the scalp's ellipsoid, and the body when there is one (and the skull
/// under the ellipsoid, when known: hand-placed locks may lie closer than the ellipsoid).
pub struct Head<'a> {
    pub scalp: &'a Scalp,
    pub collider: Option<&'a Collider>,
    pub skull: Option<&'a super::cover::Shell>,
}

impl Head<'_> {
    fn push_out(&self, p: V3, shell: f32) -> V3 {
        let p = self.scalp.push_out(p, shell);
        match self.collider {
            Some(c) => c.push_out(p, ((shell - 1.0) * self.scalp.r.max_element()).max(0.0) + 0.002),
            None => p,
        }
    }

    /// A hand-placed lock's point kept out of the head: off the skull where it is known, else
    /// off the scalp's ellipsoid; and off the body.
    fn keep_out(&self, p: V3) -> V3 {
        match self.skull {
            Some(skull) => {
                let p = skull.keep_out(p);
                match self.collider {
                    Some(c) => c.push_out(p, 0.0015),
                    None => p,
                }
            }
            None => self.push_out(p, 1.0),
        }
    }
}

/// Hair cards for the whole hair: cap, then every group's locks, kept outside `collider` (the
/// body around the head) when given.
pub fn generate(hair: &Hair, collider: Option<&Collider>) -> Cards {
    let mut cards = generate_cap(hair, collider);
    for guide in guides(hair, collider, None) {
        emit(hair, &guide, &mut cards);
    }
    cards
}

/// Only the scalp cap's cards (none without a cap): what strand hair keeps of the cards, a dense
/// short layer so no skin shows between the roots.
pub fn generate_cap(hair: &Hair, collider: Option<&Collider>) -> Cards {
    let head = Head { scalp: &hair.scalp, collider, skull: None };
    let mut cards = Cards::default();
    if hair.cap {
        cap(hair, &head, &mut cards);
    }
    cards
}

/// Every group's locks as guides (centrelines with their widths, layers and colours), kept
/// outside `collider` when given: what cards are cut along and strands are grown around.
pub(crate) fn guides(hair: &Hair, collider: Option<&Collider>, skull: Option<&super::cover::Shell>) -> Vec<Guide> {
    let head = Head { scalp: &hair.scalp, collider, skull };
    let palettes = palettes(hair);
    let mut out = Vec::new();
    for g in &hair.groups {
        let palette = palettes.iter().position(|&p| p == (g.root, g.tip)).unwrap_or(0) as u8;
        let base = g.name.trim_end_matches(" (mirrored)");
        let mirrored = base.len() != g.name.len();
        let mut rng = hair_rng(fnv64(base.as_bytes()) ^ (g.seed as u64).wrapping_mul(7919));
        let guides = match &g.kind {
            Kind::Patch { .. } => patch(hair, &head, g, &mut rng, mirrored),
            Kind::Tail { along, thickness } => tail(g, along, *thickness, &mut rng),
            Kind::Locks(locks) => locks
                .iter()
                .map(|l| {
                    let segments = (l.len() - 1).clamp(SEGMENTS, MAX_SEGMENTS);
                    let points: Vec<V3> = resample(l, segments).into_iter().map(|p| head.keep_out(p)).collect();
                    let radial = points.iter().map(|&p| volume_normal(&hair.scalp, p)).collect();
                    Guide {
                        points,
                        radial: Some(radial),
                        across: None,
                        width: g.width,
                        taper: g.taper,
                        column: column_for(g, &mut rng),
                        depth: 0.9,
                        cards: g.cards,
                        random: rng.unit(),
                        palette: 0,
                        tip_bone: g.bone,
                        twist: 0.0,
                        ..Guide::blank()
                    }
                })
                .collect(),
        };
        for mut guide in guides {
            guide.palette = palette;
            guide.root = g.root;
            guide.tip = g.tip;
            guide.curl = g.curl;
            guide.messy = g.messy;
            guide.density = g.density;
            guide.clump = g.clump;
            guide.over = g.over;
            out.push(guide);
        }
    }
    out
}

/// Where a point's bent normal leans: out of the head's volume.
pub(crate) fn volume_normal(scalp: &Scalp, p: V3) -> V3 {
    (scalp.normal(p) + (p - scalp.c).normalize()).normalize()
}

fn column_for(g: &Group, rng: &mut Rng) -> Column {
    let wavy = g.curl > 0.3;
    let pick = |c: f32| match (wavy, c) {
        (false, c) if c < 0.33 => Column::Loose,
        (false, c) if c < 0.7 => Column::Clumped,
        (false, _) => Column::Spike,
        (true, c) if c < 0.45 => Column::WavyLoose,
        (true, _) => Column::WavyClumped,
    };
    pick((g.clump + rng.signed() * 0.2).clamp(0.0, 1.0))
}

/// Locks growing from a patch of the scalp.
fn patch(hair: &Hair, head: &Head, g: &Group, rng: &mut Rng, mirrored: bool) -> Vec<Guide> {
    let Kind::Patch { at, radius, flow, lift, length } = g.kind.clone() else { return Vec::new() };
    let scalp = &hair.scalp;
    // A mirrored group replays its original's random choices, mirrored, so the pair is
    // symmetric.
    let m = |v: V3| if mirrored { v.mirror_x() } else { v };
    let (e1, e2) = basis(m(at));
    let mut guides = Vec::new();
    let flyaways = if g.messy >= 0.25 { g.count.div_ceil(5) } else { 0 };
    for i in 0..g.count + flyaways {
        let flyaway = i >= g.count;
        let u = ((i % g.count) as f32 + rng.range(0.15, 0.85)) / g.count as f32;
        let theta = radius * u.sqrt();
        let phi = i as f32 * GOLDEN_ANGLE + rng.signed() * 0.3;
        let mut d = m((m(at) * theta.cos() + (e1 * phi.cos() + e2 * phi.sin()) * theta.sin()).normalize());
        let floor = scalp.hairline_elevation(d) - 0.01;
        if d.y.asin() < floor {
            let h = V3::new(d.x, 0.0, d.z);
            let h = if h.length() < 1e-4 { V3::Z } else { h.normalize() };
            d = h * floor.cos() + V3::Y * floor.sin();
        }
        let root = head.push_out(scalp.c + (scalp.point(d) - scalp.c) * 0.97, 0.97);
        let n0 = scalp.normal(root);
        let flow_v = flow.unwrap_or(n0);
        let mut ft = tangential(flow_v, n0);
        if ft.length() < 0.15 {
            ft = tangential(-V3::Y, n0);
            if ft.length() < 0.15 {
                ft = tangential(d - at, n0);
            }
        }
        let ft = ft.normalize();
        // Fan out a little from the patch centre.
        let fan = tangential(d - at, n0);
        let ft = (ft + fan * (0.15 + 0.8 * g.messy)).normalize();
        let messy = if flyaway { (g.messy * 1.6).min(1.0) } else { g.messy };
        let lift_angle = (lift * std::f32::consts::FRAC_PI_2 + rng.signed() * messy * 0.3).clamp(0.0, 1.5);
        let dir0 =
            (ft * lift_angle.cos() + n0 * lift_angle.sin() + m(V3::from(rng.direction())) * messy * 0.2).normalize();
        let len = rng.range(length.0, length.1) * (1.0 + rng.signed() * messy * 0.2) * if flyaway { 1.1 } else { 1.0 };
        let width = g.width * (1.0 + rng.signed() * messy * 0.3) * if flyaway { 0.6 } else { 1.0 };
        let outer = 1.0 + (0.004 + 0.01 * lift) / scalp.r.max_element();
        let points = grow(head, root, dir0, len, g, lift, messy, outer, rng, mirrored);
        let radial = points.iter().map(|&p| volume_normal(scalp, p)).collect();
        guides.push(Guide {
            points,
            radial: Some(radial),
            across: None,
            width,
            taper: g.taper,
            column: if flyaway { Column::Flyaway } else { column_for(g, rng) },
            depth: if flyaway { 1.0 } else { rng.range(0.7, 1.0) },
            cards: if flyaway { 1 } else { g.cards },
            random: rng.unit(),
            palette: 0,
            tip_bone: g.bone,
            twist: rng.signed() * 0.25,
            ..Guide::blank()
        });
        if g.volume && !flyaway {
            let angle = lift_angle * 0.5;
            let dir = (ft * angle.cos() + n0 * angle.sin()).normalize();
            let shell = 1.0 + 0.002 / scalp.r.max_element();
            let points = grow(head, root, dir, len * 0.8, g, lift * 0.5, messy * 0.5, shell, rng, mirrored);
            let radial = points.iter().map(|&p| volume_normal(scalp, p)).collect();
            guides.push(Guide {
                points,
                radial: Some(radial),
                across: None,
                width: width * 1.6,
                taper: g.taper * 0.7,
                column: Column::Dense,
                depth: 0.3,
                cards: 1,
                random: rng.unit(),
                palette: 0,
                tip_bone: g.bone,
                twist: 0.0,
                ..Guide::blank()
            });
        }
    }
    guides
}

/// Grow a lock from `root` along `dir`: drooping under `gravity`, wandering by `messy`, hugging
/// the scalp when it lies flat (`lift` low), never inside `shell` × the scalp.
#[allow(clippy::too_many_arguments)]
fn grow(
    head: &Head,
    root: V3,
    dir: V3,
    length: f32,
    g: &Group,
    lift: f32,
    messy: f32,
    shell: f32,
    rng: &mut Rng,
    mirrored: bool,
) -> Vec<V3> {
    let m = |v: V3| if mirrored { v.mirror_x() } else { v };
    let scalp = head.scalp;
    let step = length / SEGMENTS as f32;
    let mut points = vec![root];
    let (mut p, mut dir) = (root, dir);
    // Only locks that lie down hug the scalp: standing ones (spikes) stay straight.
    let hug = 0.6 * (1.0 - smoothstep(0.1, 0.4, lift));
    for _ in 0..SEGMENTS {
        dir = (dir - V3::Y * (g.gravity * 0.32) + m(V3::from(rng.direction())) * (messy * 0.1)).normalize();
        let mut next = p + dir * step;
        let q = (next - scalp.c).div_elem(scalp.r);
        let n = q.length();
        // Lie along the scalp while above its lower part; hang free below it.
        let k = hug * smoothstep(-0.75, -0.3, q.y / n.max(1e-6));
        if n > shell && k > 0.0 {
            next = next.lerp(scalp.c + (next - scalp.c) * (shell / n), k);
        }
        next = head.push_out(next, shell);
        dir = (next - p).normalize();
        p = next;
        points.push(p);
    }
    if g.curl > 0.0 {
        let phase = rng.range(0.0, std::f32::consts::TAU);
        let frequency = rng.range(1.1, 1.6);
        let dirs = directions(&points);
        for (k, p) in points.iter_mut().enumerate() {
            let t = k as f32 / SEGMENTS as f32;
            let side = dirs[k].cross(scalp.normal(*p));
            if side.length() > 1e-4 {
                let wave = (t * std::f32::consts::TAU * frequency + phase).sin() * g.curl * g.width * 0.7;
                *p += side.normalize() * (wave * smoothstep(0.0, 0.25, t));
            }
        }
    }
    points
}

/// Of a tail's `thickness`, how much is left where it leaves its tie (its root).
const TAIL_TIED: f32 = 0.3;
/// How far along a tail it flares from its tie to its full thickness.
const TAIL_FLARE: f32 = 0.2;

/// A ponytail-like bundle around a curve: gathered into its tie at the root, flaring out to
/// `thickness` past it.
fn tail(g: &Group, along: &[V3], thickness: f32, rng: &mut Rng) -> Vec<Guide> {
    let centre = resample(along, SEGMENTS);
    let dirs = directions(&centre);
    // Parallel-transported frame along the curve.
    let (mut e1, _) = basis(dirs[0]);
    let mut frames = Vec::new();
    for &t in &dirs {
        e1 = tangential(e1, t).normalize();
        frames.push((e1, t.cross(e1).normalize()));
    }
    let mut guides = Vec::new();
    for i in 0..g.count {
        let phi = std::f32::consts::TAU * i as f32 / g.count as f32 + rng.signed() * 0.4;
        let r = thickness * rng.range(0.4, 1.0);
        let mut points = Vec::new();
        let (mut radial, mut across) = (Vec::new(), Vec::new());
        let drift = V3::from(rng.direction()) * (g.messy * thickness);
        for (j, (&c, &(f1, f2))) in centre.iter().zip(&frames).enumerate() {
            let t = j as f32 / SEGMENTS as f32;
            let out = f1 * phi.cos() + f2 * phi.sin();
            let flare = TAIL_TIED + (1.0 - TAIL_TIED) * smoothstep(0.0, TAIL_FLARE, t);
            let shrink = 1.0 - g.taper * 0.75 * t.powf(1.3) - g.clump * 0.2 * t;
            points.push(c + out * (r * flare * shrink.max(0.05)) + drift * t);
            radial.push(out);
            across.push(f2 * phi.cos() - f1 * phi.sin());
        }
        guides.push(Guide {
            points,
            radial: Some(radial),
            across: Some(across),
            width: g.width * rng.range(0.85, 1.15),
            taper: g.taper,
            column: column_for(g, rng),
            depth: 0.55 + 0.45 * r / thickness.max(1e-6),
            cards: g.cards,
            random: rng.unit(),
            palette: 0,
            tip_bone: g.bone,
            twist: rng.signed() * 0.3,
            ..Guide::blank()
        });
    }
    if g.volume {
        // The inner layer is as wide as the whole bundle: it starts inside it, past the tie.
        let past_tie = (SEGMENTS as f32 * TAIL_FLARE * 0.5).round() as usize;
        for k in 0..3 {
            let angle = k as f32 * std::f32::consts::PI / 3.0;
            let across: Vec<V3> =
                frames[past_tie..].iter().map(|&(f1, f2)| f1 * angle.cos() + f2 * angle.sin()).collect();
            guides.push(Guide {
                points: centre[past_tie..].to_vec(),
                radial: None,
                across: Some(across),
                width: thickness * 2.0,
                taper: g.taper,
                column: Column::Dense,
                depth: 0.3,
                cards: 1,
                random: rng.unit(),
                palette: 0,
                tip_bone: g.bone,
                twist: 0.0,
                ..Guide::blank()
            });
        }
    }
    guides
}

/// Unit directions along a polyline (central differences).
pub(crate) fn directions(points: &[V3]) -> Vec<V3> {
    let n = points.len();
    (0..n)
        .map(|j| {
            let (a, b) = (points[j.saturating_sub(1)], points[(j + 1).min(n - 1)]);
            let d = b - a;
            if d.length() < 1e-9 { V3::Y } else { d.normalize() }
        })
        .collect()
}

/// `segments + 1` points evenly spaced (by length) along the Catmull-Rom curve through `points`.
pub fn resample(points: &[V3], segments: usize) -> Vec<V3> {
    let n = points.len();
    let at = |i: isize| points[i.clamp(0, n as isize - 1) as usize];
    let mut dense = Vec::new();
    for i in 0..n as isize - 1 {
        let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        let steps = 16;
        for s in 0..steps {
            let t = s as f32 / steps as f32;
            let (t2, t3) = (t * t, t * t * t);
            dense.push(
                (p1 * 2.0
                    + (p2 - p0) * t
                    + (p0 * 2.0 - p1 * 5.0 + p2 * 4.0 - p3) * t2
                    + (p1 * 3.0 - p0 - p2 * 3.0 + p3) * t3)
                    * 0.5,
            );
        }
    }
    dense.push(points[n - 1]);
    let mut lengths = vec![0.0f32];
    for w in dense.windows(2) {
        lengths.push(lengths.last().unwrap() + (w[1] - w[0]).length());
    }
    let total = *lengths.last().unwrap();
    let mut out = Vec::with_capacity(segments + 1);
    let mut k = 0;
    for s in 0..=segments {
        let target = total * s as f32 / segments as f32;
        while k + 1 < lengths.len() - 1 && lengths[k + 1] < target {
            k += 1;
        }
        let span = (lengths[k + 1] - lengths[k]).max(1e-9);
        out.push(dense[k].lerp(dense[k + 1], ((target - lengths[k]) / span).clamp(0.0, 1.0)));
    }
    out
}

fn column_u(column: Column) -> (f32, f32) {
    let c = column as u32 as f32;
    let pad = 0.03;
    ((c + pad) / COLUMNS as f32, (c + 1.0 - pad) / COLUMNS as f32)
}

#[allow(clippy::too_many_arguments)]
fn vertex(
    hair: &Hair,
    p: V3,
    normal: V3,
    tangent: V3,
    uv: [f32; 2],
    along: f32,
    depth: f32,
    random: f32,
    tip_bone: usize,
) -> Vertex {
    let w = if tip_bone == hair.bone { 0.0 } else { smoothstep(0.1, 1.0, along) };
    let mut bones = vec![(hair.bone, 1.0 - w), (tip_bone, w)];
    bones.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (joints, weights) = quantise_weights(&bones);
    Vertex {
        position: p.to_array(),
        normal: normal.to_array(),
        tangent: [tangent.x, tangent.y, tangent.z, 1.0],
        uv,
        joints,
        weights,
        decal_uv: [along, depth],
        decal_fade: random,
        material: hair.material as u32 | (NO_DECAL as u32) << 8 | TEXTURED | HAIR,
        // Replaced by the cards' centres of rotation at bake.
        centre: p.to_array(),
    }
}

/// The strips of one guide.
fn emit(hair: &Hair, g: &Guide, out: &mut Cards) {
    let n = g.points.len();
    let dirs = directions(&g.points);
    let base_across = g.across_directions();
    let (u0, u1) = column_u(g.column);
    for c in 0..g.cards {
        let angle = (c as f32 - (g.cards - 1) as f32 * 0.5) * std::f32::consts::PI / (g.cards as f32 + 1.0) + g.twist;
        let first = out.vertices.len() as u32;
        for j in 0..n {
            let t = j as f32 / (n - 1) as f32;
            let a = Quat::from_axis_angle(dirs[j], angle).rotate(base_across[j]);
            let mut card_n = a.cross(dirs[j]).normalize();
            // The texture's across axis (u) runs along -a, which is the shader's bitangent
            // (normal × tangent) for the unflipped normal: flipping it flips the sign.
            let mut sign = 1.0;
            let normal = match &g.radial {
                Some(radial) => {
                    if card_n.dot(radial[j]) < 0.0 {
                        card_n = -card_n;
                        sign = -1.0;
                    }
                    // Mostly the volume's normal: neighbouring cards shade alike, so the hair
                    // reads as one mass with a continuous highlight, not a patchwork of strips.
                    (radial[j] * 0.88 + card_n * 0.12).normalize()
                }
                None => card_n,
            };
            let width = g.width * (1.0 - g.taper * t.powf(1.3)).max(0.06);
            let half = a * (width * 0.5);
            let v = MARGIN + (1.0 - 2.0 * MARGIN) * t;
            for (p, u) in [(g.points[j] + half, u0), (g.points[j] - half, u1)] {
                let mut vertex = vertex(hair, p, normal, dirs[j], [u, v], t, g.depth, g.random, g.tip_bone);
                vertex.tangent[3] = sign;
                out.vertices.push(vertex);
                out.regions.push(g.palette);
            }
        }
        for j in 0..n as u32 - 1 {
            let (a, b, c2, d) = (first + 2 * j, first + 2 * j + 1, first + 2 * j + 2, first + 2 * j + 3);
            out.indices.extend_from_slice(&[a, b, d, a, d, c2]);
        }
    }
    out.cards += g.cards as usize;
}

/// The scalp cap: a dense short-hair layer over the scalp inside the hairline, streaks running
/// from the crown down to the hairline, fading out along it.
fn cap(hair: &Hair, head: &Head, out: &mut Cards) {
    const AROUND: usize = 40;
    const DOWN: usize = 12;
    let scalp = &hair.scalp;
    let (u0, u1) = column_u(Column::Scalp);
    let half_pi = std::f32::consts::FRAC_PI_2;
    let dir = |az: f32, el: f32| V3::new(az.sin() * el.cos(), el.sin(), az.cos() * el.cos());
    for a in 0..AROUND {
        let first = out.vertices.len() as u32;
        for (side, u) in [(a, u0), (a + 1, u1)] {
            let az = side as f32 / AROUND as f32 * std::f32::consts::TAU;
            let bottom = scalp.hairline_elevation(dir(az, 0.0)) - 0.03;
            for k in 0..=DOWN {
                let t = k as f32 / DOWN as f32;
                let el = half_pi - (half_pi - bottom) * t;
                let d = dir(az, el);
                let p = head.push_out(scalp.point(d), 1.0);
                let below = scalp.point(dir(az, el - 0.02));
                let tangent = (below - p).normalize();
                let normal = scalp.normal(p);
                out.vertices.push(vertex(
                    hair,
                    p,
                    normal,
                    tangent,
                    [u, MARGIN + (1.0 - 2.0 * MARGIN) * t],
                    t,
                    0.0,
                    0.5,
                    hair.bone,
                ));
                out.regions.push(0);
            }
        }
        let column = (DOWN + 1) as u32;
        for k in 0..DOWN as u32 {
            let (a0, a1, b0, b1) = (first + k, first + k + 1, first + column + k, first + column + k + 1);
            out.indices.extend_from_slice(&[a0, a1, b1, a0, b1, b0]);
        }
    }
    out.cards += AROUND;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hair::{Group, Hair, Kind, Scalp};

    #[test]
    fn a_hand_placed_lock_keeps_the_points_it_was_drawn_with() {
        // A bend or an end turned under needs more than SEGMENTS; a lock drawn coarser still
        // gets SEGMENTS, and one drawn finer than MAX_SEGMENTS is thinned to it.
        let scalp = Scalp { c: V3::ZERO, r: V3::splat(0.09), hairline: [0.5, 0.1, -0.7] };
        let lock = |n: usize| -> Vec<V3> {
            (0..n).map(|k| V3::new(0.12, 0.05 - 0.15 * k as f32 / (n - 1) as f32, 0.01 * (k as f32).sin())).collect()
        };
        let group = Group {
            name: "locks".into(),
            kind: Kind::Locks(vec![lock(4), lock(22), lock(60)]),
            bone: 0,
            count: 1,
            width: 0.03,
            taper: 0.5,
            clump: 0.2,
            gravity: 0.3,
            curl: 0.0,
            messy: 0.0,
            density: 1.0,
            cards: 1,
            volume: false,
            over: false,
            root: [0.1; 3],
            tip: [0.2; 3],
            seed: 0,
        };
        let hair = Hair {
            material: 0,
            bone: 0,
            scalp,
            cap: false,
            root: [0.1; 3],
            tip: [0.2; 3],
            roughness: 0.3,
            transmission: 0.6,
            strands: 60,
            frizz: 0.0,
            size: 256,
            as_strands: true,
            strand_width: 0.0004,
            strands_per_lock: 60,
            groups: vec![group],
        };
        let points: Vec<usize> = guides(&hair, None, None).iter().map(|g| g.points.len()).collect();
        assert_eq!(points, [SEGMENTS + 1, 22, MAX_SEGMENTS + 1]);
    }

    #[test]
    fn a_seed_grows_the_same_hair() {
        // Hair draws from the shared generator, its seed scattered and salted: the numbers a seed
        // gives must not move, or every groom changes.
        let mut rng = super::hair_rng(7);
        assert_eq!([rng.next_u64(), rng.next_u64()], [0xFC21_F96C_0210_F277, 0x23BB_6564_8644_C121]);
    }
}
