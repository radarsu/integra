//! A pond in the course's floor (`shape.pond`): one small hollow off the path, carved last,
//! before water settles, so the land is sure to hold a little standing water somewhere along its
//! course whatever else it is.
//!
//! **Where.** Its middle is drawn along the course within `along`, on the floor at least `inside`
//! metres in from its edge (a negative `inside`: so far out into the foot of its walls), where the
//! ground is at most `max_slope` steep, and `clear` metres beyond its shore from the path's line,
//! the river's and every landing of the path (where a game sets its sites down). The first draw
//! that fits is kept; with none in [`TRIES`] there is no pond.
//!
//! **Its hollow** has a natural shore: a disc `radius` metres across (a range, drawn per map)
//! pushed about by noise, up to [`WARP`] of its radius in or out (its middle stays put), so it
//! bays and juts. Where its middle has room for the disc (`clear` and all) but not for its shore
//! pushed out that far, it is drawn smaller to fit, down to 1 / (1 + [`WARP`]) of its radius. Its
//! water stands at the lowest ground round that shore, and its bed is deepest off to one side (the deep side, drawn per map), `depth` below that water, its middle as deep;
//! towards the far shore it rises onto a shallow shelf before the bank, where reeds would stand.
//! Its banks blend back into the land over `bank` metres. It only ever lowers the ground.
//!
//! It holds its water ([`Pool`]) whatever the map's `water` says a lake needs: the one pond of a dry
//! land, whose other hollows stay dry.
//!
//! Where it lies is kept on the course ([`Course::pond`]), so what is laid on the land later knows.

use integra_kernel::Random;
use integra_math::ease::smoothstep;

use crate::course::Course;
use crate::grid::{Grid, Heightfield};
use crate::noise::Fractal;
use crate::num::{derive, lerp, min, salt};
use crate::recipe::PondSpec;

/// How many middles are drawn before the land is taken to have no room for a pond.
pub const TRIES: usize = 600;
/// How far its shore is pushed in or out, as a share of its radius.
const WARP: f32 = 0.35;
/// How far off its middle its deepest point lies, as a share of its radius.
const DEEP: f32 = 0.3;
/// How deep its shelf is, as a share of its depth.
const SHELF: f32 = 0.3;

/// The pond's own water: the sample in its middle, how high it stands, and where (1 under it, else 0).
pub struct Pool {
    pub middle: usize,
    pub level: f32,
    pub under: Grid<u16>,
}

/// Carve the pond `spec` into `ground` along `course` (its path and river laid), keeping where it
/// lies on the course; landings are `[along, radius]` on the path's line, as `shape.path` has them. Its
/// water, if there is a pond.
pub fn carve(
    ground: &mut Heightfield,
    spec: &PondSpec,
    course: &mut Course,
    landings: &[[f32; 2]],
    seed: u64,
) -> Option<Pool> {
    let mut rng = Random::seeded(derive(seed, salt("pond")));
    let drawn = rng.range(spec.radius[0], spec.radius[1]);
    let ([cx, cz], room) = site(ground, spec, course, landings, drawn, &mut rng)?;
    // As large as drawn where its shore, pushed out as far as it goes, keeps clear; smaller where not.
    let radius = min(drawn, room / (1.0 + WARP));
    // The deep side: a direction drawn in the square and kept to the ring round its middle (no trig).
    let mut side = [1.0f32, 0.0];
    for _ in 0..8 {
        let (ux, uz) = (rng.range(-1.0, 1.0), rng.range(-1.0, 1.0));
        let d2 = ux * ux + uz * uz;
        if d2 > 0.04 && d2 <= 1.0 {
            let d = d2.sqrt();
            side = [ux / d, uz / d];
            break;
        }
    }
    let shore = Fractal::fbm(derive(seed, salt("pond shore")) as u32, 2);
    let frame = ground.frame;
    let scale = radius * 0.5;
    // Where each sample lies against the disc: its offset from the middle once pushed about, the
    // push growing from none at the middle to the whole of it at the shore and beyond.
    let pushed = |x: f32, z: f32| {
        let (dx, dz) = (x - cx, z - cz);
        let q = min((dx * dx + dz * dz).sqrt() / radius, 1.0);
        let push = WARP * radius * q;
        let (u, v) = (x / scale, z / scale);
        (dx + push * shore.sample(u, v), dz + push * shore.sample(u + 31.7, v - 17.3))
    };
    let reach = radius * (1.0 + WARP) + spec.bank;
    let (i0, j0) = frame.nearest(cx - reach, cz - reach);
    let (i1, j1) = frame.nearest(cx + reach, cz + reach);
    // Its water stands at the lowest ground round its shore (a ring of samples closed however its bays
    // stretch it).
    let ring = 1.6 * frame.cell / radius;
    let mut rim = f32::INFINITY;
    for j in j0..=j1 {
        for i in i0..=i1 {
            let [x, z] = frame.position(i, j);
            let (px, pz) = pushed(x, z);
            let q = (px * px + pz * pz).sqrt() / radius;
            if (q - 1.0).abs() <= ring {
                rim = min(rim, ground.heights.get(i, j));
            }
        }
    }
    if !rim.is_finite() {
        rim = ground.height_at(cx, cz);
    }
    let bed = rim - spec.depth;
    let mut under = Grid::new(frame.nx, frame.nz, 0u16);
    let (ox, oz) = (side[0] * DEEP * radius, side[1] * DEEP * radius);
    for j in j0..=j1 {
        for i in i0..=i1 {
            let [x, z] = frame.position(i, j);
            let (px, pz) = pushed(x, z);
            let d = (px * px + pz * pz).sqrt();
            let h = ground.heights.get(i, j);
            let surface = if d < radius {
                // How far from the deepest point towards the shore, along the line through it.
                let (wx, wz) = (px - ox, pz - oz);
                let w = (wx * wx + wz * wz).sqrt();
                let out = if w > 1e-4 {
                    let (ux, uz) = (wx / w, wz / w);
                    let b = ux * ox + uz * oz;
                    let c = ox * ox + oz * oz - radius * radius;
                    w / (-b + (b * b - c).sqrt())
                } else {
                    0.0
                };
                let deep = lerp(1.0, SHELF, smoothstep(0.35, 0.65, out)) * (1.0 - smoothstep(0.85, 1.0, out));
                lerp(rim, bed, deep)
            } else if d < radius + spec.bank {
                lerp(rim, h, smoothstep(0.0, 1.0, (d - radius) / spec.bank))
            } else {
                continue;
            };
            ground.heights.set(i, j, min(h, surface));
            if d < radius && min(h, surface) < rim {
                under.set(i, j, 1);
            }
        }
    }
    course.pond = Some([cx, cz, radius]);
    let (i, j) = frame.nearest(cx, cz);
    Some(Pool { middle: j * frame.nx + i, level: rim, under })
}

