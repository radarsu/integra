//! What a book of set pieces makes of a map (`--setpieces`): composed along the path of its course,
//! drawn over the map from above, stood in the view as named blocks of their size, and reported,
//! each piece with why it is there and each one left out with why it is not.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use integra_math::plane;
use integra_render::{Camera, MeshInstance, MeshVertex, Renderer, Shading};
use integra_setpieces::{Beat, Body, Book, Composition, Scene, Thing};
use integra_terrain::{Clearing, Grid, Land, Props, Terrain, preview};
use serde_json::{Value, json};

use super::{Batches, Generated, ms, round};
use crate::image::raster::{Image, Rect};
use crate::model::write_png;

/// How far a thing's name is written over it in a view from the ground, metres.
const NAMED: f32 = 60.0;
const INK: [u8; 4] = [16, 16, 20, 255];
const PAPER: [u8; 4] = [240, 240, 235, 255];
const TRODDEN: [u8; 4] = [255, 160, 60, 255];

/// A map's set pieces and what they were composed with.
#[derive(Debug)]
pub(crate) struct Composed {
    book: Book,
    pub what: Composition,
    road: Vec<[f32; 2]>,
    reserved: Vec<Clearing>,
}

/// Compose the book at `file` along the path of `generated`'s course, between the first and the
/// last of its landings, every landing kept clear as a game keeps its camps; then scatter the props
/// again round what stands there. `words`: what is said of the road ([`Scene::words`]).
pub(crate) fn compose(generated: &mut Generated, file: &Path, words: &[String]) -> Result<Composed, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let book = Book::from_json(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    let Terrain { land, props } = &mut generated.terrain;
    let course = land
        .course
        .as_ref()
        .ok_or("--setpieces: the recipe has no `shape.course`: there is no road to compose along")?;
    let line = course.path.as_ref().unwrap_or(&course.line);
    let path = land.recipe.shape.path.as_ref();
    let landings = path.map_or(&[][..], |p| &p.landings);
    let reserved: Vec<Clearing> = landings
        .iter()
        .map(|&[along, radius]| {
            let [x, z] = line.at(along).0;
            Clearing { x, z, radius }
        })
        .collect();
    let (first, last) = match landings {
        [] | [_] => (0.0, 1.0),
        _ => landings.iter().fold((1.0f32, 0.0f32), |(a, b), l| (a.min(l[0]), b.max(l[0]))),
    };
    let steps = (line.length() * (last - first) / 2.0).ceil().max(1.0) as usize;
    let road: Vec<[f32; 2]> =
        (0..=steps).map(|k| line.at(first + (last - first) * k as f32 / steps as f32).0).collect();
    // A road's shoulders are road too: nothing stands on them.
    let width = path.map_or(4.0, |p| p.width + p.shoulder);

    let growth = land.scatter(&reserved);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let scene = Scene { land, growth: &growth, road: &road, width, reserved: &reserved, words: &words };
    let start = Instant::now();
    let what = integra_setpieces::compose(&scene, &book, land.seed);
    generated.timings.push(("compose", ms(start.elapsed())));
    let start = Instant::now();
    let frame = land.frame();
    let mut kept = Grid::new(frame.nx, frame.nz, false);
    what.mark(frame, &mut kept);
    *props = land.scatter_avoiding(&reserved, &kept);
    generated.timings.push(("scatter round it", ms(start.elapsed())));
    Ok(Composed { book, what, road, reserved })
}

/// The colour a beat is marked in, sRGB.
fn ink(beat: Beat) -> [u8; 4] {
    match beat {
        Beat::Landmark => [255, 84, 64, 255],
        Beat::Wayside => [255, 214, 64, 255],
        Beat::Hidden => [206, 130, 255, 255],
        Beat::Natural => [96, 232, 140, 255],
    }
}

impl Composed {
    fn body(&self, thing: &Thing) -> &Body {
        &self.book.things[&thing.name]
    }

