//! The stage an effect is looked at on, shared by `preview` and `compare`: the options both take
//! ([`StageArgs`]), what is shot ([`Plan`]: the effects, their ages, the backdrops, the
//! qualities), where an effect is at an age and the camera that looks at it ([`Stage`]), the light
//! over each backdrop, the ground and the frame handed to the renderer.

use std::path::PathBuf;

use integra_render::{
    Camera, Daytime, EffectParticle, Frame, Lighting, MeshBatch, Outdoors, Particle, PointLight, Settings, Vfx,
};
use integra_vfx::{Body, EffectId, Instance, Library, Output, Quality, ShapeKind, What};
use serde_json::{Value, json};

use super::{Game, round};
use crate::image::raster::{self, Image};
use crate::parse_size;
use crate::terrain::SUN;

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Backdrop {
    /// A clear night under a full moon: what glows, glowing.
    Dark,
    /// Midday: what glows has to hold its shape against a bright sky.
    Bright,
    Both,
}

impl Backdrop {
    pub fn name(self) -> &'static str {
        match self {
            Backdrop::Dark => "dark",
            Backdrop::Bright => "bright",
            Backdrop::Both => "both",
        }
    }

    fn each(self) -> Vec<Backdrop> {
        match self {
            Backdrop::Both => vec![Backdrop::Dark, Backdrop::Bright],
            one => vec![one],
        }
    }
}

/// How an effect is staged and shot: what `preview` and `compare` both take.
#[derive(clap::Args, Clone)]
pub struct StageArgs {
    /// The qualities, comma-separated: the game's presets of those names (default: `preview`
    /// low,medium,high,max; `compare` high).
    #[arg(long, value_delimiter = ',')]
    pub quality: Vec<String>,
    /// Where the sheets, films and report go (default: /tmp/integra-vfx-<effect>).
    #[arg(long)]
    pub out: Option<PathBuf>,
    #[arg(long, value_enum, default_value_t = Backdrop::Both)]
    pub backdrop: Backdrop,
    /// The library (default: the game's).
    #[arg(long)]
    pub library: Option<PathBuf>,
    /// Pictures on each sheet, at evenly spaced ages over its life.
    #[arg(long, default_value_t = 8)]
    pub frames: u32,
    /// Its ages on the sheets instead, seconds, comma-separated.
    #[arg(long, value_delimiter = ',')]
    pub ages: Vec<f32>,
    /// How long one played as long as it is kept (no `duration`) is looked at, seconds.
    #[arg(long, default_value_t = 3.0)]
    pub hold: f32,
    /// Each picture's size, WIDTHxHEIGHT.
    #[arg(long, value_parser = parse_size, default_value = "640x360")]
    pub size: (u32, u32),
    /// Pictures across each sheet.
    #[arg(long, default_value_t = 4)]
    pub cols: u32,
    /// Its origin's speed, metres a second, flying along +x (default: 30 for an effect that
    /// trails, a ribbon along its path or an emitter spawning as it travels; else still).
    #[arg(long)]
    pub speed: Option<f32>,
    /// The age it is let go at (a shot that struck: its emitters stop, what they spawned lives on;
    /// default: a moving one's `duration`, a still one never).
    #[arg(long)]
    pub until: Option<f32>,
    /// Its origin's height over the ground, metres.
    #[arg(long, default_value_t = 1.0)]
    pub height: f32,
    /// Its size and its brightness, multiples of the authored ones.
    #[arg(long, default_value_t = 1.0)]
    pub scale: f32,
    #[arg(long, default_value_t = 1.0)]
    pub intensity: f32,
    /// The camera's distance from the origin, metres (default: it fits the effect), and where it
    /// stands round it, degrees (0: in front of a still one; for a moving one, to its side).
    #[arg(long)]
    pub distance: Option<f32>,
    #[arg(long, default_value_t = 30.0, allow_hyphen_values = true)]
    pub yaw: f32,
    /// The films' pictures a second (0: no film: its timings are then to the nearest of the
    /// sheet's ages, pops are looked for between them, and flicker is not measured).
    #[arg(long, default_value_t = 30)]
    pub fps: u32,
    /// The seed its particles' randomness is picked by.
    #[arg(long, default_value_t = 1)]
    pub seed: u64,
    /// A picture it must stand beside (real footage, a shipped game's skill; PNG or JPEG), put on
    /// every sheet as a cell labelled `reference`. Repeatable.
    #[arg(long)]
    pub reference: Vec<PathBuf>,
    /// Also write a sheet of what was measured (`<name>.<quality>.masks.png`): the body at full
    /// brightness inside its box, what differs only faintly dimmed, the rest dark.
    #[arg(long)]
    pub masks: bool,
}

