//! What one picture shows, measured: the foe and the player in it and how they stand out, what lies
//! over the foe, what is burnt out to white, which colours fill it, what flat shapes stand in it,
//! and the ground as it would be seen from above.

use crate::flat::{self, Flat};
use crate::pixels::{BESIDE, Interface, Mask, NOBODY, View, Who, World, at_share, chroma, hue, luma};
use crate::rules::Rules;
use crate::struck::{self, Shape};
use crate::take::{Picture, Thing};

/// A sixth of the colour wheel's halves: how finely hues are told apart.
pub const HUES: usize = 12;
/// The size every picture is kept at to be held against its neighbours.
pub const SMALL: [usize; 2] = [160, 90];
/// The side of a cell of the ground seen from above (metres), and how far from the player it is
/// kept.
const CELL: f32 = 0.4;
const NEAR: f32 = 18.0;

/// How a body looks in a picture.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Body {
    pub entity: Option<u64>,
    pub name: String,
    pub share: f32,
    pub bounds: [f32; 4],
    pub attacks: bool,
    pub at: Option<[f32; 3]>,
    /// Where its head is ([`Thing::head`]).
    pub head: Option<Option<[f32; 2]>>,
    /// The shares of it guides and the interface lie over, and of the interface's what lies over
    /// its head.
    pub guided: f32,
    pub covered: f32,
    pub head_covered: f32,
    /// The luma a tenth, half and nine tenths of its pixels are under (0..255).
    pub dark: u8,
    pub middle: u8,
    pub light: u8,
    /// The share of its pixels that are pale: bright, and near no colour.
    pub pale: f32,
    /// The share of its width that ends at the picture's top edge: how much of it goes on above.
    pub cut: f32,
    /// The median difference in luma across its silhouette, and the median luma behind it.
    pub contrast: Option<f32>,
    pub behind: Option<f32>,
}

/// A guide as it shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mark {
    pub name: String,
    pub share: f32,
    /// How far it steps out of what is round it (0..255, in the channel that steps most) where it is
    /// loudest: a line is as loud as its brightest stretch, however faint what it encloses.
    pub loud: f32,
    pub bounds: [f32; 4],
}

/// What one picture shows.
#[derive(Clone, Debug, Default)]
pub struct Look {
    pub foe: Option<Body>,
    pub own: Option<Body>,
    /// Each kind of guide that covers enough to count, by its share of the picture, the largest first.
    pub guides: Vec<Mark>,
    /// The share of the picture washed out to white, and what of that is on the foe, on the player,
    /// on guides and on the rest (the land, the air).
    pub white: f32,
    pub white_on: [f32; 4],
    pub white_bounds: [f32; 4],
    /// How wide the widest round patch of white on the floor is (centimetres), and where.
    pub patch_cm: f32,
    pub patch_at: [f32; 2],
    /// The share of the picture strongly coloured, by hue.
    pub hues: [f32; HUES],
    pub flats: Vec<Flat>,
    /// The share of the picture the interface lies over.
    pub interface: f32,
    /// The share of the picture under opaque bright panels of the interface, and the world's
    /// median luma.
    pub panels: f32,
    pub middle: u8,
    /// How far down the camera looks (degrees) and how wide (its vertical field of view, degrees).
    pub down: f32,
    pub wide: f32,
    /// Every body's silhouette, the camera's motion taken out.
    pub shapes: Vec<Shape>,
    /// The picture at [`SMALL`].
    pub small: Vec<[u8; 3]>,
    /// The ground by [`Grid`]: its colour where it shows bare, black where it does not.
    pub ground: Vec<[u8; 3]>,
}

/// The ground of a whole take, seen from above.
#[derive(Clone, Debug, Default)]
pub struct Grid {
    from: [f32; 2],
    pub width: usize,
    pub height: usize,
}

impl Grid {
    /// How much ground a cell is (square metres).
    pub const CELL_M2: f32 = CELL * CELL;