    pub fn report(&self) -> Value {
        let what = &self.what;
        let mut things = vec![BTreeMap::<&str, u32>::new(); what.places.len()];
        for t in &what.things {
            *things[t.place].entry(&t.name).or_default() += 1;
        }
        let near = |v: f32| round(v as f64, 1);
        json!({
            "book": { "pieces": self.book.pieces.len(), "tales": self.book.tales.len() },
            "tale": what.tale,
            "untold": what.untold,
            "road_m": near(self.road.windows(2).map(|w| plane::distance(w[0], w[1])).sum()),
            "landmark_in_sight": round(what.called as f64, 2),
            "things": what.things.len(),
            "places": what.places.iter().zip(&things).enumerate().map(|(k, (p, things))| json!({
                "piece": p.piece,
                "beat": p.beat.name(),
                "at": p.at.map(near),
                "faces": round(p.turn as f64 * 360.0, 0),
                "along": near(p.along),
                "off": near(p.off),
                "score": round(p.score as f64, 2),
                "why": p.why.iter().map(ToString::to_string).collect::<Vec<_>>(),
                "things": things,
                "trail": what.trails.iter().find(|t| t.place == k).map(|t| t.way.clone()),
            })).collect::<Vec<_>>(),
            "left_out": what.missed.iter().map(|m| json!({
                "piece": m.piece, "beat": m.beat.name(), "why": m.why.to_string(),
            })).collect::<Vec<_>>(),
        })
    }

    /// Draw the map from above at `px_per_m` with the road, what is reserved, every piece (its
    /// ground ringed in its beat's colour, numbered in the order of the road and named), its things
    /// (each its size, a line to its front) and its trail. Returns the picture's size.
    pub fn write_map(&self, land: &Land, props: &Props, px_per_m: f32, out: &Path) -> Result<(u32, u32), String> {
        let px = px_per_m.clamp(0.5, 8.0);
        let map = preview::top_down(land, Some(props), &[], px, 5.0);
        let mut image = Image { width: map.width, height: map.height, pixels: map.pixels };
        let [x0, z0, ..] = land.frame().bounds();
        let at = |[x, z]: [f32; 2]| [(x - x0) * px, (z - z0) * px];
        let what = &self.what;
        for &[x, z, r] in &what.clear {
            disc(&mut image, at([x, z]), r * px, [235, 225, 200, 40]);
        }
        for w in self.road.windows(2) {
            stroke(&mut image, at(w[0]), at(w[1]), 0.5 * px, [255, 250, 225, 90]);
        }
        for c in &self.reserved {
            ring(&mut image, at([c.x, c.z]), c.radius * px, 1.0, PAPER);
        }
        for t in &what.trails {
            for w in t.through.windows(2) {
                stroke(&mut image, at(w[0]), at(w[1]), t.width * 0.5 * px, TRODDEN);
            }
        }
        for t in &what.things {
            let (body, f) = (self.body(t), t.front());
            let [hw, hd] = [body.size[0], body.size[2]].map(|v| (v * t.scale * 0.5 * px).max(1.0));
            let ([x, y], side) = (at([t.at[0], t.at[2]]), [f[1], -f[0]]);
            // A line for every pixel of its depth, light where it faces.
            let rows = (hd * 2.0).ceil() as i32;
            for k in 0..=rows {
                let v = (k as f32 / rows as f32 * 2.0 - 1.0) * hd;
                let end = |u: f32| [x + side[0] * u + f[0] * v, y + side[1] * u + f[1] * v];
                let colour = if k * 4 > rows * 3 { PAPER } else { ink(what.places[t.place].beat).map(|c| c / 2) };
                stroke(&mut image, end(-hw), end(hw), 0.7, [colour[0], colour[1], colour[2], 255]);
            }
        }
        for p in &what.places {
            ring(&mut image, at([p.at[0], p.at[2]]), p.radius * px, 0.6 * px.max(1.0), ink(p.beat));
        }
        let mut taken = Vec::new();
        for (k, p) in what.places.iter().enumerate() {
            let ([x, y], out) = (at([p.at[0], p.at[2]]), (p.radius + 1.0) * px);
            let scale = if px >= 3.0 { 2 } else { 1 };
            let text = format!("{k} {}", p.piece);
            let wide = written(&text, scale)[0] as f32;
            // To its right, or its left where the picture ends.
            let beside = if x + out + wide < image.width as f32 { x + out } else { x - out - wide };
            label(&mut image, &text, [beside, y], false, scale, ink(p.beat), &mut taken);
        }
        write_png(out, image.width, image.height, &image.pixels)?;
        Ok((image.width, image.height))
    }

