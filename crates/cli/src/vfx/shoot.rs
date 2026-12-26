//! The renderer on the stage: one picture of an effect at an age over a backdrop, with the empty
//! stage from the same camera at the same time ([`Shoot::shot`]), and a whole take of a plan at
//! one quality ([`record`]: every subject's sheet pictures and its film's frames, each measured
//! against its empty stage as it is made).

use std::collections::VecDeque;
use std::io::Write;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;

use integra_render::{
    Camera, MeshBatch, MeshId, MeshInstance, ModelInstance, Particle, Renderer, Settings, Shading, Sprite, VfxMesh,
    VfxPieces, VfxSprite, VolumeDetail,
};
use integra_vfx::{Cost, Layers, Library, Output, Quality};

use super::look::{self, Look, Picture, Series, Thresholds};
use super::stage::{self, Backdrop, Drawn, Plan, Subject};
use crate::image::raster::Image;

pub struct Shoot<'a> {
    library: &'a Library,
    layers: &'a Layers,
    pub plan: &'a Plan,
    renderer: Renderer,
    ground: MeshId,
    ground_instance: [MeshInstance; 1],
    figure: Vec<integra_render::Instance>,
    /// The library's debris pieces, uploaded, and a frame's debris instances sorted into runs.
    pieces: VfxPieces,
    debris: Vec<MeshInstance>,
    /// The body its effects play on, drawn (`Stage::body`).
    body: Vec<ModelInstance>,
    quality: Quality,
    output: Output,
    /// The empty stage of each backdrop where it is the same at every age: a still camera, and
    /// nothing of the stage moving with the scene's time.
    still: Vec<(Backdrop, Rc<Image>)>,
    /// Whether the empty stage is the same at every age (found out at the first quality).
    steady: Option<bool>,
    /// The last few made where it is not: two effects compared share theirs.
    recent: VecDeque<(Backdrop, [u32; 3], u32, Rc<Image>)>,
    /// The most two renders of the same empty stage differ, and the thresholds over it.
    pub noise: f32,
    pub thresholds: Thresholds,
}

/// One picture of an effect, and what it is measured against: the empty stage, and the stage
/// lit by the effect's lights alone (the empty stage itself where it has none), so that what its
/// light does to the ground is told from its body. Its volumes and its fog are of its body: only
/// its point lights are on the lit stage.
pub struct Shot {
    pub image: Image,
    pub empty: Rc<Image>,
    pub lit: Rc<Image>,
    pub cost: Cost,
}

/// How much of what an effect made is drawn.
#[derive(Clone, Copy, PartialEq)]
enum Draw {
    Nothing,
    Lights,
    /// Its soft particles alone (sprites, flipbooks, ribbons, the elements' sprites) and its
    /// lights: what a cut along the ground is a sprite's in (`Shoot::soft`).
    Soft,
    /// What glows: all of it but its lit meshes, its debris and the smoke, dust and droplets the
    /// scene lights (a paper strip, a rock shell, smoke lit by its own flame), whose colour is not
    /// its fire's (`Shoot::fire_alone`).
    Glowing,
    All,
}