impl StageArgs {
    /// The stage as a command with no options of its own stages an effect (`explain`, `catalog`):
    /// every option at the default `preview` has.
    pub fn defaults() -> StageArgs {
        #[derive(clap::Parser)]
        struct Defaults {
            #[command(flatten)]
            stage: StageArgs,
        }
        <Defaults as clap::Parser>::parse_from(["stage"]).stage
    }
}

/// An effect on the stage.
pub struct Subject {
    pub name: String,
    pub effect: EffectId,
    /// The age it is let go at (infinite: never).
    pub until: f32,
    /// When the last of it is gone (infinite for one played as long as it is kept).
    pub lasts: f32,
}

/// What is shot: the effects, at which ages, over which backdrops, at which qualities, where.
pub struct Plan {
    /// The library's folder (its debris pieces' GLBs are read from its `debris/`).
    pub library: PathBuf,
    pub subjects: Vec<Subject>,
    pub qualities: Vec<(String, Settings, Quality)>,
    pub backdrops: Vec<Backdrop>,
    pub ages: Vec<f32>,
    /// How long it is looked at: until the last of the longest is gone.
    pub span: f32,
    pub stage: Stage,
    pub size: (u32, u32),
    pub out: PathBuf,
}

impl Plan {
    /// The plan for `effects` of `library` (one, or two looked at on the same stage: one camera
    /// framing both, the same ages over the longer of them, the same seed), at `args.quality`
    /// (`qualities` if none is asked for), written to `args.out` (`/tmp/integra-vfx-<out>` if
    /// none).
    pub fn new(library: &Library, effects: &[String], args: &StageArgs, game: &Game, qualities: &[&str], out: &str) -> Result<Plan, String> {
        let ids: Vec<EffectId> =
            effects.iter().map(|name| library.id(name).ok_or_else(|| format!("no effect `{name}`"))).collect::<Result<_, _>>()?;
        let speed = args.speed.unwrap_or(if ids.iter().any(|id| library.effect(*id).trails()) { 30.0 } else { 0.0 }).max(0.0);
        let subjects: Vec<Subject> = effects
            .iter()
            .zip(&ids)
            .map(|(name, &effect)| {
                // A moving one is let go at the end of its life as authored (a shot's flight ends
                // there), its trail living out where it was.
                let until = args.until.unwrap_or(if speed > 0.0 { library.effect(effect).duration } else { f32::INFINITY });
                Subject { name: name.clone(), effect, until, lasts: integra_vfx::lasts_until(library, effect, until) }
            })
            .collect();
        let span = subjects.iter().map(|s| if s.lasts.is_finite() { s.lasts } else { args.hold.max(0.1) }).fold(0.0, f32::max);
        let ages: Vec<f32> = if args.ages.is_empty() {
            let n = args.frames.clamp(1, 64);
            // A still one (a burst, a cast) is seen more often early, where most happens.
            let ease = if speed > 0.0 { 1.0 } else { 1.5 };
            (0..n).map(|k| span * ((k as f32 + 0.5) / n as f32).powf(ease)).collect()
        } else {
            args.ages.clone()
        };
        let names: Vec<String> = if args.quality.is_empty() { qualities.iter().map(|q| q.to_string()).collect() } else { args.quality.clone() };
        let qualities = names
            .iter()
            .map(|name| {
                let (mut settings, quality) = (game.preset)(name)?;
                // Pictures alike from one to the next: the eye does not adapt.
                settings.auto_exposure = false;
                settings.gpu_timing = false;
                Ok((name.clone(), settings, quality))
            })
            .collect::<Result<_, String>>()?;
        // The game's character, where an effect spawns on a body.
        let on_body = ids.iter().any(|id| {
            library.effect(*id).layers.iter().any(|l| matches!(&l.what, What::Sprites(e) if e.shape == ShapeKind::Body))
        });
        let body = match (&game.figure, on_body) {
            (Some(figure), true) => Some(StageBody::standing(figure, speed > 0.0)?),
            _ => None,
        };
        let stage = Stage::framing(library, &subjects, &ages, speed, span, args, body);
        Ok(Plan {
            library: args.library.clone().unwrap_or_else(|| game.library.clone()),
            subjects,
            qualities,
            backdrops: args.backdrop.each(),
            ages,
            span,
            stage,
            size: args.size,
            out: args.out.clone().unwrap_or_else(|| std::env::temp_dir().join(format!("integra-vfx-{out}"))),
        })
    }