    /// Round everywhere the player stands in `pictures`.
    pub fn round(pictures: &[Picture]) -> Grid {
        let mut stands = pictures.iter().filter_map(|p| p.own().and_then(|(_, t)| t.at).filter(|_| p.ground.is_some()));
        let Some(first) = stands.next() else { return Grid::default() };
        let mut round = [first[0], first[2], first[0], first[2]];
        for at in stands {
            round = [round[0].min(at[0]), round[1].min(at[2]), round[2].max(at[0]), round[3].max(at[2])];
        }
        let cells = |from: f32, to: f32| (((to - from + 2.0 * NEAR) / CELL).ceil() as usize).min(512);
        Grid { from: [round[0] - NEAR, round[1] - NEAR], width: cells(round[0], round[2]), height: cells(round[1], round[3]) }
    }

    /// Where cell `i`'s middle is, `[x, z]`.
    pub fn at(&self, i: usize) -> [f32; 2] {
        let (x, z) = (i % self.width, i / self.width);
        [self.from[0] + (x as f32 + 0.5) * CELL, self.from[1] + (z as f32 + 0.5) * CELL]
    }

    /// The ground as `picture` shows it.
    fn seen(&self, picture: &Picture, view: &View, world: &World) -> Vec<[u8; 3]> {
        let (Some(ground), Some(own)) = (picture.ground, picture.own().and_then(|(_, t)| t.at)) else { return Vec::new() };
        let mut out = vec![[0; 3]; self.width * self.height];
        for (i, cell) in out.iter_mut().enumerate() {
            let [x, z] = self.at(i);
            if (x - own[0]).powi(2) + (z - own[2]).powi(2) > NEAR * NEAR {
                continue;
            }
            let Some([u, v]) = view.project([x, ground, z]) else { continue };
            let (px, py) = ((u * world.width as f32) as isize, (v * world.height as f32) as isize);
            if px < 1 || py < 1 || px + 1 >= world.width as isize || py + 1 >= world.height as isize {
                continue;
            }
            let (px, py) = (px as usize, py as usize);
            let mut sum = [0u32; 3];
            let bare = (py - 1..=py + 1).all(|y| {
                (px - 1..=px + 1).all(|x| {
                    let i = y * world.width + x;
                    for k in 0..3 {
                        sum[k] += u32::from(world.rgb[i][k]);
                    }
                    world.who[i] == NOBODY
                })
            });
            if bare {
                *cell = sum.map(|s| ((s / 9) as u8).max(1));
            }
        }
        out
    }
}