    /// Whether a trail is trodden at `p`: nothing grows on it.
    pub fn trodden(&self, p: [f32; 2]) -> bool {
        self.what
            .trails
            .iter()
            .any(|t| t.through.windows(2).any(|w| plane::segment_distance(p, w[0], w[1]) < t.width * 0.5))
    }

    /// Every thing as a block of its size in its beat's colour, its front pale, and every trail as
    /// a strip on the ground.
    pub fn blocks(&self, land: &Land, renderer: &mut Renderer) -> Batches {
        let what = &self.what;
        let mut kinds: BTreeMap<&str, Vec<MeshInstance>> = BTreeMap::new();
        for t in &what.things {
            let ([sin, cos], s) = (t.front(), t.scale);
            let [r, g, b, _] = ink(what.places[t.place].beat).map(|c| (c as f32 / 255.0).powf(2.2));
            kinds.entry(&t.name).or_default().push(MeshInstance {
                transform: [
                    [cos * s, 0.0, -sin * s, 0.0],
                    [0.0, s, 0.0, 0.0],
                    [sin * s, 0.0, cos * s, 0.0],
                    [t.at[0], t.at[1], t.at[2], 1.0],
                ],
                color: [r, g, b, 0.1],
            });
        }
        let mut batches = Batches::new();
        for (name, instances) in kinds {
            let body = &self.book.things[name];
            let ([w, h, d], mut mesh) = (body.size, (Vec::new(), Vec::new()));
            if body.spans {
                // What spans the road is two posts and what lies across them.
                let post = (w * 0.08).max(0.2);
                for x in [post - w * 0.5, w * 0.5 - post] {
                    block(&mut mesh, [x - post, 0.0, -d * 0.5], [x + post, h, d * 0.5]);
                }
                block(&mut mesh, [-w * 0.5, h * 0.85, -d * 0.5], [w * 0.5, h, d * 0.5]);
            } else {
                block(&mut mesh, [-w * 0.5, 0.0, -d * 0.5], [w * 0.5, h, d * 0.5]);
            }
            batches.push((renderer.upload_mesh(&mesh.0, &mesh.1, Shading::Plain), instances));
        }
        for t in &what.trails {
            let (vertices, indices) = strip(land, &t.through, t.width);
            let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
            let instance = MeshInstance { transform: identity, color: [1.0, 1.0, 1.0, 0.0] };
            batches.push((renderer.upload_mesh(&vertices, &indices, Shading::Plain), vec![instance]));
        }
        batches
    }

    /// Write every piece's name over it on a view drawn from `camera`, and, seen from the ground,
    /// the name of each thing near by; nothing behind the land.
    pub fn name(&self, land: &Land, camera: &Camera, ground_view: bool, size: (u32, u32), pixels: Vec<u8>) -> Vec<u8> {
        let mut image = Image { width: size.0, height: size.1, pixels };
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let what = &self.what;
        let mut names: Vec<Name> = Vec::new();
        let mut add = |top: [f32; 3], text: String, colour: [u8; 4], scale: u32, reach: f32| {
            let Some(([u, v], depth)) = camera.project(top, aspect) else { return };
            let on = (0.0..1.0).contains(&u) && (0.0..1.0).contains(&v);
            if on && depth < reach && (!ground_view || in_sight(land, camera.eye, top)) {
                let at = [u * size.0 as f32, v * size.1 as f32];
                names.push(Name { depth, at, text, colour, scale });
            }
        };
        for (k, p) in what.places.iter().enumerate() {
            let tops = what.things.iter().filter(|t| t.place == k).map(|t| t.at[1] + self.body(t).size[1] * t.scale);
            let top = tops.fold(p.at[1], f32::max) + 1.0;
            add([p.at[0], top, p.at[2]], format!("{k} {}", p.piece), ink(p.beat), 2, f32::MAX);
        }
        if ground_view {
            for t in &what.things {
                let top = t.at[1] + self.body(t).size[1] * t.scale;
                add([t.at[0], top, t.at[2]], t.name.clone(), PAPER, 1, NAMED);
            }
        }
        names.sort_by(|a, b| a.depth.total_cmp(&b.depth));
        let mut taken = Vec::new();
        for Name { at, text, colour, scale, .. } in names {
            label(&mut image, &text, at, true, scale, colour, &mut taken);
        }
        image.pixels
    }
}