    /// Metres a pixel of a picture is, where the effect is.
    pub fn metres_per_pixel(&self) -> f32 {
        2.0 * self.stage.depth() * (FOV_Y * 0.5).tan() / self.size.1 as f32
    }

    /// What every report says of the stage.
    pub fn json(&self) -> serde_json::Map<String, Value> {
        let stage = &self.stage;
        let (lo, hi) = stage.reach;
        let mut map = serde_json::Map::new();
        map.insert("span".into(), json!(round(self.span as f64, 3)));
        map.insert("ages".into(), json!(self.ages.iter().map(|a| round(*a as f64, 3)).collect::<Vec<_>>()));
        map.insert("moving".into(), if stage.speed > 0.0 { json!({ "speed": stage.speed, "along": "+x" }) } else { Value::Null });
        map.insert(
            "camera".into(),
            json!({
                "distance": round(stage.distance as f64, 2),
                "reach": [lo.map(|v| round(v as f64, 2)), hi.map(|v| round(v as f64, 2))],
                "metres_per_pixel": round(self.metres_per_pixel() as f64, 4),
            }),
        );
        map
    }
}

const FOV_Y: f32 = std::f32::consts::FRAC_PI_4;

/// Where an instance is at an age, how it is played, and the camera that looks at it.
pub struct Stage {
    /// Where its origin starts, which way it flies and how fast (it stops where it is let go, what
    /// it spawned living on).
    start: [f32; 3],
    forward: [f32; 3],
    pub speed: f32,
    /// Its size and brightness as multiples of the authored ones, and its particles' seed.
    pub scale: f32,
    intensity: f32,
    seed: u64,
    /// The camera's offset from the origin, and what it looks at from the origin.
    eye: [f32; 3],
    look: [f32; 3],
    /// The camera's distance, and the box (from the origin) the effects reach over the ages shown.
    pub distance: f32,
    pub reach: ([f32; 3], [f32; 3]),
    /// How far the origin travels while it is looked at, and where the figure for scale stands.
    pub travelled: f32,
    pub figure: [f32; 3],
    /// The body its effects play on, where one spawns on a body: standing at its origin, facing
    /// the way it faces, carried along with a moving one ([`Stage::carried`]).
    pub body: Option<StageBody>,
}

/// The game's character standing on the stage (`Game::figure`): baked, posed, kept to draw and
/// for effects to spawn on.
pub struct StageBody {
    standing: std::rc::Rc<Standing>,
    pub transform: [[f32; 4]; 4],
    /// Its skin posed and placed, what its effects spawn on.
    posed: integra_render::PosedBody<'static>,
    /// How far it has been carried from where it stands, as the instance being played has it (a
    /// moving origin carries its body along: [`Stage::carried`]).
    carried: std::cell::Cell<[f32; 3]>,
}

/// A figure baked and posed: made once a run (baking a character takes a while), whatever
/// number of effects are staged on it.
pub struct Standing {
    pub baked: integra_model::Baked,
    pub bones: Vec<integra_model::Rigid>,
    /// Kept for the run (the figure is made once: `STANDING`).
    surface: &'static integra_render::BodySurface,
}

thread_local! {
    static STANDING: std::cell::RefCell<Option<(PathBuf, std::rc::Rc<Standing>)>> = const { std::cell::RefCell::new(None) };
}

impl StageBody {
    fn standing(figure: &super::Figure, moving: bool) -> Result<StageBody, String> {
        let made =
            STANDING.with_borrow(|s| s.as_ref().filter(|(recipe, _)| *recipe == figure.recipe).map(|(_, s)| s.clone()));
        let standing = match made {
            Some(standing) => standing,
            None => {
                let (baked, bones) = crate::model::standing(&figure.recipe, figure.style.clone())?;
                let surface: &'static _ = Box::leak(Box::new(integra_render::BodySurface::of(&baked)));
                let standing = std::rc::Rc::new(Standing { baked, bones, surface });
                STANDING.set(Some((figure.recipe.clone(), standing.clone())));
                standing
            }
        };
        // Facing the way it faces: +z where it stands still, +x (its flight) where it moves.
        let transform = if moving {
            [[0.0, 0.0, -1.0, 0.0], [0.0, 1.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]]
        } else {
            [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]
        };
        let posed = standing.surface.posed(&standing.bones, transform);
        Ok(StageBody { standing, transform, posed, carried: std::cell::Cell::new([0.0; 3]) })
    }