/// `picture` measured.
pub fn look(picture: &Picture, grid: &Grid, rules: &Rules) -> Result<Look, String> {
    let world = World::read(picture)?;
    let interface = Interface::read(picture)?;
    if interface.alpha.len() != world.len() {
        return Err(format!("{}: not the size of the world it is laid over", picture.ui.display()));
    }
    let aspect = world.width as f32 / world.height.max(1) as f32;
    let view = picture.camera.as_ref().map(|c| View::of(c, aspect));
    let (foe, own) = (picture.foe(), picture.own());
    let mut out = Look {
        foe: foe.map(|(k, t)| body(&world, &interface, k, t)),
        own: own.map(|(k, t)| body(&world, &interface, k, t)),
        ..Look::default()
    };
    let mut guides = vec![0usize; picture.things.len() + 1];
    let mut lumas = Vec::with_capacity(world.len());
    let (mut white, mut white_on, mut round) = (0, [0usize; 4], [usize::MAX, usize::MAX, 0, 0]);
    let mut hues = [0usize; HUES];
    let (foe, own) = (foe.map(|(k, _)| k as Who + 1), own.map(|(k, _)| k as Who + 1));
    for (i, (c, who)) in world.rgb.iter().zip(&world.who).enumerate() {
        let thing = (*who as usize).checked_sub(1).and_then(|k| picture.things.get(k));
        let guide = thing.is_some_and(Thing::is_guide);
        if guide {
            guides[*who as usize] += 1;
        }
        lumas.push(luma(*c));
        if c.iter().all(|v| *v >= rules.washed) {
            white += 1;
            let on = if *who == NOBODY {
                3
            } else if Some(*who) == foe {
                0
            } else if Some(*who) == own {
                1
            } else if guide {
                2
            } else {
                3
            };
            white_on[on] += 1;
            let (x, y) = (i % world.width, i / world.width);
            round = [round[0].min(x), round[1].min(y), round[2].max(x + 1), round[3].max(y + 1)];
        }
        // A colour the eye calls one: some light, and well off grey for how light it is.
        let (spread, most) = (chroma(*c), *c.iter().max().unwrap_or(&0));
        if most >= 40 && f32::from(spread) >= rules.coloured * f32::from(most) {
            hues[(hue(*c) / 360.0 * HUES as f32) as usize % HUES] += 1;
        }
    }
    out.white = world.share(white);
    out.white_on = white_on.map(|n| world.share(n));
    if white > 0 {
        let (w, h) = (world.width as f32, world.height as f32);
        out.white_bounds = [round[0] as f32 / w, round[1] as f32 / h, round[2] as f32 / w, round[3] as f32 / h];
    }
    out.hues = hues.map(|n| world.share(n));
    out.middle = at_share(&mut lumas, 0.5);
    out.guides = picture
        .things
        .iter()
        .enumerate()
        .filter(|(_, t)| t.is_guide())
        .filter(|(k, _)| world.share(guides[k + 1]) >= rules.guide_counts)
        .map(|(k, t)| Mark {
            name: t.name.clone(),
            share: world.share(guides[k + 1]),
            loud: loud(&world, k as Who + 1, t.bounds),
            bounds: t.bounds,
        })
        .collect();
    out.guides.sort_by(|a, b| b.share.total_cmp(&a.share));
    out.interface = world.share(interface.alpha.iter().filter(|a| **a >= 100).count());
    let panel = |i: &usize| interface.alpha[*i] >= 200 && luma(interface.rgb[*i]) >= 170;
    out.panels = world.share((0..world.len()).filter(panel).count());
    out.flats = flat::flats(&world, picture, rules);
    out.small = small(&world);
    if let Some(view) = view {
        out.down = view.down();
        out.wide = picture.camera.map_or(0.0, |c| c.fov_y.to_degrees());
        out.ground = grid.seen(picture, &view, &world);
        out.shapes = struck::shapes(picture, &world, &view);
        (out.patch_cm, out.patch_at) = patch(picture, &view, &world, rules);
    }
    Ok(out)
}

/// How far the guide `who` steps out of what is round it.
fn loud(world: &World, who: Who, bounds: [f32; 4]) -> f32 {
    let around = Mask::of(world, bounds, 12, |i| world.who[i] == NOBODY);
    let its = Mask::of(world, bounds, 12, |i| world.who[i] == who);
    let base: [u8; 3] = std::array::from_fn(|k| {
        let mut of: Vec<u8> = around.pixels(world).step_by(3).map(|i| world.rgb[i][k]).collect();
        at_share(&mut of, 0.5)
    });
    let step = |c: [u8; 3]| (0..3).map(|k| c[k].abs_diff(base[k])).max().unwrap_or(0);
    let mut steps: Vec<u8> = its.pixels(world).map(|i| step(world.rgb[i])).collect();
    // Its loudest two thousandths of the picture: some 100 pixels at full size.
    let loudest = world.len() as f32 * 0.0005 / steps.len().max(1) as f32;
    f32::from(at_share(&mut steps, 1.0 - loudest.min(0.5)))
}

