//! A take as a replay with its layers writes it (`docs/architecture/client-records.md`): a line of
//! `frames.jsonl` per picture with the four pictures it names, and the client's flight log for what
//! happened between them.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer};

use crate::pixels::View;
use crate::rules::Rules;

/// Pictures farther apart than this (seconds) are not one take: a mark drawn on its own is left out.
const APART: f64 = 1.0;

/// The camera as a picture was drawn with it.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Camera {
    pub eye: [f32; 3],
    pub target: [f32; 3],
    #[serde(default = "sixty")]
    pub fov_y: f32,
}

fn sixty() -> f32 {
    60f32.to_radians()
}

/// Whose drawn body a thing's trunk is in, and how far the shortest way out is.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Inside {
    pub entity: u64,
    pub depth_m: f32,
}

/// One entry of `visible`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Thing {
    pub kind: String,
    #[serde(default)]
    pub entity: Option<u64>,
    pub name: String,
    #[serde(default)]
    pub own: bool,
    /// Pixels that show it, and their share of the picture (0..1).
    pub pixels: u32,
    pub share: f32,
    /// The box round them, fractions of the picture (x0, y0, x1, y1; y down).
    pub bounds: [f32; 4],
    #[serde(default)]
    pub distance_m: Option<f32>,
    #[serde(default)]
    pub at: Option<[f32; 3]>,
    #[serde(default)]
    pub colour: Option<[u8; 3]>,
    #[serde(default)]
    pub foe: bool,
    #[serde(default)]
    pub attacks: bool,
    #[serde(default)]
    pub inside: Option<Inside>,
    /// Where its head is in the picture; `Some(None)`: behind the eye; `None`: not known.
    #[serde(default, deserialize_with = "said")]
    pub head: Option<Option<[f32; 2]>>,
}

fn said<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Option<[f32; 2]>>, D::Error> {
    Option::deserialize(from).map(Some)
}

impl Thing {
    pub fn is_guide(&self) -> bool {
        self.kind == "guide"
    }

    pub fn is_body(&self) -> bool {
        self.kind == "figure" || self.kind == "monster"
    }
}

#[derive(Clone, Debug, Deserialize)]
struct Layers {
    full: PathBuf,
    world: PathBuf,
    ui: PathBuf,
    tags: PathBuf,
}

#[derive(Deserialize)]
struct Line {
    frame: u64,
    t_ms: f64,
    #[serde(default)]
    camera: Option<Camera>,
    size: [u32; 2],
    #[serde(default)]
    lock: Option<u64>,
    #[serde(default)]
    ground: Option<f32>,
    visible: Vec<Thing>,
    layers: Layers,
}

/// One picture of the take.
#[derive(Clone, Debug)]
pub struct Picture {
    pub frame: u64,
    /// Seconds from the take's first picture.
    pub at: f32,
    pub camera: Option<Camera>,
    /// Its width and height, pixels.
    pub size: [u32; 2],
    /// Whom the game holds the camera onto, if anyone.
    pub lock: Option<u64>,
    /// How high the ground under the player is.
    pub ground: Option<f32>,
    pub things: Vec<Thing>,
    pub full: PathBuf,
    pub world: PathBuf,
    pub ui: PathBuf,
    pub tags: PathBuf,
}

impl Picture {
    /// The foe that counts here: the one held in view, else the largest shown.
    pub fn foe(&self) -> Option<(usize, &Thing)> {
        let foes = || self.things.iter().enumerate().filter(|(_, t)| t.foe && !t.own);
        foes().find(|(_, t)| t.entity.is_some() && t.entity == self.lock).or_else(|| foes().max_by_key(|(_, t)| t.pixels))
    }

    pub fn own(&self) -> Option<(usize, &Thing)> {
        self.things.iter().enumerate().find(|(_, t)| t.own)
    }

    /// Where its pixels look.
    pub fn view(&self) -> Option<View> {
        Some(View::of(self.camera.as_ref()?, self.size[0] as f32 / self.size[1].max(1) as f32))
    }
}