    pub fn baked(&self) -> &integra_model::Baked {
        &self.standing.baked
    }

    pub fn bones(&self) -> &[integra_model::Rigid] {
        &self.standing.bones
    }
}

impl Body for StageBody {
    fn bone(&self, name: &str) -> Option<u32> {
        self.posed.bone(name)
    }

    fn surface(&self, pick: [f32; 3], bones: &[u32]) -> Option<([f32; 3], [f32; 3])> {
        let (at, normal) = self.posed.surface(pick, bones)?;
        Some((integra_math::vec::add(at, self.carried.get()), normal))
    }
}

impl Stage {
    /// The stage `subjects` are framed on: by where they reach over `ages`, from their origin.
    fn framing(
        library: &Library,
        subjects: &[Subject],
        ages: &[f32],
        speed: f32,
        span: f32,
        args: &StageArgs,
        body: Option<StageBody>,
    ) -> Stage {
        let forward = if speed > 0.0 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] };
        // On a body: its origin at the body's feet, on the ground.
        let height = if body.is_some() { 0.0 } else { args.height };
        let mut stage = Stage {
            start: [0.0, height, 0.0],
            forward,
            speed,
            scale: args.scale,
            intensity: args.intensity,
            seed: args.seed,
            eye: [0.0; 3],
            look: [0.0; 3],
            distance: 0.0,
            reach: ([0.0; 3], [0.0; 3]),
            travelled: speed * span,
            figure: [0.0; 3],
            body,
        };
        let (lo, hi) = stage.reaches(library, subjects, ages);
        let middle = integra_math::vec::lerp(lo, hi, 0.5);
        // Far enough that its box fills most of the picture: its height, or its width for the aspect.
        let half = [(hi[0] - lo[0]) * 0.5, (hi[1] - lo[1]) * 0.5, (hi[2] - lo[2]) * 0.5];
        let across = half[0].max(half[2]).max(0.4);
        let radius = across.max(half[1]);
        let tall = (across / (args.size.0 as f32 / args.size.1 as f32)).max(half[1]).max(0.4);
        let distance = args.distance.unwrap_or(tall / (FOV_Y * 0.5).tan() * 1.1 + across);
        let yaw = args.yaw.to_radians();
        // A still one is seen from in front (+z, the way it faces), a moving one from its side
        // and a little behind; both a little from above.
        let around = if speed > 0.0 { [-(yaw.sin()) * 0.6 - 0.15, 0.0, yaw.cos().abs().max(0.6)] } else { [yaw.sin(), 0.0, yaw.cos()] };
        let around = integra_math::vec::normalize_or(around, [0.0, 0.0, 1.0]);
        stage.look = middle;
        stage.eye = integra_math::vec::add(middle, [around[0] * distance, distance * 0.22 + 0.4, around[2] * distance]);
        // Never under the ground.
        stage.eye[1] = stage.eye[1].max(0.6 - args.height);
        stage.distance = distance;
        stage.reach = (lo, hi);
        // A figure for scale: 1.75 m, where a caster would stand (beside a still one).
        stage.figure = if speed > 0.0 { [-0.8, 0.875, -0.6] } else { [-(radius + 0.8), 0.875, -0.3] };
        stage
    }

    fn origin(&self, subject: &Subject, age: f32) -> [f32; 3] {
        let moved = age.clamp(0.0, subject.until);
        integra_math::vec::add(self.start, integra_math::vec::scale(self.forward, self.speed * moved))
    }

    pub fn camera(&self, subject: &Subject, age: f32) -> Camera {
        // A moving one is followed; a still one looked at where it is.
        let at = if self.speed > 0.0 { self.origin(subject, age) } else { self.start };
        Camera {
            eye: integra_math::vec::add(at, self.eye),
            target: integra_math::vec::add(at, self.look),
            fov_y: FOV_Y,
            near: 0.05,
            far: 3000.0,
            up: Camera::UP,
        }
    }

    /// How far the body its effects play on has been carried at `age` from where it stands: along
    /// with a moving origin (a dash, a runner trailing steam), else nowhere.
    pub fn carried(&self, subject: &Subject, age: f32) -> [f32; 3] {
        if self.speed > 0.0 { integra_math::vec::sub(self.origin(subject, age), self.start) } else { [0.0; 3] }
    }

    /// Where the body its effects play on is drawn at `age` ([`Stage::carried`] from where it stands).
    pub fn body_transform(&self, subject: &Subject, age: f32) -> Option<[[f32; 4]; 4]> {
        let body = self.body.as_ref()?;
        let [x, y, z] = self.carried(subject, age);
        let mut transform = body.transform;
        transform[3] = [transform[3][0] + x, transform[3][1] + y, transform[3][2] + z, transform[3][3]];
        Some(transform)
    }

    /// `subject` as it is played at `age`, its body (where it has one) carried along with it.
    pub fn instance(&self, subject: &Subject, age: f32) -> Instance<'_> {
        if let Some(body) = &self.body {
            body.carried.set(self.carried(subject, age));
        }
        Instance {
            velocity: integra_math::vec::scale(self.forward, self.speed),
            scale: self.scale,
            intensity: self.intensity,
            until: subject.until,
            ground: Some(&level),
            // The body standing on the stage, where its effects spawn on one.
            body: self.body.as_ref().map(|b| b as &dyn Body),
            ..Instance::at(subject.effect, self.seed, age, self.origin(subject, age), self.forward)
        }
    }

    /// The box (left, top, width, height, in pixels of a picture `size` big) whoever stands where a
    /// still effect plays fills: a person 1.75 m tall on the ground under its origin. None round one
    /// that flies.
    pub fn person(&self, subject: &Subject, age: f32, size: (u32, u32)) -> Option<[u32; 4]> {
        if self.speed > 0.0 {
            return None;
        }
        let (camera, at) = (self.camera(subject, age), self.origin(subject, age));
        let (w, h) = (size.0 as f32, size.1 as f32);
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for (x, y) in [(-0.26, 0.0), (0.26, 0.0), (-0.26, 1.75), (0.26, 1.75)] {
            // Its breadth lies across the picture.
            let right = camera.axes().right;
            let point = [at[0] + right[0] * x, y, at[2] + right[2] * x];
            let ([u, v], _) = camera.project(point, w / h)?;
            (lo, hi) = ([lo[0].min(u * w), lo[1].min(v * h)], [hi[0].max(u * w), hi[1].max(v * h)]);
        }
        let (left, top) = (lo[0].clamp(0.0, w - 1.0) as u32, lo[1].clamp(0.0, h - 1.0) as u32);
        Some([left, top, (hi[0].clamp(0.0, w) as u32).saturating_sub(left).max(1), (hi[1].clamp(0.0, h) as u32).saturating_sub(top).max(1)])
    }

    /// How far the camera is from what it looks at: the effect's depth in the picture.
    fn depth(&self) -> f32 {
        integra_math::vec::length(integra_math::vec::sub(self.eye, self.look))
    }

    /// The box (from the origin) everything `subjects` draw at `ages` reaches, played at their
    /// finest, with their volumes, fog and decals and with what stands in for them: one stage
    /// serves every quality, whichever its renderer draws.
    fn reaches(&self, library: &Library, subjects: &[Subject], ages: &[f32]) -> ([f32; 3], [f32; 3]) {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        let mut grow = |p: [f32; 3], r: [f32; 3], origin: [f32; 3]| {
            for i in 0..3 {
                lo[i] = lo[i].min(p[i] - origin[i] - r[i]);
                hi[i] = hi[i].max(p[i] - origin[i] + r[i]);
            }
        };
        let mut out = Output::default();
        for (subject, &age, volumetric) in subjects.iter().flat_map(|s| ages.iter().flat_map(move |a| [(s, a, false), (s, a, true)])) {
            out.clear();
            (out.volumetric, out.draws_fog, out.simulated, out.draws_decals) = (volumetric, volumetric, volumetric, volumetric);
            integra_vfx::play(library, &self.instance(subject, age), Quality::Max, &mut out);
            // A moving one is followed: framed round where it is; a still one round where it stands.
            let origin = if self.speed > 0.0 { self.origin(subject, age) } else { self.start };
            for s in &out.sprites {
                grow(s.position, [s.size; 3], origin);
            }
            // Sparks and embers fly far and are small: the frame is for the body of it.
            for p in out.particles.iter().filter(|p| p.size > 0.08) {
                grow(p.center, [p.size; 3], origin);
            }
            for e in out.effects.iter().filter(|e| e.size > 0.08) {
                grow(e.position, [e.size; 3], origin);
            }
            for r in out.ribbons() {
                for p in r.points {
                    grow(p.position, [p.width * 0.5; 3], origin);
                }
            }
            // What its reveal draws of its shape (a paper strip on a wide tube's arc is the strip).
            for m in &out.meshes {
                let (middle, r) = m.bounds();
                grow(middle, [r; 3], origin);
            }
            // A volume fills its box: how far the box reaches along each of the world's axes.
            for v in &out.volumes {
                let t = v.transform;
                grow([t[3][0], t[3][1], t[3][2]], std::array::from_fn(|i| t[0][i].abs() + t[1][i].abs() + t[2][i].abs()), origin);
            }
            // A mark on the ground reaches its radius round its middle.
            for d in &out.decals {
                let r = integra_math::vec::length(d.right);
                grow(d.center, [r, 0.0, r], origin);
            }
            // Chips of debris fly far and are small, as sparks: the body is the big pieces.
            for d in &out.debris {
                let t = d.instance.transform;
                let r = (0..3).map(|i| integra_math::vec::length([t[i][0], t[i][1], t[i][2]])).fold(0.0, f32::max);
                if r < 0.25 {
                    continue;
                }
                grow([t[3][0], t[3][1], t[3][2]], [r; 3], origin);
            }
        }
        // The body it plays on is in the picture too.
        if let Some(body) = &self.body {
            let (blo, bhi) = body.baked().bounds;
            for (i, (l, h)) in [(blo.x, bhi.x), (blo.y, bhi.y), (blo.z, bhi.z)].into_iter().enumerate() {
                lo[i] = lo[i].min(l - self.start[i]);
                hi[i] = hi[i].max(h - self.start[i]);
            }
        }
        if lo[0] > hi[0] {
            return ([-1.0; 3], [1.0; 3]);
        }
        // Moving ones trail a long way: frame the part near the origin.
        if self.speed > 0.0 {
            lo[0] = lo[0].max(-3.5);
        }
        (lo, hi)
    }
}

