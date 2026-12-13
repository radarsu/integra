//! Sounds made from recipes: layers of a source (noise of a colour, a tone gliding in pitch with
//! FM, crackles, bubbles) shaped by filters that sweep, an envelope, repeats, a slow random
//! wobble and drive, mixed and normalized. A recipe is data (JSON, as the game writes it):
//!
//! ```json
//! { "length": 0.6, "layers": [
//!   { "source": { "noise": "brown" }, "filter": { "lowpass": [2400, 300] },
//!     "envelope": { "attack": 0.002, "decay": 0.5, "curve": 3 } },
//!   { "source": { "tone": { "wave": "sine", "freq": [110, 40] } },
//!     "envelope": { "decay": 0.35, "curve": 2 }, "gain": 0.8 } ] }
//! ```
//!
//! [`render`] makes one variant of it (a seed: other noise, other crackles, its pitch moved by up
//! to `vary`) at a sample rate. A looping recipe (`loop`: seconds) is made that much longer and
//! its tail folded over its head, so it repeats without a seam. Rendering is plain arithmetic,
//! the same everywhere; it runs once per variant while the game loads.

use integra_math::hash::fnv64;
use integra_math::random::Rng;
use serde::Deserialize;

use crate::mixer::Pcm;

/// A sound to make.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    /// What it is, for whoever edits it.
    #[serde(default)]
    pub note: String,
    /// Seconds.
    pub length: f32,
    /// Two channels, their noise apart (beds of ambience heard all around), rather than one (a
    /// sound placed somewhere).
    #[serde(default)]
    pub stereo: bool,
    /// Seconds of its end folded over its start, so it loops without a seam (0: it does not loop).
    #[serde(default, rename = "loop")]
    pub seamless: f32,
    /// The peak it is normalized to (0..1).
    #[serde(default = "default_peak")]
    pub peak: f32,
    /// How far each variant's pitch is moved, either way (a share: 0.05 is 5%).
    #[serde(default = "default_vary")]
    pub vary: f32,
    pub layers: Vec<Layer>,
}

fn default_peak() -> f32 {
    0.9
}
fn default_vary() -> f32 {
    0.05
}
fn one() -> f32 {
    1.0
}

/// One part of a sound.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    pub source: Source,
    #[serde(default)]
    pub filter: Filter,
    #[serde(default)]
    pub envelope: Envelope,
    #[serde(default = "one")]
    pub gain: f32,
    /// Seconds into the sound it starts, and how long it lasts (to the end if not given; with
    /// `repeat`, each time).
    #[serde(default)]
    pub start: f32,
    #[serde(default)]
    pub length: Option<f32>,
    #[serde(default)]
    pub repeat: Option<Repeat>,
    #[serde(default)]
    pub wobble: Option<Wobble>,
    /// Saturation: 0 clean, more is grittier (any offset it leaves is taken out after).
    #[serde(default)]
    pub drive: f32,
    /// Where it sits between the channels of a stereo sound (-1 left, 1 right).
    #[serde(default)]
    pub pan: f32,
}