/// What is written over something in a view.
struct Name {
    /// How far off it is, metres, and where on the picture.
    depth: f32,
    at: [f32; 2],
    text: String,
    colour: [u8; 4],
    scale: u32,
}

/// Whether the land leaves `to` in sight from `eye`.
fn in_sight(land: &Land, eye: [f32; 3], to: [f32; 3]) -> bool {
    let steps = (plane::distance([eye[0], eye[2]], [to[0], to[2]]) / 2.0).ceil().max(1.0);
    (1..steps as u32).all(|k| {
        let [x, y, z] = [0, 1, 2].map(|a| eye[a] + (to[a] - eye[a]) * k as f32 / steps);
        land.ground.height_at(x, z) < y
    })
}

/// A box from `low` to `high`, its front (+Z) pale.
fn block((vertices, indices): &mut (Vec<MeshVertex>, Vec<u32>), low: [f32; 3], high: [f32; 3]) {
    let half = [0, 1, 2].map(|a| (high[a] - low[a]) * 0.5);
    let middle = [0, 1, 2].map(|a| (high[a] + low[a]) * 0.5);
    for axis in 0..3 {
        for sign in [-1.0f32, 1.0] {
            // Two ways along the face that turn anticlockwise seen from outside it.
            let (u, v) = if sign > 0.0 { ((axis + 1) % 3, (axis + 2) % 3) } else { ((axis + 2) % 3, (axis + 1) % 3) };
            let mut normal = [0.0; 3];
            normal[axis] = sign;
            let color = if axis == 2 && sign > 0.0 { [2.2; 3] } else { [0.8; 3] };
            let first = vertices.len() as u32;
            for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let mut position = middle;
                position[axis] += sign * half[axis];
                position[u] += a * half[u];
                position[v] += b * half[v];
                vertices.push(MeshVertex { position, normal, color, occlusion: 1.0, sway: 0.0, params: [0.0; 3] });
            }
            indices.extend([0, 1, 2, 0, 2, 3].map(|k| first + k));
        }
    }
}

/// A strip `width` metres wide on the ground along `line`.
fn strip(land: &Land, line: &[[f32; 2]], width: f32) -> (Vec<MeshVertex>, Vec<u32>) {
    let mut points: Vec<[f32; 2]> = Vec::new();
    for w in line.windows(2) {
        let n = plane::distance(w[0], w[1]).ceil().max(1.0);
        points.extend((0..n as u32).map(|k| [0, 1].map(|a| w[0][a] + (w[1][a] - w[0][a]) * k as f32 / n)));
    }
    points.extend(line.last());
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for (k, p) in points.iter().enumerate() {
        let (a, b) = (points[k.saturating_sub(1)], points[(k + 1).min(points.len() - 1)]);
        let l = plane::distance(a, b).max(1e-3);
        let side = [(b[1] - a[1]) / l * width * 0.5, -(b[0] - a[0]) / l * width * 0.5];
        for s in [-1.0, 1.0] {
            let (x, z) = (p[0] + side[0] * s, p[1] + side[1] * s);
            vertices.push(MeshVertex {
                position: [x, land.ground.height_at(x, z) + 0.2, z],
                normal: [0.0, 1.0, 0.0],
                color: [0.75, 0.32, 0.08],
                occlusion: 1.0,
                sway: 0.0,
                params: [0.0; 3],
            });
        }
        if k > 0 {
            let i = 2 * k as u32;
            indices.extend([i - 2, i, i - 1, i - 1, i, i + 1]);
        }
    }
    (vertices, indices)
}