/// Whether a renderer given `settings` draws volumes, where its adapter can (the compute tier):
/// what a command that draws nothing plays an effect as. One that draws asks its renderer
/// (`Shoot::volumetric`).
pub fn volumetric(settings: &Settings) -> bool {
    settings.vfx_volumes != integra_render::VolumeDetail::Off && !settings.flat
}

/// Whether a renderer given `settings` draws effects' fog (it has volumetric light), where its
/// adapter can: as [`volumetric`], for `fog` layers and what stands in for them
/// (`Shoot::fog` for a command that draws).
pub fn fog(settings: &Settings) -> bool {
    settings.volumetrics != integra_render::Volumetrics::Off && !settings.flat
}

/// Whether a renderer given `settings` simulates effects' simulated layers (`integra_vfx::Output::simulated`:
/// the compute tier's VFX), where its adapter can: as [`volumetric`]. Simulations play only at `high` and
/// `max` whatever this says.
pub fn simulated(settings: &Settings) -> bool {
    settings.vfx_compute && !settings.flat
}

/// Whether a renderer given `settings` draws effects' decals (`integra_vfx::Output::draws_decals`),
/// where its adapter can: decals are the WebGPU tier's at every preset, the Flat path's too, so
/// whatever the settings (`Shoot::decals` for a command that draws asks its renderer's tier).
pub fn decals(_: &Settings) -> bool {
    true
}