/// What sounds.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Noise(Colour),
    Tone(Tone),
    /// Pops at random (fire, gravel, rain, sparks).
    Crackle(Crackle),
    /// Bubbles at random: short tones rising as they burst (water).
    Bubbles(Bubbles),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Colour {
    /// Every frequency alike: hiss.
    White,
    /// Less towards the top, as much per octave: rain, wind, surf.
    Pink,
    /// Much less towards the top: rumble.
    Brown,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tone {
    pub wave: Wave,
    /// Hz.
    pub freq: Sweep,
    #[serde(default)]
    pub fm: Option<Fm>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Wave {
    Sine,
    Triangle,
    Square,
    Saw,
}

/// Frequency modulation: a sine at `ratio` times the tone's frequency moving its phase by `index`
/// radians (bells, zaps, metal).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fm {
    pub ratio: f32,
    pub index: Sweep,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Crackle {
    /// Pops a second, on average.
    pub rate: f32,
    /// Seconds each pop takes to die away.
    #[serde(default = "default_pop")]
    pub decay: f32,
}

fn default_pop() -> f32 {
    0.004
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bubbles {
    /// Bubbles a second, on average, and the range of their pitch (Hz).
    pub rate: f32,
    pub freq: [f32; 2],
    /// Seconds each rings.
    #[serde(default = "default_bubble")]
    pub decay: f32,
}

fn default_bubble() -> f32 {
    0.04
}

/// A value held, or gliding from the first to the second over the layer (exponentially, when
/// both are above zero: as pitch is heard).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Sweep {
    Fixed(f32),
    Glide(f32, f32),
}

impl Sweep {
    /// Its value `u` (0..1) of the way through.
    pub fn at(&self, u: f32) -> f32 {
        match *self {
            Sweep::Fixed(v) => v,
            Sweep::Glide(a, b) if a > 0.0 && b > 0.0 => a * (b / a).powf(u),
            Sweep::Glide(a, b) => a + (b - a) * u,
        }
    }
}

/// Filters, each optional: a low-pass, a high-pass and a band-pass (of width `q`), any of them
/// sweeping.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    #[serde(default)]
    pub lowpass: Option<Sweep>,
    #[serde(default)]
    pub highpass: Option<Sweep>,
    #[serde(default)]
    pub bandpass: Option<Sweep>,
    #[serde(default = "default_q")]
    pub q: f32,
}

fn default_q() -> f32 {
    std::f32::consts::FRAC_1_SQRT_2
}

impl Default for Filter {
    fn default() -> Self {
        Filter { lowpass: None, highpass: None, bandpass: None, q: default_q() }
    }
}

/// How loud over time: up over `attack` (shaped by `rise`: 1 a straight line, higher starts
/// slowly and swells at the end, as a sound played backwards does), held for `hold`, then down to
/// nothing over `decay` (shaped by `curve`: 1 a straight line, higher drops away faster at first,
/// like a ring dying). With no decay it stays up to its end.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    #[serde(default)]
    pub attack: f32,
    #[serde(default = "one")]
    pub rise: f32,
    #[serde(default)]
    pub hold: f32,
    #[serde(default)]
    pub decay: f32,
    #[serde(default = "default_curve")]
    pub curve: f32,
}

fn default_curve() -> f32 {
    2.0
}

impl Default for Envelope {
    fn default() -> Self {
        Envelope { attack: 0.0, rise: 1.0, hold: 0.0, decay: 0.0, curve: default_curve() }
    }
}

impl Envelope {
    /// Its level `t` seconds in.
    pub fn at(&self, t: f32) -> f32 {
        if t < self.attack {
            return (t / self.attack).powf(self.rise);
        }
        let t = t - self.attack - self.hold;
        if t <= 0.0 || self.decay <= 0.0 {
            return 1.0;
        }
        (1.0 - t / self.decay).max(0.0).powf(self.curve)
    }
}

/// The layer again and again: every `every` seconds (moved by up to `jitter` of that either
/// way), `count` times (0: until the sound ends), each `fade` times as loud as the one before,
/// its pitch moved by up to `vary` either way.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Repeat {
    pub every: f32,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub jitter: f32,
    #[serde(default = "one")]
    pub fade: f32,
    #[serde(default)]
    pub vary: f32,
}

/// A slow random wander `rate` times a second: of the gain (down by up to `depth`), the pitch
/// (by up to `depth` octaves either way) or the filters' cutoffs (by up to twice `depth` octaves).
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wobble {
    pub rate: f32,
    pub depth: f32,
    #[serde(default)]
    pub to: Target,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    #[default]
    Gain,
    Pitch,
    Cutoff,
}