impl<'a> Shoot<'a> {
    pub fn new(library: &'a Library, layers: &'a Layers, plan: &'a Plan) -> Result<Shoot<'a>, String> {
        let (width, height) = plan.size;
        let (_, settings, quality) = &plan.qualities[0];
        let mut renderer = pollster::block_on(Renderer::headless(width, height, *settings)).map_err(|e| e.to_string())?;
        renderer.capture_errors();
        let stage = &plan.stage;
        let (vertices, indices) = stage::ground((stage.travelled * 2.0 + stage.distance * 8.0).max(80.0), 200);
        let ground = renderer.upload_mesh(&vertices, &indices, Shading::Ground);
        let mut centred = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        centred[3] = [stage.travelled * 0.5, 0.0, 0.0, 1.0];
        // Every piece the library's debris throws, from its GLB beside its descriptor.
        let mut pieces = VfxPieces::default();
        for (index, piece) in library.pieces.iter().enumerate() {
            let path = plan.library.join("debris").join(&piece.scan);
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let mut baked = integra_model::scan::bake(&piece.scan, &bytes)?;
            pieces.upload(&mut renderer, index, &mut baked).map_err(|e| format!("debris `{}`: {e}", piece.name))?;
        }
        // The body, where its effects play on one; else a figure for scale.
        let (body, figure) = match &stage.body {
            Some(body) => {
                let model = renderer.upload_prepared(body.baked(), &integra_render::Prepared::of(body.baked()));
                let instance = ModelInstance {
                    model,
                    transform: body.transform,
                    bones: body.bones().to_vec().into(),
                    tints: integra_render::Tints::NONE,
                    cloth: integra_render::Shared::EMPTY,
                    flash: ModelInstance::NO_FLASH,
                    dissolve: ModelInstance::SOLID,
                };
                (vec![instance], Vec::new())
            }
            None => (
                Vec::new(),
                vec![
                    integra_render::Instance::new(stage.figure, [0.2, 0.875, 0.14], [0.32, 0.3, 0.28])
                        .with_roughness(0.8),
                ],
            ),
        };
        Ok(Shoot {
            library,
            layers,
            plan,
            renderer,
            ground,
            ground_instance: [MeshInstance { transform: centred, color: [1.0, 1.0, 1.0, 0.0] }],
            figure,
            pieces,
            debris: Vec::new(),
            body,
            quality: *quality,
            output: Output::default(),
            still: Vec::new(),
            steady: None,
            recent: VecDeque::new(),
            noise: 0.0,
            thresholds: Thresholds::over(0.0),
        })
    }

    /// Draw at `quality` from here on: the renderer's settings, and what of an effect is played.
    /// The empty stage is looked at first: how much two renders of it differ (the noise every
    /// threshold stands over), and, once, whether it changes with the scene's time.
    pub fn quality(&mut self, settings: Settings, quality: Quality) -> Result<(), String> {
        pollster::block_on(self.renderer.set_settings(settings));
        // Volume layers play where the renderer draws volumes, their stand-ins where it does not
        // (its settings as its adapter keeps them).
        self.output.volumetric = self.renderer.settings().vfx_volumes != VolumeDetail::Off;
        // Fog layers likewise, where it has volumetric light.
        self.output.draws_fog = self.renderer.settings().volumetrics != integra_render::Volumetrics::Off;
        // Decal layers where it draws decals (WebGPU's tier: `INTEGRA_BACKEND=webgl` draws none), their
        // stand-ins where it does not.
        self.output.draws_decals = self.renderer.tier() >= integra_render::Tier::High;
        // Simulated layers stepped where it has the compute tier's VFX (at `high` and `max`), in closed
        // form where not; a simulation is replayed from its start when a picture goes back in time.
        self.output.simulated = super::stage::simulated(&self.renderer.settings());
        // On the GPU where it can be (`INTEGRA_VFX_SIM=cpu`: every simulation on the CPU, to compare).
        self.output.gpu = self.output.simulated && std::env::var("INTEGRA_VFX_SIM").as_deref() != Ok("cpu");
        self.layers.upload(self.library, &mut self.renderer);
        self.quality = quality;
        self.still.clear();
        self.recent.clear();
        let plan = self.plan;
        let camera = plan.stage.camera(&plan.subjects[0], 0.0);
        self.carry(&plan.subjects[0], 0.0);
        let mut firsts = Vec::new();
        for (k, &backdrop) in plan.backdrops.iter().enumerate() {
            let first = self.blank(camera, backdrop, 0.0)?;
            if k == 0 {
                self.noise = look::differs(&first, &self.blank(camera, backdrop, 0.0)?);
                self.thresholds = Thresholds::over(self.noise);
            }
            firsts.push((backdrop, Rc::new(first)));
        }
        // A still camera's stage is made once a backdrop if nothing of it moves with the scene's
        // time; a following camera's for every picture.
        if self.steady.is_none() {
            let mut steady = plan.stage.speed == 0.0;
            for (backdrop, first) in &firsts {
                steady = steady && look::differs(first, &self.blank(camera, *backdrop, plan.span)?) <= self.thresholds.faint * 0.5;
            }
            self.steady = Some(steady);
        }
        if self.steady == Some(true) {
            self.still = firsts;
        }
        Ok(())
    }

    /// The body its effects play on drawn where `subject` at `age` carries it (`Stage::carried`):
    /// the empty stage made beside it shows the body there too.
    fn carry(&mut self, subject: &Subject, age: f32) {
        if let Some(transform) = self.plan.stage.body_transform(subject, age) {
            for body in &mut self.body {
                body.transform = transform;
            }
        }
    }

    fn render(&mut self, camera: Camera, backdrop: Backdrop, age: f32, draw: Draw) -> Result<Image, String> {
        // Its debris with the stage's meshes, where it is drawn.
        let mut sorted = std::mem::take(&mut self.debris);
        let thrown: &[integra_render::VfxDebris] = if draw == Draw::All { &self.output.debris } else { &[] };
        let mut meshes = vec![MeshBatch::Transient { mesh: self.ground, instances: &self.ground_instance }];
        meshes.extend(self.pieces.batches(thrown, &mut sorted));
        let ribbons = self.output.ribbons();
        // What glows: no lit mesh, nor smoke, dust or a droplet the scene lights (`Draw::Glowing`).
        let (mut glowing, mut glowing_sprites, mut glowing_particles) = (Vec::new(), Vec::new(), Vec::new());
        if draw == Draw::Glowing {
            let all = self.output.vfx(&ribbons);
            glowing.extend(all.meshes.iter().filter(|m| !lit_mesh(&all, m)));
            glowing_sprites.extend(all.sprites.iter().filter(|s| !lit_sprite(s)));
            glowing_particles.extend(self.output.particles.iter().filter(|p| !lit_particle(p)));
        }
        let drawn = match draw {
            Draw::Nothing => Drawn::NOTHING,
            Draw::Lights => Drawn { lights: &self.output.lights, ..Drawn::NOTHING },
            Draw::Soft => {
                let all = self.output.vfx(&ribbons);
                let vfx = integra_render::Vfx { meshes: &[], volumes: &[], decals: &[], fog: &[], ..all };
                Drawn { particles: &self.output.particles, effects: &self.output.effects, lights: &self.output.lights, vfx }
            }
            Draw::Glowing => {
                let vfx = integra_render::Vfx { meshes: &glowing, sprites: &glowing_sprites, ..self.output.vfx(&ribbons) };
                Drawn { particles: &glowing_particles, effects: &self.output.effects, lights: &self.output.lights, vfx }
            }
            Draw::All => Drawn { particles: &self.output.particles, effects: &self.output.effects, lights: &self.output.lights, vfx: self.output.vfx(&ribbons) },
        };
        let pixels = {
            let frame = stage::frame(
                camera,
                &meshes,
                &self.figure,
                &self.body,
                drawn,
                stage::lighting(backdrop),
                stage::time(age),
            );
            self.renderer.render_image(&frame).map_err(|e| e.to_string())
        };
        drop(meshes);
        self.debris = sorted;
        let pixels = pixels?;
        Ok(Image { width: self.plan.size.0, height: self.plan.size.1, pixels })
    }

    /// The stage with no effect on it.
    fn blank(&mut self, camera: Camera, backdrop: Backdrop, age: f32) -> Result<Image, String> {
        self.render(camera, backdrop, age, Draw::Nothing)
    }

    /// The empty stage `camera` sees at `age`: made once per backdrop where it never changes,
    /// else for each picture.
    fn empty(&mut self, camera: Camera, backdrop: Backdrop, age: f32) -> Result<Rc<Image>, String> {
        if let Some((_, image)) = self.still.iter().find(|(b, _)| *b == backdrop) {
            return Ok(image.clone());
        }
        let (eye, time) = (camera.eye.map(f32::to_bits), age.to_bits());
        if let Some(found) = self.recent.iter().find(|r| (r.0, r.1, r.2) == (backdrop, eye, time)) {
            return Ok(found.3.clone());
        }
        let image = Rc::new(self.blank(camera, backdrop, age)?);
        if self.recent.len() == 4 {
            self.recent.pop_front();
        }
        self.recent.push_back((backdrop, eye, time, image.clone()));
        Ok(image)
    }

    /// `subject` at `age` over `backdrop`, the empty and the lit stage behind it, and what it
    /// costs.
    pub fn shot(&mut self, subject: &Subject, age: f32, backdrop: Backdrop) -> Result<Shot, String> {
        let stage = &self.plan.stage;
        self.carry(subject, age);
        self.output.clear();
        integra_vfx::play(self.library, &stage.instance(subject, age), self.quality, &mut self.output);
        let camera = stage.camera(subject, age);
        let cost = integra_vfx::measure(&self.output, &camera, self.plan.size.0 as f32 / self.plan.size.1 as f32);
        let image = self.render(camera, backdrop, age, Draw::All)?;
        let empty = self.empty(camera, backdrop, age)?;
        let lights = self.output.lights.iter().any(|l| l.intensity > 0.0 && l.radius > 0.0);
        let lit = if lights { Rc::new(self.render(camera, backdrop, age, Draw::Lights)?) } else { empty.clone() };
        Ok(Shot { image, empty, lit, cost })
    }

    /// `subject` at `age` over `backdrop` as [`Shoot::shot`] draws it, the picture alone: what a
    /// copy of an effect with some layers muted is drawn as, to hold against the whole effect's
    /// picture (`super::beats`).
    pub fn drawn(&mut self, subject: &Subject, age: f32, backdrop: Backdrop) -> Result<Image, String> {
        let stage = &self.plan.stage;
        self.carry(subject, age);
        self.output.clear();
        integra_vfx::play(self.library, &stage.instance(subject, age), self.quality, &mut self.output);
        let camera = stage.camera(subject, age);
        self.render(camera, backdrop, age, Draw::All)
    }

    /// `subject` at `age` over `backdrop` with its soft particles alone (its volumes, meshes,
    /// debris, decals and fog left out): where a straight cut along the ground is still there, a
    /// sprite stands in the ground; where it is gone, it was a body of gas or a mesh meeting the
    /// ground, which is where it should meet it.
    pub fn soft(&mut self, subject: &Subject, age: f32, backdrop: Backdrop) -> Result<Image, String> {
        let stage = &self.plan.stage;
        self.carry(subject, age);
        self.output.clear();
        integra_vfx::play(self.library, &stage.instance(subject, age), self.quality, &mut self.output);
        let camera = stage.camera(subject, age);
        self.render(camera, backdrop, age, Draw::Soft)
    }

    /// `look` (of `shot`, `subject` at `age` over `backdrop`) with its fire's colour taken from
    /// what glows alone, where its bright part would read as fire washed out (`look::pink`) and the
    /// effect has what the scene lights (lit meshes, debris, smoke, dust, droplets): a paper strip
    /// pale in the sun, or lit cream by its own flame, or its smoke lit red by a deep red flame, is
    /// the brightest of a seal burning and is no fire. Its hue,
    /// saturation, clipped channels and share of fire's colours are measured again on the picture
    /// without them; the rest of the look stands.
    pub fn fire_alone(&mut self, subject: &Subject, age: f32, backdrop: Backdrop, shot: &Shot, look: &mut Look) -> Result<(), String> {
        if !look::pink(look) {
            return Ok(());
        }
        let stage = &self.plan.stage;
        self.carry(subject, age);
        self.output.clear();
        integra_vfx::play(self.library, &stage.instance(subject, age), self.quality, &mut self.output);
        let ribbons = self.output.ribbons();
        let all = self.output.vfx(&ribbons);
        let lit = all.meshes.iter().any(|m| lit_mesh(&all, m))
            || all.sprites.iter().any(lit_sprite)
            || self.output.particles.iter().any(lit_particle)
            || !self.output.debris.is_empty();
        if !lit {
            return Ok(());
        }
        let camera = stage.camera(subject, age);
        let glowing = self.render(camera, backdrop, age, Draw::Glowing)?;
        let body = look::body(&glowing, &shot.lit, &self.thresholds);
        let alone = look::measure(&glowing, &shot.empty, &shot.lit, &body, &body, None, &self.thresholds, self.plan.metres_per_pixel());
        (look.hue, look.saturation, look.hot, look.fire) = (alone.hue, alone.saturation, alone.hot, alone.fire);
        Ok(())
    }

    /// Whether the renderer draws volumes at the quality it is set to: an effect's `volume` layers
    /// are played then, else what stands in for them.
    pub fn volumetric(&self) -> bool {
        self.output.volumetric
    }

    /// Whether the renderer draws fog at the quality it is set to (it has volumetric light): an
    /// effect's `fog` layers are played then, else what stands in for them.
    pub fn fog(&self) -> bool {
        self.output.draws_fog
    }

    /// Whether the renderer draws decals (WebGPU's tier): an effect's `decal` layers are played
    /// then, else what stands in for them.
    pub fn decals(&self) -> bool {
        self.output.draws_decals
    }

    /// Where simulated layers are stepped at `quality`: `"gpu"`, `"cpu"`, or `"no"` (played in closed form).
    pub fn simulated(&self, quality: Quality) -> &'static str {
        match (self.output.simulated && quality >= Quality::High, self.output.gpu) {
            (false, _) => "no",
            (true, true) => "gpu",
            (true, false) => "cpu",
        }
    }