// ---- on a picture ---------------------------------------------------------------------------

/// Lay `rgba` over a pixel by its alpha.
fn dab(image: &mut Image, x: i32, y: i32, rgba: [u8; 4]) {
    if x >= 0 && y >= 0 && (x as u32) < image.width && (y as u32) < image.height {
        let under = image.get(x as u32, y as u32);
        let share = rgba[3] as u32;
        let mixed = [0, 1, 2].map(|k| ((under[k] as u32 * (255 - share) + rgba[k] as u32 * share) / 255) as u8);
        image.put(x as u32, y as u32, [mixed[0], mixed[1], mixed[2], 255]);
    }
}

/// Every pixel within `reach` of the box round `points`, each once.
fn within(points: &[[f32; 2]], reach: f32, mut f: impl FnMut(i32, i32, [f32; 2])) {
    let edge = |a: usize, low: bool| {
        let all = points.iter().map(|p| p[a]);
        if low {
            (all.fold(f32::MAX, f32::min) - reach).floor() as i32
        } else {
            (all.fold(f32::MIN, f32::max) + reach).ceil() as i32
        }
    };
    for y in edge(1, true)..=edge(1, false) {
        for x in edge(0, true)..=edge(0, false) {
            f(x, y, [x as f32 + 0.5, y as f32 + 0.5]);
        }
    }
}

fn disc(image: &mut Image, at: [f32; 2], r: f32, rgba: [u8; 4]) {
    within(&[at], r, |x, y, p| {
        if plane::distance(p, at) <= r {
            dab(image, x, y, rgba);
        }
    });
}

fn stroke(image: &mut Image, a: [f32; 2], b: [f32; 2], half: f32, rgba: [u8; 4]) {
    within(&[a, b], half, |x, y, p| {
        if plane::segment_distance(p, a, b) <= half {
            dab(image, x, y, rgba);
        }
    });
}

/// A circle, dark at both its sides so it shows on any ground.
fn ring(image: &mut Image, at: [f32; 2], r: f32, half: f32, rgba: [u8; 4]) {
    within(&[at], r + half + 1.0, |x, y, p| {
        let off = (plane::distance(p, at) - r).abs();
        if off <= half {
            dab(image, x, y, rgba);
        } else if off <= half + 1.0 {
            dab(image, x, y, [INK[0], INK[1], INK[2], 150]);
        }
    });
}

/// The width and height of `text` and the ground it is written on, pixels.
fn written(text: &str, scale: u32) -> [u32; 2] {
    [text.len() as u32 * 6 * scale + 4, 8 * scale + 3]
}

/// Write `text` at `at` on a dark ground (`over`: above it and centred, else beside it), moved up
/// until it lies on nothing `taken`, with a line back to its place.
fn label(image: &mut Image, text: &str, at: [f32; 2], over: bool, scale: u32, rgba: [u8; 4], taken: &mut Vec<Rect>) {
    let [w, h] = written(text, scale);
    let left = if over { at[0] - w as f32 * 0.5 } else { at[0] };
    let x = (left.max(0.0) as u32).min(image.width.saturating_sub(w));
    let mut y = ((at[1] - h as f32 * if over { 1.5 } else { 0.5 }).max(0.0) as u32).min(image.height.saturating_sub(h));
    while let Some(under) = taken.iter().find(|r| r[0] < x + w && x < r[0] + r[2] && r[1] < y + h && y < r[1] + r[3]) {
        if under[1] < h + 1 {
            return;
        }
        y = under[1] - h - 1;
    }
    let foot = [if over { at[0] } else { x as f32 }, (y + h) as f32];
    if plane::distance(foot, at) > h as f32 {
        stroke(image, foot, at, 0.6, rgba);
    }
    for py in y..y + h {
        for px in x..x + w {
            dab(image, px as i32, py as i32, [INK[0], INK[1], INK[2], 190]);
        }
    }
    image.text(x + 2, y + 2, text, scale, rgba);
    taken.push([x, y, w, h]);
}