/// The stage's ground: level at its origin's foot, y 0 (what simulated particles meet).
pub fn level(_: f32, _: f32) -> f32 {
    0.0
}

/// The light over each backdrop.
pub fn lighting(backdrop: Backdrop) -> Lighting {
    match backdrop {
        Backdrop::Dark => Lighting::outdoors(&Outdoors::fair(Daytime {
            sun: integra_render::Bearing { elevation: -18.0, azimuth: 40.0 },
            moon: integra_render::Bearing { elevation: 38.0, azimuth: 200.0 },
            moon_light: 1.0,
        })),
        _ => Lighting::daylight(SUN),
    }
}

/// The scene time of a picture of an effect `age` old: it runs with the effect, so what the
/// renderer animates by it (a material's scrolling, a volume's noise, the stage's own clouds)
/// moves from one age to the next and from one frame of a film to the next.
pub fn time(age: f32) -> f32 {
    12.0 + age
}

/// What an effect made of the stage's frame (none: the empty stage).
#[derive(Clone, Copy)]
pub struct Drawn<'a> {
    pub particles: &'a [Particle],
    pub effects: &'a [EffectParticle],
    pub lights: &'a [PointLight],
    pub vfx: Vfx<'a>,
}

impl Drawn<'_> {
    pub const NOTHING: Drawn<'static> = Drawn { particles: &[], effects: &[], lights: &[], vfx: Vfx::NONE };
}