    /// The renderer's own complaints, if it made any: nothing it drew is to be trusted then.
    pub fn finish(self) -> Result<String, String> {
        let errors = self.renderer.take_errors();
        if !errors.is_empty() {
            return Err(format!("the renderer: {errors:?}"));
        }
        Ok(self.renderer.adapter_name().to_string())
    }
}

/// A film being written: raw frames piped to `ffmpeg`.
struct Film {
    child: Child,
}

impl Film {
    fn open(path: &Path, width: u32, height: u32, fps: u32) -> Result<Film, String> {
        let child = Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s"])
            .arg(format!("{width}x{height}"))
            .args(["-r", &fps.to_string(), "-i", "-", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "18"])
            .arg(path)
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("ffmpeg: {e}"))?;
        Ok(Film { child })
    }

    fn frame(&mut self, pixels: &[u8]) -> Result<(), String> {
        self.child.stdin.as_mut().ok_or("ffmpeg: no stdin")?.write_all(pixels).map_err(|e| format!("ffmpeg: {e}"))
    }

    fn close(self) -> Result<(), String> {
        let made = self.child.wait_with_output().map_err(|e| format!("ffmpeg: {e}"))?;
        if !made.status.success() {
            return Err(format!("ffmpeg: {}", String::from_utf8_lossy(&made.stderr).trim()));
        }
        Ok(())
    }
}