/// Where the pond's middle lies (see the module docs), if anywhere, and how far its shore may
/// reach from there (`clear` short of the nearest of what it keeps clear of): points drawn along the
/// course's line within `along`, across its floor and a little beyond, and every other draw in one
/// of its side pockets whose mouth is within `along` (a bay off the road is a pond's place).
fn site(
    ground: &Heightfield,
    spec: &PondSpec,
    course: &Course,
    landings: &[[f32; 2]],
    radius: f32,
    rng: &mut Random,
) -> Option<([f32; 2], f32)> {
    let frame = ground.frame;
    let [x0, z0, x1, z1] = frame.bounds();
    let keep = radius + spec.clear;
    let landing_at: Vec<([f32; 2], f32)> = match &course.path {
        Some(path) => landings.iter().map(|&[along, r]| (path.at(along).0, r)).collect(),
        None => Vec::new(),
    };
    let pockets: Vec<&crate::course::Pocket> = course
        .pockets
        .iter()
        .filter(|p| {
            let [mx, mz] = p.points[0];
            let (i, j) = frame.nearest(mx, mz);
            (spec.along[0]..=spec.along[1]).contains(&course.along.get(i, j))
        })
        .collect();
    for n in 0..TRIES {
        let (x, z) = if n % 2 == 1 && !pockets.is_empty() {
            let pocket = pockets[rng.below(pockets.len() as u32) as usize];
            let last = pocket.points.len() - 1;
            let k = (last / 3 + rng.below((last - last / 3 + 1) as u32) as usize).min(last);
            let [px, pz] = pocket.points[k];
            let spread = pocket.half[k] * 0.5;
            (px + rng.range(-spread, spread), pz + rng.range(-spread, spread))
        } else {
            let along = rng.range(spec.along[0], spec.along[1]);
            let ([lx, lz], k) = course.line.at(along);
            let [tx, tz] = course.line.tangent(k);
            let half = course.width[k.min(course.width.len() - 1)] * 0.5 - spec.inside;
            let across = rng.range(-half - radius, half + radius);
            (lx - tz * across, lz + tx * across)
        };
        if x < x0 + keep || x > x1 - keep || z < z0 + keep || z > z1 - keep {
            continue;
        }
        let (i, j) = frame.nearest(x, z);
        let along = course.along.get(i, j);
        if along < spec.along[0] || along > spec.along[1] || course.beyond.get(i, j) > -spec.inside {
            continue;
        }
        if ground.slope(i, j) > spec.max_slope {
            continue;
        }
        // The room round it: to the map's edge, the path, the river (2 m off its line) and each landing.
        let mut room = min(min(x - x0, x1 - x), min(z - z0, z1 - z));
        if let Some(p) = &course.path_distance {
            room = min(room, p.get(i, j));
        }
        if let Some(river) = &course.river {
            room = min(room, river.line.nearest(x, z, 0).distance - 2.0);
        }
        for &([lx, lz], r) in &landing_at {
            let (dx, dz) = (lx - x, lz - z);
            room = min(room, (dx * dx + dz * dz).sqrt() - r);
        }
        if room < keep {
            continue;
        }
        return Some(([x, z], room - spec.clear));
    }
    None
}