impl Recipe {
    /// What is wrong with it, if anything.
    pub fn check(&self) -> Result<(), String> {
        if !(self.length > 0.0 && self.length <= 30.0) {
            return Err(format!("length {} is not within 0..30 seconds", self.length));
        }
        if self.seamless < 0.0 || self.seamless > self.length * 0.5 {
            return Err("`loop` must be at most half its length".into());
        }
        if self.layers.is_empty() {
            return Err("no layers".into());
        }
        for (i, layer) in self.layers.iter().enumerate() {
            let fail = |why: &str| Err(format!("layer {i}: {why}"));
            if layer.start < 0.0 || layer.start >= self.length {
                return fail("starts outside the sound");
            }
            if let Some(r) = &layer.repeat
                && r.every <= 0.001
            {
                return fail("repeats too often");
            }
            match &layer.source {
                Source::Tone(t) if t.freq.at(0.0) <= 0.0 || t.freq.at(1.0) <= 0.0 => {
                    return fail("a tone needs a pitch");
                }
                Source::Crackle(c) if c.rate <= 0.0 || c.decay <= 0.0 => {
                    return fail("crackle needs a rate and a decay");
                }
                Source::Bubbles(b) if b.rate <= 0.0 || b.freq[0] <= 0.0 || b.freq[1] < b.freq[0] => {
                    return fail("bubbles need a rate and a rising range of pitch");
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Whether it is made to loop.
    pub fn loops(&self) -> bool {
        self.seamless > 0.0
    }
}

/// Make variant `seed` of `recipe` at `rate` samples a second.
pub fn render(recipe: &Recipe, seed: u64, rate: f32) -> Pcm {
    let mut render = Render::new(recipe.clone(), seed, rate);
    while !render.step(4096) {}
    render.finish().expect("rendered")
}

/// An incremental render. Each [`step`](Self::step) synthesizes or finishes at most that many
/// sample frames; the caller can yield between steps without resetting oscillators, noise or
/// filters. Normalization and loop folding share the same bounded work budget.
pub struct Render {
    recipe: Recipe,
    rate: f32,
    jobs: Vec<Job>,
    job: usize,
    sounding: Option<Sounding>,
    out: Vec<Vec<f32>>,
    stage: Stage,
    at: usize,
    fold: usize,
    keep: usize,
    peak: f32,
    data: Vec<f32>,
}

struct Job {
    layer: usize,
    offset: usize,
    len: usize,
    pitch: f32,
    seed: u64,
    gain: [f32; 2],
    channels: u8,
}

#[derive(Clone, Copy)]
enum Stage {
    Sound,
    Fold,
    Peak,
    Pack,
    Done,
}

impl Render {
    pub fn new(recipe: Recipe, seed: u64, rate: f32) -> Render {
        let mut dice = Rng::seeded(seed);
        let pitch = 1.0 + recipe.vary * dice.signed();
        let fold = recipe.seamless.clamp(0.0, recipe.length * 0.5);
        let total = (((recipe.length + fold) * rate).ceil() as usize).max(1);
        let fold = if fold > 0.0 { ((fold * rate) as usize).min(total / 2).max(1) } else { 0 };
        let keep = total - fold;
        let channels = if recipe.stereo { 2 } else { 1 };
        let mut jobs = Vec::new();
        for (index, layer) in recipe.layers.iter().enumerate() {
            let seed = dice.next_u64() ^ fnv64(index.to_string().as_bytes());
            let first = (layer.start * rate) as usize;
            if first >= total {
                continue;
            }
            let mut dice = Rng::seeded(seed);
            let mut times = Vec::new();
            match layer.repeat {
                Some(r) => {
                    let mut at = layer.start;
                    let mut gain = 1.0;
                    while ((at * rate) as usize) < total && (r.count == 0 || times.len() < r.count as usize) {
                        times.push(((at.max(0.0) * rate) as usize, gain, pitch * (1.0 + r.vary * dice.signed())));
                        at += r.every * (1.0 + r.jitter * dice.signed());
                        gain *= r.fade;
                        if times.len() > 10_000 {
                            break;
                        }
                    }
                }
                None => times.push((first, 1.0, pitch)),
            }
            let each = layer.length.or(layer.repeat.map(|r| r.every)).map(|l| (l * rate) as usize);
            let theta = (layer.pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
            let (pl, pr) = (theta.cos() * std::f32::consts::SQRT_2, theta.sin() * std::f32::consts::SQRT_2);
            for (n, &(offset, gain, pitch)) in times.iter().enumerate() {
                let len = each.unwrap_or(total).min(total - offset.min(total));
                if len == 0 {
                    continue;
                }
                let gain = gain * layer.gain;
                let seed = seed.wrapping_add((n as u64).wrapping_mul(0x632B_E59B_D9B4_E019));
                if channels == 2 && !matches!(layer.source, Source::Tone(_)) {
                    jobs.push(Job { layer: index, offset, len, pitch, seed, gain: [gain * pl, 0.0], channels: 1 });
                    jobs.push(Job {
                        layer: index,
                        offset,
                        len,
                        pitch,
                        seed: seed ^ 0xA5A5_5A5A,
                        gain: [0.0, gain * pr],
                        channels: 2,
                    });
                } else {
                    jobs.push(Job {
                        layer: index,
                        offset,
                        len,
                        pitch,
                        seed,
                        gain: if channels == 2 { [gain * pl, gain * pr] } else { [gain, 0.0] },
                        channels: if channels == 2 { 3 } else { 1 },
                    });
                }
            }
        }
        Render {
            recipe,
            rate,
            jobs,
            job: 0,
            sounding: None,
            out: vec![vec![0.0; total]; channels],
            stage: Stage::Sound,
            at: 0,
            fold,
            keep,
            peak: 0.0,
            data: Vec::with_capacity(keep * channels),
        }
    }

    /// Whether the PCM is complete. A zero budget performs no work.
    pub fn step(&mut self, mut frames: usize) -> bool {
        while frames > 0 {
            match self.stage {
                Stage::Sound => {
                    let Some(job) = self.jobs.get(self.job) else {
                        self.stage = Stage::Fold;
                        self.at = 0;
                        continue;
                    };
                    let layer = &self.recipe.layers[job.layer];
                    let sounding = self
                        .sounding
                        .get_or_insert_with(|| Sounding::new(layer, job.len, self.rate, job.seed, job.pitch));
                    let end = (self.at + frames.min(job.len - self.at)).min(job.len);
                    for i in self.at..end {
                        let sample = sounding.sample(layer, i);
                        for ch in 0..self.out.len() {
                            if job.channels & (1 << ch) != 0 {
                                self.out[ch][job.offset + i] += sample * job.gain[ch];
                            }
                        }
                    }
                    frames -= end - self.at;
                    self.at = end;
                    if self.at == job.len {
                        self.job += 1;
                        self.at = 0;
                        self.sounding = None;
                    }
                }
                Stage::Fold => {
                    let end = self.at + frames.min(self.fold - self.at);
                    for i in self.at..end {
                        let a = (i as f32 + 0.5) / self.fold as f32 * std::f32::consts::FRAC_PI_2;
                        for ch in &mut self.out {
                            ch[i] = ch[i] * a.sin() + ch[self.keep + i] * a.cos();
                        }
                    }
                    frames -= end - self.at;
                    self.at = end;
                    if self.at == self.fold {
                        self.stage = Stage::Peak;
                        self.at = 0;
                    }
                }
                Stage::Peak => {
                    let end = self.at + frames.min(self.keep - self.at);
                    for ch in &self.out {
                        for sample in &ch[self.at..end] {
                            self.peak = self.peak.max(sample.abs());
                        }
                    }
                    frames -= end - self.at;
                    self.at = end;
                    if self.at == self.keep {
                        self.stage = Stage::Pack;
                        self.at = 0;
                    }
                }
                Stage::Pack => {
                    let scale = if self.peak > 1e-9 { self.recipe.peak.clamp(0.0, 1.0) / self.peak } else { 0.0 };
                    let end = self.at + frames.min(self.keep - self.at);
                    for i in self.at..end {
                        for ch in &self.out {
                            self.data.push(ch[i] * scale);
                        }
                    }
                    frames -= end - self.at;
                    self.at = end;
                    if self.at == self.keep {
                        self.stage = Stage::Done;
                    }
                }
                Stage::Done => return true,
            }
        }
        matches!(self.stage, Stage::Done)
    }

    /// Consume a completed render. An unfinished render has no PCM yet.
    pub fn finish(self) -> Option<Pcm> {
        matches!(self.stage, Stage::Done).then_some(Pcm {
            channels: self.out.len() as u8,
            rate: self.rate,
            data: self.data,
        })
    }
}

struct Sounding {
    dice: Rng,
    noise: Noise,
    wander: Wander,
    osc: f32,
    modulator: f32,
    pops: [(f32, f32); 12],
    bubbles: [Bubble; 8],
    lowpass: Svf,
    highpass: Svf,
    bandpass: Svf,
    rate: f32,
    len: usize,
    pitch: f32,
    fade: usize,
    drive: f32,
    drive_norm: f32,
    block: f32,
    dc_in: f32,
    dc_out: f32,
    nyquist: f32,
}

impl Sounding {
    fn new(layer: &Layer, len: usize, rate: f32, seed: u64, pitch: f32) -> Sounding {
        let mut dice = Rng::seeded(seed);
        let wander = Wander::new(dice.next_u64());
        let drive = layer.drive.max(0.0);
        Sounding {
            dice,
            noise: Noise::default(),
            wander,
            osc: 0.0,
            modulator: 0.0,
            pops: [(0.0, 0.0); 12],
            bubbles: [Bubble::default(); 8],
            lowpass: Svf::default(),
            highpass: Svf::default(),
            bandpass: Svf::default(),
            rate,
            len,
            pitch,
            fade: ((0.003 * rate) as usize).clamp(1, len),
            drive,
            drive_norm: if drive > 0.0 { 1.0 / (1.0 + drive).tanh() } else { 1.0 },
            block: 1.0 - std::f32::consts::TAU * 10.0 / rate,
            dc_in: 0.0,
            dc_out: 0.0,
            nyquist: rate * 0.45,
        }
    }

    fn sample(&mut self, layer: &Layer, i: usize) -> f32 {
        let span = self.len as f32;
        let t = i as f32 / self.rate;
        let u = i as f32 / span;
        let wobble = layer.wobble;
        let filter = &layer.filter;
        let w = wobble.map_or(0.0, |w| self.wander.at(t * w.rate));
        let (gain_mod, pitch_mod, cutoff_mod) = match wobble {
            Some(Wobble { depth, to: Target::Gain, .. }) => (1.0 - depth * (0.5 + 0.5 * w), 1.0, 1.0),
            Some(Wobble { depth, to: Target::Pitch, .. }) => (1.0, (depth * w).exp2(), 1.0),
            Some(Wobble { depth, to: Target::Cutoff, .. }) => (1.0, 1.0, (2.0 * depth * w).exp2()),
            None => (1.0, 1.0, 1.0),
        };
        let mut s = match &layer.source {
            Source::Noise(colour) => self.noise.next(*colour, &mut self.dice),
            Source::Tone(tone) => {
                let f = (tone.freq.at(u) * self.pitch * pitch_mod).min(self.nyquist);
                let dt = f / self.rate;
                let phase = match &tone.fm {
                    Some(fm) => {
                        self.modulator = (self.modulator + dt * fm.ratio).fract();
                        let index = fm.index.at(u);
                        (self.osc + index * (self.modulator * std::f32::consts::TAU).sin() / std::f32::consts::TAU)
                            .rem_euclid(1.0)
                    }
                    None => self.osc,
                };
                let v = wave(tone.wave, phase, dt);
                self.osc = (self.osc + dt).fract();
                v
            }
            Source::Crackle(c) => {
                if self.dice.unit() < c.rate / self.rate
                    && let Some(slot) = self.pops.iter_mut().find(|p| p.0 < 1e-3)
                {
                    let decay = c.decay * (0.5 + self.dice.unit());
                    *slot = (self.dice.unit().powi(3) * 0.9 + 0.1, (-1.0 / (decay * self.rate)).exp());
                }
                let mut level = 0.0;
                for p in &mut self.pops {
                    level += p.0;
                    p.0 *= p.1;
                }
                self.dice.signed() * level
            }
            Source::Bubbles(b) => {
                if self.dice.unit() < b.rate / self.rate
                    && let Some(slot) = self.bubbles.iter_mut().find(|p| p.level < 1e-3)
                {
                    let decay = b.decay * (0.5 + self.dice.unit());
                    *slot = Bubble {
                        level: 0.3 + 0.7 * self.dice.unit(),
                        keep: (-1.0 / (decay * self.rate)).exp(),
                        freq: self.dice.range(b.freq[0], b.freq[1]) * self.pitch,
                        rise: 1.0 + 2.5 / (decay * self.rate),
                        phase: 0.0,
                    };
                }
                let mut v = 0.0;
                for p in &mut self.bubbles {
                    if p.level >= 1e-3 {
                        v += p.level * (p.phase * std::f32::consts::TAU).sin();
                        p.phase = (p.phase + p.freq.min(self.nyquist) / self.rate).fract();
                        p.freq *= p.rise;
                        p.level *= p.keep;
                    }
                }
                v
            }
        };
        if i % 16 == 0 {
            if let Some(f) = filter.lowpass {
                self.lowpass.tune(f.at(u) * cutoff_mod, filter.q, self.rate);
            }
            if let Some(f) = filter.highpass {
                self.highpass.tune(f.at(u) * cutoff_mod, filter.q, self.rate);
            }
            if let Some(f) = filter.bandpass {
                self.bandpass.tune(f.at(u) * cutoff_mod, filter.q, self.rate);
            }
        }
        if filter.highpass.is_some() {
            s = self.highpass.run(s).2;
        }
        if filter.lowpass.is_some() {
            s = self.lowpass.run(s).0;
        }
        if filter.bandpass.is_some() {
            s = self.bandpass.run(s).1 * self.bandpass.k;
        }
        if self.drive > 0.0 {
            let driven = (s * (1.0 + self.drive)).tanh() * self.drive_norm;
            self.dc_out = driven - self.dc_in + self.block * self.dc_out;
            self.dc_in = driven;
            s = self.dc_out;
        }
        let edge = if i + self.fade > self.len { (self.len - i) as f32 / self.fade as f32 } else { 1.0 };
        s * layer.envelope.at(t) * gain_mod * edge
    }
}

/// A band-limited oscillator at `phase` (0..1) stepping `dt` a sample.
fn wave(wave: Wave, phase: f32, dt: f32) -> f32 {
    match wave {
        Wave::Sine => (phase * std::f32::consts::TAU).sin(),
        Wave::Triangle => 4.0 * (phase - 0.5).abs() - 1.0,
        Wave::Saw => 2.0 * phase - 1.0 - blep(phase, dt),
        Wave::Square => {
            let v = if phase < 0.5 { 1.0 } else { -1.0 };
            v + blep(phase, dt) - blep((phase + 0.5).fract(), dt)
        }
    }
}

/// The polynomial correction that keeps a jump in a waveform from aliasing.
fn blep(t: f32, dt: f32) -> f32 {
    if dt <= 0.0 {
        0.0
    } else if t < dt {
        let t = t / dt;
        t + t - t * t - 1.0
    } else if t > 1.0 - dt {
        let t = (t - 1.0) / dt;
        t * t + t + t + 1.0
    } else {
        0.0
    }
}

/// Noise of every colour, about equally loud.
#[derive(Default)]
struct Noise {
    pink: [f32; 3],
    brown: f32,
}

impl Noise {
    fn next(&mut self, colour: Colour, dice: &mut Rng) -> f32 {
        let white = dice.signed();
        match colour {
            Colour::White => white,
            Colour::Pink => {
                // Paul Kellet's economy filter.
                let b = &mut self.pink;
                b[0] = 0.99765 * b[0] + white * 0.099_046;
                b[1] = 0.96300 * b[1] + white * 0.296_516_4;
                b[2] = 0.57000 * b[2] + white * 1.052_691_3;
                (b[0] + b[1] + b[2] + white * 0.1848) * 0.3
            }
            Colour::Brown => {
                self.brown = (self.brown + 0.02 * white) / 1.02;
                self.brown * 6.0
            }
        }
    }
}

/// Smooth random values (-1..1), one a unit of time, eased between.
struct Wander {
    seed: u64,
}

impl Wander {
    fn new(seed: u64) -> Wander {
        Wander { seed }
    }

    fn value(&self, k: i64) -> f32 {
        Rng::seeded(self.seed ^ (k as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)).signed()
    }

    fn at(&self, x: f32) -> f32 {
        let k = x.floor();
        let f = x - k;
        let s = f * f * (3.0 - 2.0 * f);
        let k = k as i64;
        self.value(k) * (1.0 - s) + self.value(k + 1) * s
    }
}

#[derive(Clone, Copy, Default)]
struct Bubble {
    level: f32,
    keep: f32,
    freq: f32,
    rise: f32,
    phase: f32,
}

/// A state-variable filter (topology-preserving): low-, band- and high-pass at once.
#[derive(Default)]
struct Svf {
    a1: f32,
    a2: f32,
    a3: f32,
    k: f32,
    ic1: f32,
    ic2: f32,
}

impl Svf {
    fn tune(&mut self, cutoff: f32, q: f32, rate: f32) {
        let f = cutoff.clamp(10.0, rate * 0.45);
        let g = (std::f32::consts::PI * f / rate).tan();
        self.k = 1.0 / q.max(0.05);
        self.a1 = 1.0 / (1.0 + g * (g + self.k));
        self.a2 = g * self.a1;
        self.a3 = g * self.a2;
    }

    /// (low, band, high).
    fn run(&mut self, x: f32) -> (f32, f32, f32) {
        let v3 = x - self.ic2;
        let v1 = self.a1 * self.ic1 + self.a2 * v3;
        let v2 = self.ic2 + self.a2 * self.ic1 + self.a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        (v2, v1, x - self.k * v1 - v2)
    }
}