/// The widest round patch of white on the floor no farther than whoever fights on it: how wide
/// (centimetres), and its middle in the picture.
fn patch(picture: &Picture, view: &View, world: &World, rules: &Rules) -> (f32, [f32; 2]) {
    let none = (0.0, [0.0; 2]);
    let Some(ground) = picture.ground.filter(|g| view.eye[1] > *g + 0.2) else { return none };
    let far = picture.things.iter().filter(|t| t.is_body() && (t.own || t.foe)).filter_map(|t| t.distance_m);
    let far = far.fold(0.0, f32::max) + 2.0;
    let (w, h) = (world.width, world.height);
    // How many pixels in from its edge each white pixel is, by thirds (a chamfer of 3 and 4).
    let mut depth: Vec<u32> = (0..world.len())
        .map(|i| if world.who[i] == NOBODY && world.rgb[i].iter().all(|c| *c >= rules.white) { u32::MAX / 2 } else { 0 })
        .collect();
    if depth.iter().all(|d| *d == 0) {
        return none;
    }
    let at = |depth: &[u32], x: isize, y: isize| {
        // Past the picture's edge there may be more of it: only what is seen counts.
        if x < 0 || y < 0 || x >= w as isize || y >= h as isize { 0 } else { depth[y as usize * w + x as usize] }
    };
    for back in [false, true] {
        let s = if back { 1isize } else { -1 };
        for n in 0..world.len() {
            let i = if back { world.len() - 1 - n } else { n };
            if depth[i] == 0 {
                continue;
            }
            let (x, y) = ((i % w) as isize, (i / w) as isize);
            let near = [(s, 0, 3), (0, s, 3), (s, s, 4), (-s, s, 4)];
            let least = near.into_iter().map(|(dx, dy, by)| at(&depth, x + dx, y + dy) + by).min().unwrap_or(0);
            depth[i] = depth[i].min(least);
        }
    }
    let tall = 2.0 * (picture.camera.map_or(1.0, |c| c.fov_y) * 0.5).tan();
    let mut best = none;
    for (i, d) in depth.iter().enumerate().filter(|(_, d)| **d >= 3) {
        let to = [((i % w) as f32 + 0.5) / w as f32, ((i / w) as f32 + 0.5) / h as f32];
        // Where its ray meets the floor, as far ahead of the eye.
        let way = view.toward(to);
        if way[1] > -0.02 {
            continue;
        }
        let along = (ground - view.eye[1]) / way[1];
        if along > far {
            continue;
        }
        let wide = 2.0 * (*d as f32 / 3.0) * tall * along / h as f32 * 100.0;
        if wide > best.0 {
            best = (wide, to);
        }
    }
    best
}

/// `world` at [`SMALL`]: one pixel of every so many, averaged with its neighbours.
fn small(world: &World) -> Vec<[u8; 3]> {
    let [w, h] = SMALL;
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let (y0, y1) = (y * world.height / h, ((y + 1) * world.height / h).max(y * world.height / h + 1));
        for x in 0..w {
            let (x0, x1) = (x * world.width / w, ((x + 1) * world.width / w).max(x * world.width / w + 1));
            let (mut sum, mut n) = ([0u32; 3], 0);
            for row in y0..y1.min(world.height) {
                for c in &world.rgb[row * world.width + x0..row * world.width + x1.min(world.width)] {
                    for k in 0..3 {
                        sum[k] += u32::from(c[k]);
                    }
                    n += 1;
                }
            }
            out.push(sum.map(|s| (s / n.max(1)) as u8));
        }
    }
    out
}

/// How `thing` (the picture's `index`th) looks in it.
fn body(world: &World, interface: &Interface, index: usize, thing: &Thing) -> Body {
    let (mask, bare) = Mask::body(world, index as Who + 1, thing.bounds);
    let mut lumas: Vec<u8> = Vec::new();
    let (mut pale, mut covered) = (0usize, 0usize);
    for i in mask.pixels(world) {
        let c = world.rgb[i];
        let l = luma(c);
        lumas.push(l);
        pale += usize::from(l >= 150 && chroma(c) <= 60);
        covered += usize::from(interface.alpha[i] >= 100);
    }
    let seen = lumas.len();
    let of = |n: usize| n as f32 / seen.max(1) as f32;
    let mut out = Body {
        entity: thing.entity,
        name: thing.name.clone(),
        share: world.share(seen).max(thing.share),
        bounds: thing.bounds,
        attacks: thing.attacks,
        at: thing.at,
        head: thing.head,
        // Its own pixels are all it shows with the guides taken off; the tags' picture has them
        // laid over it.
        guided: 1.0 - (world.share(bare) / thing.share.max(1e-6)).min(1.0),
        covered: of(covered),
        pale: of(pale),
        dark: at_share(&mut lumas, 0.1),
        middle: at_share(&mut lumas, 0.5),
        light: at_share(&mut lumas, 0.9),
        ..Body::default()
    };
    if let Some(Some([x, y])) = thing.head {
        // The interface over a disc round it, as large as its body makes a head.
        let reach = (0.12 * (thing.bounds[3] - thing.bounds[1]).max(0.08) * world.height as f32).max(5.0) as isize;
        let (cx, cy) = ((x * world.width as f32) as isize, (y * world.height as f32) as isize);
        let (mut under, mut all) = (0usize, 0usize);
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                let (px, py) = (cx + dx, cy + dy);
                if dx * dx + dy * dy > reach * reach || px < 0 || py < 0 || px >= world.width as isize || py >= world.height as isize {
                    continue;
                }
                all += 1;
                under += usize::from(interface.alpha[py as usize * world.width + px as usize] >= 100);
            }
        }
        out.head_covered = under as f32 / all.max(1) as f32;
    }
    let edge = (0..mask.width).filter(|x| mask.y == 0 && mask.on[*x]).count();
    out.cut = edge as f32 / ((thing.bounds[2] - thing.bounds[0]) * world.width as f32).max(1.0);
    (out.contrast, out.behind) = silhouette(world, &mask).unzip();
    out
}