#[cfg(test)]
mod tests {
    use integra_math::vec::{cross, dot, sub};

    use super::*;

    #[test]
    fn a_blocks_faces_are_seen_from_outside_it() {
        let mut mesh = (Vec::new(), Vec::new());
        block(&mut mesh, [-1.0, 0.0, -2.0], [1.0, 3.0, 2.0]);
        let (vertices, indices) = mesh;
        assert_eq!((vertices.len(), indices.len()), (24, 36));
        for t in indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| vertices[i as usize]);
            let turned = cross(sub(b.position, a.position), sub(c.position, a.position));
            assert!(dot(turned, a.normal) > 0.0, "{t:?}");
            // Out of the box, not into it.
            assert!(dot(sub(a.position, [0.0, 1.5, 0.0]), a.normal) > 0.0, "{t:?}");
        }
    }

    #[test]
    fn a_trails_strip_is_seen_from_above() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("../setpieces/tests");
        let mut generated = super::super::generate(&here.join("valley.json"), 3, None).unwrap();
        let composed = compose(&mut generated, &here.join("book.json"), &[]).unwrap();
        assert!(!composed.what.trails.is_empty());
        for t in &composed.what.trails {
            let (vertices, indices) = strip(&generated.terrain.land, &t.through, t.width);
            for t in indices.as_chunks::<3>().0 {
                let [a, b, c] = t.map(|i| vertices[i as usize].position);
                assert!(cross(sub(b, a), sub(c, a))[1] > 0.0, "{t:?}");
            }
        }
    }

    #[test]
    fn a_label_moves_up_off_the_others_and_stays_on_the_picture() {
        let mut image = Image::new(200, 60, INK);
        let mut taken = Vec::new();
        for _ in 0..8 {
            label(&mut image, "graves", [190.0, 55.0], true, 1, PAPER, &mut taken);
        }
        assert!(taken.len() >= 3 && taken.len() < 8, "{taken:?}");
        for (k, a) in taken.iter().enumerate() {
            assert!(a[0] + a[2] <= 200 && a[1] + a[3] <= 60);
            assert!(taken[..k].iter().all(|b| a[1] + a[3] <= b[1] || b[1] + b[3] <= a[1]), "{taken:?}");
        }
    }

    /// The engine's own book on its own valley: a report that says where everything is and why, and
    /// a picture of it.
    #[test]
    fn a_composed_map_is_reported_and_drawn() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("../setpieces/tests");
        let mut generated = super::super::generate(&here.join("valley.json"), 3, None).unwrap();
        let bare = generated.terrain.props.items.len();
        let composed = compose(&mut generated, &here.join("book.json"), &[]).unwrap();
        let report = composed.report();
        let places = report["places"].as_array().unwrap();
        assert!(places.len() > 4);
        for p in places {
            assert!(!p["why"].as_array().unwrap().is_empty() && !p["things"].as_object().unwrap().is_empty(), "{p}");
        }
        assert!(report["left_out"].as_array().unwrap().iter().all(|m| m["why"].is_string()));
        let Terrain { land, props } = &generated.terrain;
        assert!(props.items.len() < bare, "nothing was cleared");
        let out = std::env::temp_dir().join(format!("integra-setpieces-{}.png", std::process::id()));
        let size = composed.write_map(land, props, 1.0, &out).unwrap();
        let drawn = Image::load(&out).unwrap();
        std::fs::remove_file(&out).unwrap();
        assert_eq!((drawn.width, drawn.height), size);
    }

    #[test]
    fn a_map_without_a_road_is_refused() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("../setpieces/tests");
        let mut generated = super::super::generate(&here.join("valley.json"), 1, None).unwrap();
        generated.terrain.land.course = None;
        let why = compose(&mut generated, &here.join("book.json"), &[]).unwrap_err();
        assert!(why.contains("no `shape.course`"), "{why}");
    }
}