pub fn frame<'a>(
    camera: Camera,
    meshes: &'a [MeshBatch<'a>],
    boxes: &'a [integra_render::Instance],
    models: &'a [integra_render::ModelInstance],
    drawn: Drawn<'a>,
    lighting: Lighting,
    time: f32,
) -> Frame<'a> {
    Frame {
        vfx: drawn.vfx,
        camera,
        meshes,
        blades: integra_render::Blades::NONE,
        boxes,
        box_sets: &[],
        spheres: &[],
        models,
        particles: drawn.particles,
        guides: integra_render::Guides::NONE,
        effects: integra_render::Effects { particles: drawn.effects, lights: drawn.lights, ..integra_render::Effects::NONE },
        lighting,
        outlines: false,
        ui: None,
        time,
        wind: [0.0; 2],
        speed: integra_render::Speed::NONE,
        engulf: integra_render::Engulf::NONE,
        slow: integra_render::Slow::NONE,
        impacts: [integra_render::ImpactPulse::NONE; 2],
        edge: integra_render::EdgePulse::NONE,
        weather: integra_render::Weather::NONE,
        lens: integra_render::Lens::PLAY,
        clearing: integra_render::Clearing::NONE,
        tags: integra_render::Tags::NONE,
        handover: integra_render::Handover::NONE,
    }
}

/// The stage's ground: a square `side` metres across, `cells` to a side, centred on the origin, of
/// plain dusty earth (neither green nor bright, so an effect's own colours are judged).
pub fn ground(side: f32, cells: u32) -> (Vec<integra_render::MeshVertex>, Vec<u32>) {
    let color = integra_math::color::hex_linear("#6b645a").unwrap_or([0.15, 0.13, 0.1]);
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let row = cells + 1;
    for j in 0..=cells {
        for i in 0..=cells {
            let (x, z) = ((i as f32 / cells as f32 - 0.5) * side, (j as f32 / cells as f32 - 0.5) * side);
            vertices.push(integra_render::MeshVertex {
                position: [x, 0.0, z],
                normal: [0.0, 1.0, 0.0],
                color,
                occlusion: 1.0,
                sway: 0.0,
                params: [0.0, 0.45, 0.55],
            });
        }
    }
    for j in 0..cells {
        for i in 0..cells {
            let a = j * row + i;
            indices.extend_from_slice(&[a, a + row, a + 1, a + 1, a + row, a + row + 1]);
        }
    }
    (vertices, indices)
}

/// The pictures an effect must stand beside (`--reference`), by their files' names.
pub fn references(paths: &[PathBuf]) -> Result<Vec<(String, Image)>, String> {
    paths
        .iter()
        .map(|path| {
            let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
            Ok((name, Image::load(path)?))
        })
        .collect()
}

/// A sheet of `cells` under their `labels`, `columns` across, then each of `references` scaled to
/// a cell and labelled `reference`.
pub fn sheet(cells: &[&Image], labels: &[String], columns: u32, references: &[(String, Image)]) -> Image {
    let (width, height) = cells.iter().fold((1, 1), |(w, h), c| (w.max(c.width), h.max(c.height)));
    let fitted: Vec<Image> = references.iter().map(|(_, image)| image.fitted(width, height)).collect();
    let mut labels = labels.to_vec();
    labels.extend(references.iter().map(|(name, _)| format!("reference {name}")));
    let all: Vec<&Image> = cells.iter().copied().chain(&fitted).collect();
    raster::grid(&all, &labels, columns)
}