/// One subject's take at one quality.
pub struct Take {
    /// The sheet's pictures: the ages across, a row of them over each backdrop.
    pub cells: Vec<Image>,
    /// The same pictures as they were measured (`--masks`).
    pub masks: Vec<Image>,
    pub pictures: Vec<Picture>,
    /// Its cost at each age, and the dearest of each count.
    pub costs: Vec<(f32, Cost)>,
    pub most: Cost,
    /// Its look over time over each backdrop: the film's frames over the first where a film is
    /// made, else the sheet's ages.
    pub series: Vec<Series>,
}

/// Shoot the plan at the quality `shoot` is set to: every subject's sheet, and, with `film` (its
/// file and pictures a second), a film of the whole span over the first backdrop, the subjects
/// side by side under their names where there are several. Over a backdrop with no film, a few
/// more pictures are taken wherever a pop may hide between two ages. `masks`: keep what was
/// measured.
pub fn record(shoot: &mut Shoot, film: Option<(&Path, u32)>, masks: bool) -> Result<Vec<Take>, String> {
    let plan = shoot.plan;
    let (width, height) = plan.size;
    let metres = plan.metres_per_pixel();
    let thresholds = shoot.thresholds;
    let mut takes = Vec::new();
    for subject in &plan.subjects {
        // Each age over every backdrop at once: where its body is over either is its footprint.
        let mut rows: Vec<Vec<(Image, Option<Image>, Look)>> = plan.backdrops.iter().map(|_| Vec::new()).collect();
        let mut costs = Vec::new();
        let mut most = Cost::default();
        for &age in &plan.ages {
            let shots: Vec<Shot> = plan.backdrops.iter().map(|b| shoot.shot(subject, age, *b)).collect::<Result<_, _>>()?;
            let bodies: Vec<Vec<bool>> = shots.iter().map(|shot| look::body(&shot.image, &shot.lit, &thresholds)).collect();
            let footprint: Vec<bool> = (0..(width * height) as usize).map(|i| bodies.iter().any(|body| body[i])).collect();
            most = most.most(shots[0].cost);
            costs.push((age, shots[0].cost));
            for (((row, shot), body), backdrop) in rows.iter_mut().zip(shots).zip(&bodies).zip(&plan.backdrops) {
                let person = plan.stage.person(subject, age, plan.size);
                let mut look = look::measure(&shot.image, &shot.empty, &shot.lit, body, &footprint, person, &thresholds, metres);
                shoot.fire_alone(subject, age, *backdrop, &shot, &mut look)?;
                // A cut along the ground is a sprite's only where its soft particles alone make it
                // (`Shoot::soft`): a fireball's gas or a mesh resting on the ground meets it there. A
                // dark rim is a cloud's only there too: a splinter or a stone has dark sides of its own.
                if look::cut(&look) || look::outlined(&look) {
                    let soft = shoot.soft(subject, age, *backdrop)?;
                    let soft_body = look::body(&soft, &shot.lit, &thresholds);
                    let alone = look::measure(&soft, &shot.empty, &shot.lit, &soft_body, &soft_body, None, &thresholds, metres);
                    (look.edge.line, look.edge.line_pixels, look.edge.dark) = (alone.edge.line, alone.edge.line_pixels, alone.edge.dark);
                }
                let mask = masks.then(|| look::masked(&shot.image, &shot.empty, body, &thresholds, &look));
                row.push((shot.image, mask, look));
            }
        }
        let mut take = Take { cells: Vec::new(), masks: Vec::new(), pictures: Vec::new(), costs, most, series: Vec::new() };
        for (backdrop, row) in plan.backdrops.iter().zip(rows) {
            let mut samples = Vec::new();
            for (&age, (image, mask, look)) in plan.ages.iter().zip(row) {
                take.cells.push(image);
                take.masks.extend(mask);
                take.pictures.push(Picture { age, backdrop: backdrop.name(), look: look.clone() });
                samples.push((age, look));
            }
            samples.sort_by(|a, b| a.0.total_cmp(&b.0));
            take.series.push(Series { backdrop: backdrop.name(), film: None, samples, pops: Vec::new() });
        }
        // Where no film will time it: every gap between ages the body falls far over is halved,
        // keeping the half it falls more in, down to one frame. A pop is still all there.
        for (k, &backdrop) in plan.backdrops.iter().enumerate().skip(film.is_some() as usize) {
            let ends = subject.lasts.is_finite().then_some(subject.lasts);
            let peak = look::peak(&take.series[k].samples);
            for (mut from, mut before, mut to, mut after) in look::suspects(&take.series[k].samples, ends) {
                while to - from > look::FRAME * 1.01 {
                    let middle = (from + to) * 0.5;
                    let shot = shoot.shot(subject, middle, backdrop)?;
                    let body = look::body(&shot.image, &shot.lit, &thresholds);
                    let there = body.iter().filter(|b| **b).count() as f32 / body.len() as f32;
                    if before - there >= there - after {
                        (to, after) = (middle, there);
                    } else {
                        (from, before) = (middle, there);
                    }
                }
                // Of its largest body: between two ages it may have been larger than at either.
                take.series[k].pops.push(look::Drop { share: (before - after) / peak.max(before), age: to, from: before, to: after });
            }
        }
        takes.push(take);
    }
    // The film: the whole span at a steady rate over the first backdrop.
    if let Some((path, fps)) = film {
        let count = plan.subjects.len() as u32;
        let mut writer = Film::open(path, width * count, height, fps)?;
        let frames = (plan.span * fps as f32).ceil().max(1.0) as u32;
        let mut filmed: Vec<Vec<(f32, Look)>> = plan.subjects.iter().map(|_| Vec::new()).collect();
        let mut wide = Image::new(width * count, height, [0, 0, 0, 255]);
        for k in 0..frames {
            let age = k as f32 / fps as f32;
            for (s, subject) in plan.subjects.iter().enumerate() {
                let shot = shoot.shot(subject, age, plan.backdrops[0])?;
                let body = look::body(&shot.image, &shot.lit, &thresholds);
                let person = plan.stage.person(subject, age, plan.size);
                let mut look = look::measure(&shot.image, &shot.empty, &shot.lit, &body, &body, person, &thresholds, metres);
                shoot.fire_alone(subject, age, plan.backdrops[0], &shot, &mut look)?;
                filmed[s].push((age, look));
                if count == 1 {
                    writer.frame(&shot.image.pixels)?;
                } else {
                    wide.blit(&shot.image, s as u32 * width, 0);
                    wide.text(s as u32 * width + 8, 8, &subject.name, 2, [235, 235, 235, 255]);
                }
            }
            if count > 1 {
                writer.frame(&wide.pixels)?;
            }
        }
        writer.close()?;
        for (take, samples) in takes.iter_mut().zip(filmed) {
            take.series[0] = Series { backdrop: plan.backdrops[0].name(), film: Some(fps), samples, pops: Vec::new() };
        }
    }
    Ok(takes)
}

/// A mesh whose material the scene lights (`lit`): a body, not a glow.
fn lit_mesh(vfx: &integra_render::Vfx, mesh: &VfxMesh) -> bool {
    vfx.materials.get(mesh.material as usize).is_some_and(|m| m.light[0] > 0.0)
}

/// A flipbook sprite of smoke or dust the scene lights, giving off no light of its own.
fn lit_sprite(sprite: &VfxSprite) -> bool {
    sprite.lit > 0.0 && sprite.emissive <= 0.0
}

/// A puff, a droplet or a ripple the scene lights, giving off little light of its own.
fn lit_particle(particle: &Particle) -> bool {
    particle.emits < 0.5 && [Sprite::Puff, Sprite::Drop, Sprite::Ripple].iter().any(|s| *s as u32 == particle.sprite)
}