/// A blow that landed.
#[derive(Clone, Debug, PartialEq)]
pub struct Impact {
    pub frame: u64,
    pub at: f32,
    pub struck: u64,
    /// Whether the player whose take it is struck it.
    pub yours: bool,
    pub heavy: bool,
    /// Whether it felled whom it struck.
    pub felled: bool,
}

/// One frame the client ran, as its flight log has it.
#[derive(Clone, Debug)]
pub struct Frame {
    pub frame: u64,
    pub at: f32,
    /// Milliseconds since the frame before it.
    pub gap_ms: f32,
    /// What its own work took, part by part.
    pub laps: BTreeMap<String, f32>,
    pub camera: Option<Camera>,
    /// Where everyone was drawn.
    pub bodies: Vec<(u64, [f32; 3])>,
}

/// A take: its pictures in order, the frames the client ran meanwhile and the blows that landed.
#[derive(Clone, Debug, Default)]
pub struct Take {
    pub pictures: Vec<Picture>,
    pub frames: Vec<Frame>,
    pub impacts: Vec<Impact>,
    /// Whether a flight log was there to read.
    pub flown: bool,
    /// Whether the listing itself says who the foe is and who stands inside whom; else that is
    /// reckoned from the flight log and from how large they show.
    pub told: bool,
}

/// Someone as the flight log has them: you, another player or a monster.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Drawn {
    entity: Option<u64>,
    drawn: Option<[f32; 3]>,
    /// A monster's head, where the log says it.
    head: Option<[f32; 3]>,
    /// Whom it hunts, what it does and which part of it.
    target: Option<u64>,
    action: u32,
    phase: u32,
}

#[derive(Deserialize)]
struct Event {
    kind: String,
    #[serde(default)]
    struck: Option<u64>,
    #[serde(default)]
    you: Option<String>,
    #[serde(default)]
    heavy: bool,
    #[serde(default)]
    felled: bool,
}

#[derive(Deserialize)]
struct Flown {
    #[serde(default)]
    frame: Option<u64>,
    #[serde(default)]
    t_ms: f64,
    #[serde(default)]
    dt_ms: Option<f32>,
    #[serde(default)]
    ms: BTreeMap<String, f32>,
    #[serde(default)]
    camera: Option<Camera>,
    #[serde(default)]
    own: Option<Drawn>,
    #[serde(default)]
    others: Vec<Drawn>,
    #[serde(default)]
    monsters: Vec<Drawn>,
    #[serde(default)]
    events: Vec<Event>,
}

fn lines(path: &Path) -> Result<impl Iterator<Item = Result<String, String>>, String> {
    let said = path.display().to_string();
    let file = File::open(path).map_err(|e| format!("{said}: {e}"))?;
    Ok(BufReader::new(file).lines().map(move |line| line.map_err(|e| format!("{said}: {e}"))))
}

/// The `frames.jsonl` `input` names: itself, or the one in a folder.
fn listing(input: &Path) -> PathBuf {
    if input.is_dir() { input.join("frames.jsonl") } else { input.to_path_buf() }
}