/// Sums over a box of an image, any rectangle of it in one step.
struct Sums {
    width: usize,
    height: usize,
    sums: Vec<[u32; 2]>,
}

impl Sums {
    /// Of `value` where there is one, and how many there are.
    fn of(width: usize, height: usize, value: impl Fn(usize, usize) -> Option<u8>) -> Sums {
        let mut sums = vec![[0u32; 2]; (width + 1) * (height + 1)];
        for y in 0..height {
            let mut row = [0u32; 2];
            for x in 0..width {
                if let Some(v) = value(x, y) {
                    row = [row[0] + u32::from(v), row[1] + 1];
                }
                let above = sums[y * (width + 1) + x + 1];
                sums[(y + 1) * (width + 1) + x + 1] = [above[0] + row[0], above[1] + row[1]];
            }
        }
        Sums { width, height, sums }
    }

    /// The mean within `by` of (`x`, `y`), where at least `least` count.
    fn mean(&self, x: usize, y: usize, by: usize, least: u32) -> Option<f32> {
        let (x0, y0) = (x.saturating_sub(by), y.saturating_sub(by));
        let (x1, y1) = ((x + by + 1).min(self.width), (y + by + 1).min(self.height));
        let at = |x: usize, y: usize| self.sums[y * (self.width + 1) + x];
        let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
        let n = d[1] + a[1] - b[1] - c[1];
        (n >= least).then(|| (d[0] + a[0] - b[0] - c[0]) as f32 / n as f32)
    }
}

/// The median difference in luma across the silhouette of `mask`, and the median luma beside it:
/// where it stands before the land or the sky, never before a guide or another body.
fn silhouette(world: &World, mask: &Mask) -> Option<(f32, f32)> {
    let (inner, edge, beside) = (mask.within(2), mask.grown(1), mask.grown(BESIDE));
    let pixel = |x: usize, y: usize| (mask.y + y) * world.width + mask.x + x;
    let index = |x: usize, y: usize| y * mask.width + x;
    let light = |x: usize, y: usize| Some(luma(world.rgb[pixel(x, y)]));
    let inside = Sums::of(mask.width, mask.height, |x, y| mask.on[index(x, y)].then(|| light(x, y)).flatten());
    let outside = Sums::of(mask.width, mask.height, |x, y| {
        let i = index(x, y);
        (beside.on[i] && !edge.on[i] && world.who[pixel(x, y)] == NOBODY).then(|| light(x, y)).flatten()
    });
    let (mut differences, mut behind) = (Vec::new(), Vec::new());
    for y in 0..mask.height {
        for x in 0..mask.width {
            let i = index(x, y);
            if !mask.on[i] || inner.on[i] || (x + y) % 2 == 1 {
                continue;
            }
            if let (Some(a), Some(b)) = (inside.mean(x, y, BESIDE, 8), outside.mean(x, y, BESIDE, 8)) {
                differences.push((a - b).abs().round() as u8);
                behind.push(b.round() as u8);
            }
        }
    }
    (differences.len() >= 24).then(|| (f32::from(at_share(&mut differences, 0.5)), f32::from(at_share(&mut behind, 0.5))))
}