impl Take {
    /// The take drawn in `inputs`, in any order: each a folder a replay wrote (its `frames.jsonl`,
    /// the pictures beside it) or such a listing itself. `flight` is the client's flight log; none:
    /// the `client.flight.jsonl` beside the listings, where there is one. What the listing leaves
    /// out (who the foe is, whether it attacks, where its head is) the flight log says, by `rules`.
    pub fn read(inputs: &[PathBuf], flight: Option<&Path>, rules: &Rules) -> Result<Take, String> {
        let mut pictures: BTreeMap<u64, (f64, Picture)> = BTreeMap::new();
        let mut flights: Vec<PathBuf> = flight.map(Path::to_path_buf).into_iter().collect();
        for input in inputs {
            let path = listing(input);
            let whole = std::path::absolute(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let folder = whole.parent().unwrap_or(Path::new("/")).to_path_buf();
            for (n, line) in lines(&path)?.enumerate() {
                let line = line?;
                let line: Line =
                    serde_json::from_str(&line).map_err(|e| format!("{}:{}: {e}", path.display(), n + 1))?;
                let mut things = line.visible;
                for thing in &mut things {
                    thing.colour = thing.colour.or_else(|| Some(painted(thing)));
                }
                let picture = Picture {
                    frame: line.frame,
                    at: 0.0,
                    camera: line.camera,
                    size: line.size,
                    lock: line.lock,
                    ground: line.ground,
                    things,
                    full: folder.join(line.layers.full),
                    world: folder.join(line.layers.world),
                    ui: folder.join(line.layers.ui),
                    tags: folder.join(line.layers.tags),
                };
                pictures.insert(line.frame, (line.t_ms, picture));
            }
            let beside = folder.join("client.flight.jsonl");
            if flight.is_none() && beside.is_file() {
                flights.push(beside);
            }
        }
        let pictures = longest(pictures.into_values().collect());
        let Some(start) = pictures.first().map(|(t, _)| *t) else { return Err("no picture to review".into()) };
        let since = |t_ms: f64| ((t_ms - start) / 1000.0) as f32;
        let pictures: Vec<Picture> = pictures.into_iter().map(|(t, p)| Picture { at: since(t), ..p }).collect();
        let (first, last) = (pictures[0].frame, pictures[pictures.len() - 1].frame);
        let told = pictures.iter().any(|p| p.lock.is_some() || p.things.iter().any(|t| t.foe));
        let mut take = Take { pictures, flown: !flights.is_empty(), told, ..Take::default() };
        let mut frames: BTreeMap<u64, Frame> = BTreeMap::new();
        let mut flown: Vec<Flown> = Vec::new();
        for path in &flights {
            for (n, line) in lines(path)?.enumerate() {
                flown.push(serde_json::from_str(&line?).map_err(|e| format!("{}:{}: {e}", path.display(), n + 1))?);
            }
        }
        // The two are not written by one clock: the frames both have say how far apart they are.
        let apart = flown.iter().find_map(|l| {
            let i = take.pictures.binary_search_by_key(&l.frame?, |p| p.frame).ok()?;
            Some(take.pictures[i].at - (l.t_ms / 1000.0) as f32)
        });
        for line in flown {
            let Some(frame) = line.frame.filter(|f| (first..=last).contains(f)) else { continue };
            if frames.contains_key(&frame) {
                continue;
            }
            if let Ok(i) = take.pictures.binary_search_by_key(&frame, |p| p.frame) {
                fill(&mut take.pictures[i], &line, rules);
            }
            let at = (line.t_ms / 1000.0) as f32 + apart.unwrap_or(0.0);
            take.impacts.extend(line.events.iter().filter(|e| e.kind == "impact").filter_map(|e| {
                let yours = e.you.as_deref() == Some("striker");
                Some(Impact { frame, at, struck: e.struck?, yours, heavy: e.heavy, felled: e.felled })
            }));
            let drawn = line.own.iter().chain(&line.others).chain(&line.monsters);
            let bodies = drawn.filter_map(|d| Some((d.entity?, d.drawn?))).collect();
            let gap_ms = line.dt_ms.unwrap_or(0.0);
            frames.insert(frame, Frame { frame, at, gap_ms, laps: line.ms, camera: line.camera, bodies });
        }
        take.frames = frames.into_values().collect();
        take.impacts.sort_by_key(|i| i.frame);
        take.stand(rules);
        Ok(take)
    }

    /// The ground under the player, where no picture says it: under their feet at the lowest they are
    /// about then (a jump leaves it and comes back).
    fn stand(&mut self, rules: &Rules) {
        if self.pictures.iter().any(|p| p.ground.is_some()) {
            return;
        }
        let feet: Vec<(f32, Option<f32>)> = self
            .pictures
            .iter()
            .map(|p| (p.at, p.own().and_then(|(_, t)| t.at).map(|at| at[1] - rules.stands)))
            .collect();
        for picture in &mut self.pictures {
            let near = feet.iter().filter(|(at, _)| (at - picture.at).abs() <= 0.8);
            picture.ground = near.filter_map(|(_, y)| *y).min_by(f32::total_cmp);
        }
    }

    /// Seconds from the first picture to the last.
    pub fn seconds(&self) -> f32 {
        self.pictures.last().map_or(0.0, |p| p.at)
    }

    /// Seconds from one picture to the next, as most are.
    pub fn step(&self) -> f32 {
        let mut steps: Vec<f32> = self.pictures.windows(2).map(|w| w[1].at - w[0].at).collect();
        steps.sort_by(f32::total_cmp);
        steps.get(steps.len() / 2).copied().unwrap_or(1.0 / 15.0)
    }
}

/// The longest run of pictures none of which is [`APART`] from the next: what was drawn as a take,
/// without the pictures of a mark here and there.
fn longest(pictures: Vec<(f64, Picture)>) -> Vec<(f64, Picture)> {
    let mut runs: Vec<Vec<(f64, Picture)>> = Vec::new();
    for picture in pictures {
        match runs.last_mut() {
            Some(run) if run.last().is_some_and(|(t, _)| picture.0 - t <= APART * 1000.0) => run.push(picture),
            _ => runs.push(vec![picture]),
        }
    }
    runs.into_iter().max_by_key(Vec::len).unwrap_or_default()
}

/// What `picture`'s own line leaves out and the flight log's says: where everyone stands, who hunts
/// the player and attacks, where their heads are, whom the camera is held onto.
fn fill(picture: &mut Picture, line: &Flown, rules: &Rules) {
    let own = picture.own().and_then(|(_, t)| t.entity).or(line.own.as_ref().and_then(|o| o.entity));
    let said = picture.things.iter().any(|t| t.foe);
    let view = picture.view();
    let mut hunter = None;
    for who in line.own.iter().chain(&line.others).chain(&line.monsters).filter(|w| w.entity.is_some()) {
        let hunts = who.target.is_some() && who.target == own;
        if hunts {
            hunter = hunter.or(who.entity);
        }
        let Some(thing) = picture.things.iter_mut().find(|t| t.is_body() && t.entity == who.entity) else { continue };
        thing.at = thing.at.or(who.drawn);
        if thing.head.is_none()
            && let (Some(head), Some(view)) = (who.head, &view)
        {
            thing.head = Some(view.project(head));
        }
        if !said && hunts {
            thing.foe = true;
            let [first, last] = rules.attack_actions;
            thing.attacks = (first..=last).contains(&who.action) && rules.attack_phases.contains(&who.phase);
        }
    }
    let marked = |name: &String| picture.things.iter().any(|t| t.is_guide() && t.name == *name);
    if picture.lock.is_none() && rules.lock_mark.as_ref().is_some_and(marked) {
        picture.lock = hunter;
    }
}

/// The colour the tags' picture gives a thing whose line does not say it: made of what it is, as
/// `docs/architecture/client-records.md` has it.
fn painted(thing: &Thing) -> [u8; 3] {
    // FNV-1a over its kind, its entity and, where that is not enough to say what it is, its name.
    let known = matches!(thing.kind.as_str(), "figure" | "monster" | "prop") && thing.entity.is_some();
    let name = if known { "" } else { thing.name.as_str() };
    let entity = thing.entity.unwrap_or(u64::MAX).to_le_bytes();
    let hash = thing.kind.bytes().chain(entity).chain(name.bytes()).fold(0xcbf2_9ce4_8422_2325u64, |hash, b| {
        (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let (hue, saturation) = ((hash % 360) as f32, 0.55 + ((hash >> 16) % 40) as f32 / 100.0);
    let value = 0.8 + ((hash >> 32) % 20) as f32 / 100.0;
    let c = value * saturation;
    let x = c * (1.0 - ((hue / 60.0) % 2.0 - 1.0).abs());
    let of = match (hue / 60.0) as u32 {
        0 => [c, x, 0.0],
        1 => [x, c, 0.0],
        2 => [0.0, c, x],
        3 => [0.0, x, c],
        4 => [x, 0.0, c],
        _ => [c, 0.0, x],
    };
    of.map(|v| ((v + value - c) * 255.0).round().clamp(0.0, 255.0) as u8)
}
