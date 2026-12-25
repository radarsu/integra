//! The real-time mixer: what runs on the audio thread. It is given samples ([`Mixer::load`]) and
//! commands ([`Mixer::apply`], see [`command`](crate::command)) and renders stereo
//! ([`Mixer::render`]), [`BLOCK`] frames at a time. A sample is held until it is let go
//! ([`Mixer::unload`], the `UNLOAD` command): its voices fade out, none starts on it again, and
//! once the last of them has ended its PCM is dropped as the next sample is loaded, whose memory
//! it then is (in a browser: a WebAssembly memory never shrinks).
//!
//! 1. **Voices** (up to [`VOICES`]): each reads its sample at its playback rate with cubic
//!    (Catmull-Rom) interpolation, looping or ending. A voice placed in space is then filtered (two
//!    one-pole low-passes, 12 dB an octave: air, walls), and each ear hears that at its own delay (a
//!    short ring buffer read between frames: the interaural difference) and with its own share of
//!    the highs (one pole and one zero: the head's shadow); a stereo sample (a bed of ambience) is
//!    heard as made, at its gains. Gains, rate, delays, filters and the reverb send move towards the
//!    values last sent over about [`GLIDE`] seconds, block by block and linearly within each, so a
//!    voice moving every frame neither steps nor clicks; starting and stopping fade (a one-shot
//!    starts at once, its attack intact).
//! 2. **Buses** scale their voices (volume, ducking: eased the same way). A bus *in the world*
//!    sends its voices into the world's mix (and the reverb, by each voice's send); any other
//!    (the interface) into a mix the world's effects never touch.
//! 3. **Reverb**: an eight-line feedback delay network (Householder feedback, damped in the
//!    loop, its decay time set as RT60), added to the world's mix. What goes into it is delayed a
//!    little and smeared by four all-passes ([`DIFFUSERS`]): without them the first tenths of a
//!    second are single echoes, which a clash of steel makes heard as grains.
//! 4. **The world filter**: a low-pass and gain over the world's mix (time slowed, a dream).
//! 5. **The limiter** ([`Limiter`]): the sum of both mixes kept under [`CEILING`], looking
//!    [`LOOKAHEAD`] seconds ahead so it turns down smoothly before a peak arrives rather than at
//!    it, and letting go over about [`RELEASE`]; then the master volume.
//!
//! It neither allocates nor frees while it renders and follows commands: everything is sized when
//! it is made or a sample is loaded, and a sample let go is freed as another is loaded.

use crate::command::{self, Params};
use crate::spatial::HEAD_HZ;

/// Voices mixed at once at most.
pub const VOICES: usize = 64;
/// Buses.
pub const BUSES: usize = 8;
/// Frames rendered at a time (a Web Audio render quantum).
pub const BLOCK: usize = 128;
/// Seconds a parameter takes to get most of the way to a new value.
pub const GLIDE: f32 = 0.012;
/// The peak the output is limited to.
pub const CEILING: f32 = 0.95;
/// Seconds the limiter looks ahead (and so delays the whole mix).
pub const LOOKAHEAD: f32 = 0.005;
/// Seconds the limiter takes to let go most of the way after a peak.
pub const RELEASE: f32 = 0.15;
/// Frames of an ear's delay line (a power of two; the most it delays is one less).
const RING: usize = 64;

/// Sampled sound: `channels` interleaved (1 or 2), at `rate` frames a second.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pcm {
    pub channels: u8,
    pub rate: f32,
    pub data: Vec<f32>,
}

impl Pcm {
    pub fn frames(&self) -> usize {
        self.data.len() / self.channels.max(1) as usize
    }

    pub fn seconds(&self) -> f32 {
        self.frames() as f32 / self.rate.max(1.0)
    }
}

/// A value easing towards a target, block by block.
#[derive(Clone, Copy, Debug, Default)]
struct Ramp {
    now: f32,
    target: f32,
}

impl Ramp {
    fn at(v: f32) -> Ramp {
        Ramp { now: v, target: v }
    }

    fn set(&mut self, target: f32) {
        if target.is_finite() {
            self.target = target;
        }
    }

    /// Move `k` of the way to the target over `n` frames: the value at the start and the step a
    /// frame.
    fn step(&mut self, k: f32, n: usize) -> (f32, f32) {
        let start = self.now;
        let mut end = start + (self.target - start) * k;
        if (end - self.target).abs() <= 1e-6 * self.target.abs().max(1e-3) {
            end = self.target;
        }
        self.now = end;
        (start, (end - start) / n as f32)
    }

    fn settled(&self) -> bool {
        self.now == self.target
    }
}

#[derive(Clone)]
struct Voice {
    active: bool,
    sample: u32,
    bus: u8,
    looping: bool,
    spatial: bool,
    /// Frames into the sample.
    pos: f64,
    rate: Ramp,
    gain: [Ramp; 2],
    send: Ramp,
    /// The low-pass's coefficient (1: open), and its two stages.
    coef: Ramp,
    lp: [f32; 2],
    /// Each ear's delay in frames, and its share of the highs.
    delay: [Ramp; 2],
    highs: [Ramp; 2],
    ring: [f32; RING],
    write: usize,
    /// What each ear hears under [`HEAD_HZ`].
    lows: [f32; 2],
    /// Fading: level and step a frame (rising or falling; at 0 falling, it ends).
    env: f32,
    env_step: f32,
}

impl Default for Voice {
    fn default() -> Self {
        Voice {
            active: false,
            sample: 0,
            bus: 0,
            looping: false,
            spatial: false,
            pos: 0.0,
            rate: Ramp::at(1.0),
            gain: [Ramp::default(); 2],
            send: Ramp::default(),
            coef: Ramp::at(1.0),
            lp: [0.0; 2],
            delay: [Ramp::default(); 2],
            highs: [Ramp::at(1.0); 2],
            ring: [0.0; RING],
            write: 0,
            lows: [0.0; 2],
            env: 1.0,
            env_step: 0.0,
        }
    }
}

#[derive(Clone, Copy)]
struct Bus {
    gain: Ramp,
    world: bool,
}

/// What the mixer has been doing, for a stats panel.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MixStats {
    /// Voices playing.
    pub voices: u32,
    /// The highest peak since last asked, before the limiter, and the most it turned down (a gain).
    pub peak: f32,
    pub limited: f32,
}

pub struct Mixer {
    rate: f32,
    samples: Vec<Option<Pcm>>,
    /// Samples let go ([`Mixer::unload`]), each once: dropped as another is loaded and no voice
    /// reads them any more. It has room for every sample.
    unloading: Vec<u32>,
    voices: Vec<Voice>,
    buses: [Bus; BUSES],
    world_cutoff: Ramp,
    world_gain: Ramp,
    world_filter: [Svf; 2],
    reverb: Reverb,
    master: Ramp,
    limiter: Limiter,
    /// How far a ramp moves in a full block.
    glide: f32,
    /// The one-pole coefficient of [`HEAD_HZ`].
    head: f32,
    world: [[f32; BLOCK]; 2],
    flat: [[f32; BLOCK]; 2],
    send: [f32; BLOCK],
    stats: MixStats,
}

impl Mixer {
    /// A mixer rendering at `rate` frames a second.
    pub fn new(rate: f32) -> Mixer {
        let rate = if rate.is_finite() && rate >= 8000.0 { rate } else { 48_000.0 };
        Mixer {
            rate,
            samples: Vec::new(),
            unloading: Vec::new(),
            voices: vec![Voice::default(); VOICES],
            buses: [Bus { gain: Ramp::at(1.0), world: true }; BUSES],
            world_cutoff: Ramp::at(crate::spatial::OPEN),
            world_gain: Ramp::at(1.0),
            world_filter: [Svf::default(), Svf::default()],
            reverb: Reverb::new(rate),
            master: Ramp::at(1.0),
            limiter: Limiter::new(rate, CEILING),
            glide: 1.0 - (-(BLOCK as f32) / (GLIDE * rate)).exp(),
            head: one_pole(HEAD_HZ, rate),
            world: [[0.0; BLOCK]; 2],
            flat: [[0.0; BLOCK]; 2],
            send: [0.0; BLOCK],
            stats: MixStats { limited: 1.0, ..MixStats::default() },
        }
    }

    pub fn rate(&self) -> f32 {
        self.rate
    }

    /// Keep `pcm` as sample `id` (any voice playing what was there stops).
    pub fn load(&mut self, id: u32, pcm: Pcm) {
        self.drop_unloaded();
        let id = id as usize;
        if id >= self.samples.len() {
            self.samples.resize(id + 1, None);
            self.unloading.reserve(self.samples.len() - self.unloading.len());
        }
        for v in self.voices.iter_mut().filter(|v| v.active && v.sample as usize == id) {
            v.active = false;
        }
        self.unloading.retain(|&u| u as usize != id);
        self.samples[id] = (pcm.channels == 1 || pcm.channels == 2).then_some(pcm);
    }

    /// Let sample `id` go: every voice playing it fades out over `fade` seconds (stops at once for
    /// 0; one fading out already keeps its own fade), none starts on it from now on, and its PCM is
    /// dropped as the next sample is loaded, if no voice reads it by then. Nothing for a sample it
    /// does not have; loaded again, it is the new one's.
    pub fn unload(&mut self, id: u32, fade: f32) {
        if !self.has(id) {
            return;
        }
        let rate = self.rate;
        for v in self.voices.iter_mut().filter(|v| v.active && v.sample == id && v.env_step >= 0.0) {
            fade_out(v, fade, rate);
        }
        self.unloading.push(id);
    }

    /// Drop every sample let go that no voice reads any more.
    fn drop_unloaded(&mut self) {
        let (voices, samples) = (&self.voices, &mut self.samples);
        self.unloading.retain(|&id| {
            let read = voices.iter().any(|v| v.active && v.sample == id);
            if !read && let Some(sample) = samples.get_mut(id as usize) {
                *sample = None;
            }
            read
        });
    }

    /// Room for sample `id`, `frames` long, to be written in place (the audio thread's way in:
    /// [`worklet`](crate::worklet)).
    pub fn reserve(&mut self, id: u32, channels: u8, frames: usize, rate: f32) -> Option<&mut [f32]> {
        // Before this one's memory is asked for, so it may be theirs.
        self.drop_unloaded();
        self.load(id, Pcm { channels, rate, data: vec![0.0; frames * channels as usize] });
        self.samples.get_mut(id as usize)?.as_mut().map(|p| p.data.as_mut_slice())
    }

    /// Whether it has sample `id` to play (not one let go, even while its voices fade out).
    pub fn has(&self, id: u32) -> bool {
        self.samples.get(id as usize).is_some_and(Option::is_some) && !self.unloading.contains(&id)
    }

    /// What it has been doing since last asked.
    pub fn take_stats(&mut self) -> MixStats {
        let s = self.stats;
        self.stats.peak = 0.0;
        self.stats.limited = 1.0;
        s
    }

    /// Carry out `words` (see [`command`](crate::command)); stops at anything malformed.
    pub fn apply(&mut self, words: &[u32]) {
        let f = |w: u32| f32::from_bits(w);
        let mut i = 0;
        while i < words.len() {
            let rest = &words[i + 1..];
            let used = match words[i] {
                command::PLAY if rest.len() >= 6 + command::PARAMS => {
                    let Some(p) = Params::read(&rest[6..]) else { return };
                    self.play(rest[0], rest[1], rest[2], rest[3], f(rest[4]), f(rest[5]), &p);
                    6 + command::PARAMS
                }
                command::SET if rest.len() > command::PARAMS => {
                    let Some(p) = Params::read(&rest[1..]) else { return };
                    if let Some(v) = self.voices.get_mut(rest[0] as usize).filter(|v| v.active) {
                        set(v, &p, self.rate);
                    }
                    1 + command::PARAMS
                }
                command::STOP if rest.len() >= 2 => {
                    let rate = self.rate;
                    if let Some(v) = self.voices.get_mut(rest[0] as usize).filter(|v| v.active) {
                        fade_out(v, f(rest[1]), rate);
                    }
                    2
                }
                command::BUS if rest.len() >= 3 => {
                    if let Some(b) = self.buses.get_mut(rest[0] as usize) {
                        b.gain.set(f(rest[1]).max(0.0));
                        b.world = rest[2] != 0;
                    }
                    3
                }
                command::WORLD if rest.len() >= 2 => {
                    self.world_cutoff.set(f(rest[0]).clamp(40.0, crate::spatial::OPEN));
                    self.world_gain.set(f(rest[1]).max(0.0));
                    2
                }
                command::REVERB if rest.len() >= 3 => {
                    self.reverb.set(f(rest[0]), f(rest[1]), f(rest[2]));
                    3
                }
                command::MASTER if !rest.is_empty() => {
                    self.master.set(f(rest[0]).max(0.0));
                    1
                }
                command::HUSH if !rest.is_empty() => {
                    let (fade, rate) = (f(rest[0]), self.rate);
                    for v in self.voices.iter_mut().filter(|v| v.active) {
                        fade_out(v, fade, rate);
                    }
                    1
                }
                command::UNLOAD if rest.len() >= 2 => {
                    self.unload(rest[0], f(rest[1]));
                    2
                }
                _ => return,
            };
            i += 1 + used;
        }
    }

    #[allow(clippy::too_many_arguments)] // a PLAY command's fields, as they come
    fn play(&mut self, slot: u32, sample: u32, bus: u32, flags: u32, offset: f32, fade_in: f32, p: &Params) {
        let rate = self.rate;
        if !self.has(sample) {
            return;
        }
        let Some(pcm) = self.samples.get(sample as usize).and_then(Option::as_ref) else { return };
        let Some(v) = self.voices.get_mut(slot as usize) else { return };
        let frames = pcm.frames() as f64;
        *v = Voice {
            active: true,
            sample,
            bus: (bus as usize).min(BUSES - 1) as u8,
            looping: flags & command::LOOP != 0,
            spatial: flags & command::SPATIAL != 0,
            pos: if frames > 0.0 { (offset.max(0.0) as f64) % frames } else { 0.0 },
            ..Voice::default()
        };
        set(v, p, rate);
        // A new voice starts where it was sent, not gliding there.
        v.rate = Ramp::at(v.rate.target);
        v.gain = v.gain.map(|g| Ramp::at(g.target));
        v.send = Ramp::at(v.send.target);
        v.coef = Ramp::at(v.coef.target);
        v.delay = v.delay.map(|d| Ramp::at(d.target));
        v.highs = v.highs.map(|h| Ramp::at(h.target));
        if fade_in > 0.0 {
            v.env = 0.0;
            v.env_step = 1.0 / (fade_in * rate);
        }
    }

    /// Render `left.len()` frames into `left` and `right` (the same length).
    pub fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        let mut at = 0;
        while at < n {
            let len = (n - at).min(BLOCK);
            self.block(&mut left[at..at + len], &mut right[at..at + len]);
            at += len;
        }
    }

    fn block(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len();
        let k = if n == BLOCK { self.glide } else { 1.0 - (-(n as f32) / (GLIDE * self.rate)).exp() };
        for buf in self.world.iter_mut().chain(self.flat.iter_mut()) {
            buf[..n].fill(0.0);
        }
        self.send[..n].fill(0.0);
        let buses: [(f32, f32, bool); BUSES] = std::array::from_fn(|b| {
            let (g, dg) = self.buses[b].gain.step(k, n);
            (g, dg, self.buses[b].world)
        });
        let mut playing = 0;
        for v in self.voices.iter_mut().filter(|v| v.active) {
            let Some(pcm) = self.samples.get(v.sample as usize).and_then(Option::as_ref) else {
                v.active = false;
                continue;
            };
            playing += 1;
            let (g, dg, world) = buses[v.bus as usize];
            let out = if world { &mut self.world } else { &mut self.flat };
            voice(v, pcm, n, k, self.head, (g, dg), out, if world { Some(&mut self.send) } else { None });
        }
        self.stats.voices = playing;

        // The world: its reverb, then its filter.
        let [wl, wr] = &mut self.world;
        self.reverb.run(&self.send[..n], &mut wl[..n], &mut wr[..n], k);
        let (cutoff, _) = self.world_cutoff.step(k, n);
        let (gain, dgain) = self.world_gain.step(k, n);
        let open = cutoff >= 19_500.0 && self.world_cutoff.settled();
        if !open {
            for (f, ch) in self.world_filter.iter_mut().zip([&mut *wl, &mut *wr]) {
                f.tune(cutoff, 0.75, self.rate);
                for s in &mut ch[..n] {
                    *s = f.low(*s);
                }
            }
        }
        // Both mixes, limited, at the master volume.
        let (mut master, dmaster) = self.master.step(k, n);
        let mut g = gain;
        for i in 0..n {
            let l = self.world[0][i] * g + self.flat[0][i];
            let r = self.world[1][i] * g + self.flat[1][i];
            g += dgain;
            self.stats.peak = self.stats.peak.max(l.abs().max(r.abs()));
            let (l, r, limit) = self.limiter.run(l, r);
            self.stats.limited = self.stats.limited.min(limit);
            left[i] = l * master;
            right[i] = r * master;
            master += dmaster;
        }
    }
}

/// A look-ahead peak limiter: the stereo signal through it comes out [`Limiter::delay`] frames
/// late, never above its ceiling, its gain moving smoothly.
///
/// Each frame's peak says what gain it needs. The least needed over the look-ahead window (a
/// sliding minimum), let go slowly over [`RELEASE`] when it rises, is averaged over the window
/// once more (a moving average): by the time a peak leaves the delay the gain has glided down
/// to what it needs, and it never steps. Its buffers are sized when it is made; running it
/// allocates nothing.
pub struct Limiter {
    ceiling: f32,
    window: usize,
    /// The signal delayed by one frame less than the window.
    delay: Vec<[f32; 2]>,
    delay_at: usize,
    /// The sliding minimum: (frame, gain needed), rising from front to back, a ring.
    mins: Vec<(u64, f32)>,
    head: usize,
    len: usize,
    frame: u64,
    held: f32,
    release: f32,
    /// The moving average's window, and its sum.
    smooth: Vec<f32>,
    smooth_at: usize,
    sum: f64,
}

impl Limiter {
    /// A limiter at `rate` frames a second, keeping peaks under `ceiling`.
    pub fn new(rate: f32, ceiling: f32) -> Limiter {
        let window = ((LOOKAHEAD * rate) as usize).max(2);
        Limiter {
            ceiling,
            window,
            delay: vec![[0.0; 2]; window - 1],
            delay_at: 0,
            mins: vec![(0, 1.0); window],
            head: 0,
            len: 0,
            frame: 0,
            held: 1.0,
            release: (-1.0 / (RELEASE * rate)).exp(),
            smooth: vec![1.0; window],
            smooth_at: 0,
            sum: window as f64,
        }
    }

    /// Frames the signal comes out late.
    pub fn delay(&self) -> usize {
        self.window - 1
    }

    /// One frame in; the frame [`Limiter::delay`] frames ago out, limited, and the gain it got.
    #[inline]
    pub fn run(&mut self, l: f32, r: f32) -> (f32, f32, f32) {
        let peak = l.abs().max(r.abs());
        let need = if peak > self.ceiling { self.ceiling / peak } else { 1.0 };
        let cap = self.window;
        let wrap = |i: usize| if i >= cap { i - cap } else { i };
        // The sliding minimum: drop what has left the window (at most one frame a frame), then
        // what the new frame undercuts, before it goes in: the ring then never holds more than
        // the window.
        if self.len > 0 && self.mins[self.head].0 + cap as u64 <= self.frame {
            self.head = wrap(self.head + 1);
            self.len -= 1;
        }
        while self.len > 0 && self.mins[wrap(self.head + self.len - 1)].1 >= need {
            self.len -= 1;
        }
        self.mins[wrap(self.head + self.len)] = (self.frame, need);
        self.len += 1;
        let least = self.mins[self.head].1;
        self.frame += 1;
        // Down at once, back up slowly; then averaged over the window.
        self.held = if least < self.held { least } else { least + (self.held - least) * self.release };
        self.sum += (self.held - self.smooth[self.smooth_at]) as f64;
        self.smooth[self.smooth_at] = self.held;
        self.smooth_at = wrap(self.smooth_at + 1);
        let gain = ((self.sum / cap as f64) as f32).min(1.0);
        let [dl, dr] = std::mem::replace(&mut self.delay[self.delay_at], [l, r]);
        self.delay_at += 1;
        if self.delay_at == self.delay.len() {
            self.delay_at = 0;
        }
        (dl * gain, dr * gain, gain)
    }
}

/// Send `v` towards `p`.
fn set(v: &mut Voice, p: &Params, rate: f32) {
    v.rate.set(p.rate.clamp(0.0, 8.0));
    for e in 0..2 {
        v.gain[e].set(p.gain[e].max(0.0));
        v.delay[e].set((p.delay[e] * rate).clamp(0.0, (RING - 2) as f32));
        v.highs[e].set(p.highs[e].max(0.0));
    }
    v.coef.set(one_pole(p.cutoff, rate));
    v.send.set(p.send.max(0.0));
}

fn fade_out(v: &mut Voice, seconds: f32, rate: f32) {
    if seconds <= 0.0 {
        v.active = false;
    } else {
        v.env_step = -(v.env.max(0.01)) / (seconds * rate);
    }
}

/// A one-pole low-pass's coefficient for `cutoff` (1: no filtering at all, at the top of hearing).
fn one_pole(cutoff: f32, rate: f32) -> f32 {
    if cutoff >= crate::spatial::OPEN * 0.97 {
        1.0
    } else {
        1.0 - (-std::f32::consts::TAU * cutoff.max(10.0) / rate).exp()
    }
}

/// Render `n` frames of voice `v` into `out` (and its send into `send`): one loop for each kind
/// of voice, so the loop a voice runs does only what it needs.
#[allow(clippy::too_many_arguments)] // a voice, and what the block it plays in is
fn voice(
    v: &mut Voice,
    pcm: &Pcm,
    n: usize,
    k: f32,
    head: f32,
    bus: (f32, f32),
    out: &mut [[f32; BLOCK]; 2],
    send: Option<&mut [f32; BLOCK]>,
) {
    if pcm.frames() == 0 {
        v.active = false;
        return;
    }
    match (pcm.channels, v.spatial) {
        (2, _) => run::<2, false>(v, &pcm.data, n, k, head, bus, out, send),
        (_, true) => run::<1, true>(v, &pcm.data, n, k, head, bus, out, send),
        _ => run::<1, false>(v, &pcm.data, n, k, head, bus, out, send),
    }
}

/// A voice's loop: `CH` channels (a stereo sample is heard as made: its gains, no more), placed
/// in space or not.
#[inline(always)]
#[allow(clippy::too_many_arguments)] // as [`voice`]
fn run<const CH: usize, const SPATIAL: bool>(
    v: &mut Voice,
    data: &[f32],
    n: usize,
    k: f32,
    head: f32,
    (mut bus, dbus): (f32, f32),
    out: &mut [[f32; BLOCK]; 2],
    mut send: Option<&mut [f32; BLOCK]>,
) {
    let frames = data.len() / CH;
    let (mut rate, drate) = v.rate.step(k, n);
    let (mut gl, dgl) = v.gain[0].step(k, n);
    let (mut gr, dgr) = v.gain[1].step(k, n);
    let (mut gs, dgs) = v.send.step(k, n);
    let (mut c, dc) = v.coef.step(k, n);
    let (mut hl, dhl) = v.highs[0].step(k, n);
    let (mut hr, dhr) = v.highs[1].step(k, n);
    let (mut dl, ddl) = v.delay[0].step(k, n);
    let (mut dr, ddr) = v.delay[1].step(k, n);
    let [out_l, out_r] = out;
    let len = frames as f64;
    let looping = v.looping;
    let mut pos = v.pos;
    let mut env = v.env;
    let env_step = v.env_step;
    for i in 0..n {
        if pos >= len {
            if looping {
                pos %= len;
            } else {
                v.active = false;
                break;
            }
        }
        let e = env;
        if env_step != 0.0 {
            env += env_step;
            if env >= 1.0 {
                env = 1.0;
                v.env_step = 0.0;
            } else if env <= 0.0 {
                v.active = false;
                break;
            }
        }
        let (mut a, b) = read::<CH>(data, frames, pos, looping);
        let level = e * bus;
        let (l, r) = if SPATIAL {
            v.lp[0] += c * (a - v.lp[0]);
            v.lp[1] += c * (v.lp[0] - v.lp[1]);
            a = v.lp[1];
            v.ring[v.write] = a;
            let l = ring(&v.ring, v.write, dl);
            let r = ring(&v.ring, v.write, dr);
            v.write = (v.write + 1) & (RING - 1);
            v.lows[0] += head * (l - v.lows[0]);
            v.lows[1] += head * (r - v.lows[1]);
            let heard = (v.lows[0] + hl * (l - v.lows[0]), v.lows[1] + hr * (r - v.lows[1]));
            c += dc;
            dl += ddl;
            dr += ddr;
            hl += dhl;
            hr += dhr;
            heard
        } else {
            (a, b)
        };
        out_l[i] += l * gl * level;
        out_r[i] += r * gr * level;
        if let Some(send) = send.as_deref_mut() {
            let mono = if CH == 2 { (a + b) * 0.5 } else { a };
            send[i] += mono * gs * level;
        }
        pos += rate as f64;
        rate += drate;
        gl += dgl;
        gr += dgr;
        gs += dgs;
        bus += dbus;
    }
    v.pos = pos;
    v.env = env;
}

/// The sample at frame `pos` (fractional), cubic between its neighbours: (left, right), the same
/// for one channel.
#[inline(always)]
fn read<const CH: usize>(data: &[f32], frames: usize, pos: f64, looping: bool) -> (f32, f32) {
    let i = pos as usize;
    let t = (pos - i as f64) as f32;
    if i >= 1 && i + 2 < frames {
        // The common case: all four neighbours inside, one bounds check.
        let w = &data[(i - 1) * CH..(i + 3) * CH];
        let a = cubic(w[0], w[CH], w[2 * CH], w[3 * CH], t);
        let b = if CH == 2 { cubic(w[1], w[1 + CH], w[1 + 2 * CH], w[1 + 3 * CH], t) } else { a };
        return (a, b);
    }
    let fetch = |f: isize, c: usize| -> f32 {
        let f = if f < 0 {
            if looping { f + frames as isize } else { return 0.0 }
        } else if f as usize >= frames {
            if looping { f - frames as isize } else { return 0.0 }
        } else {
            f
        };
        data.get(f as usize * CH + c).copied().unwrap_or(0.0)
    };
    let i = i as isize;
    let at = |c: usize| cubic(fetch(i - 1, c), fetch(i, c), fetch(i + 1, c), fetch(i + 2, c), t);
    let a = at(0);
    (a, if CH == 2 { at(1) } else { a })
}

#[inline]
fn cubic(x0: f32, x1: f32, x2: f32, x3: f32, t: f32) -> f32 {
    let c1 = 0.5 * (x2 - x0);
    let c2 = x0 - 2.5 * x1 + 2.0 * x2 - 0.5 * x3;
    let c3 = 0.5 * (x3 - x0) + 1.5 * (x1 - x2);
    ((c3 * t + c2) * t + c1) * t + x1
}

/// The ring's sample `delay` frames (fractional) before the one just written at `write`.
#[inline]
fn ring(ring: &[f32; RING], write: usize, delay: f32) -> f32 {
    let d = delay.max(0.0);
    let whole = d as usize;
    let frac = d - whole as f32;
    let a = ring[(write + RING - whole) & (RING - 1)];
    let b = ring[(write + RING - whole - 1) & (RING - 1)];
    a + (b - a) * frac
}

/// A state-variable low-pass (topology-preserving).
#[derive(Clone, Copy, Default)]
struct Svf {
    a1: f32,
    a2: f32,
    a3: f32,
    ic1: f32,
    ic2: f32,
}

impl Svf {
    fn tune(&mut self, cutoff: f32, q: f32, rate: f32) {
        let g = (std::f32::consts::PI * cutoff.clamp(20.0, rate * 0.45) / rate).tan();
        let k = 1.0 / q;
        self.a1 = 1.0 / (1.0 + g * (g + k));
        self.a2 = g * self.a1;
        self.a3 = g * self.a2;
    }

    fn low(&mut self, x: f32) -> f32 {
        let v3 = x - self.ic2;
        let v1 = self.a1 * self.ic1 + self.a2 * v3;
        let v2 = self.ic2 + self.a2 * self.ic1 + self.a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        v2
    }
}

/// Lines of the reverb's network, milliseconds (mutually prime in frames at common rates, so their
/// echoes never line up).
const LINES_MS: [f32; 8] = [31.7, 37.3, 41.9, 47.1, 53.3, 59.9, 67.1, 73.7];
const PREDELAY_MS: f32 = 12.0;
/// The all-passes sound goes into the network through (milliseconds, gain): those of Dattorro's
/// plate ("Effect design, part 1", 1997). The tail is as dense as noise within 0.15 s of a sound;
/// without them it never was (0.8 of it at 0.4 s, by Abel and Huang's echo density).
const DIFFUSERS: [(f32, f32); 4] = [(4.771, 0.75), (3.595, 0.75), (12.735, 0.625), (9.307, 0.625)];

/// A Schroeder all-pass: every frequency through it as loud as it went in, smeared in time.
struct Diffuser {
    line: Vec<f32>,
    at: usize,
    gain: f32,
}

impl Diffuser {
    #[inline]
    fn run(&mut self, x: f32) -> f32 {
        let late = self.line[self.at];
        let kept = x - self.gain * late;
        self.line[self.at] = kept;
        self.at += 1;
        if self.at == self.line.len() {
            self.at = 0;
        }
        late + self.gain * kept
    }
}

/// An eight-line feedback delay network.
struct Reverb {
    rate: f32,
    lines: [Vec<f32>; 8],
    at: [usize; 8],
    damp: [f32; 8],
    feedback: [f32; 8],
    pre: Vec<f32>,
    pre_at: usize,
    diffusers: [Diffuser; 4],
    decay: Ramp,
    damping: Ramp,
    wet: Ramp,
    /// The decay and damping the feedback was last worked out for.
    tuned: (f32, f32),
    damping_coef: f32,
    /// Nothing rings in the lines.
    silent: bool,
}

impl Reverb {
    fn new(rate: f32) -> Reverb {
        let lines = LINES_MS.map(|ms| vec![0.0; ((ms * 0.001 * rate) as usize).max(8)]);
        let mut r = Reverb {
            rate,
            lines,
            at: [0; 8],
            damp: [0.0; 8],
            feedback: [0.0; 8],
            pre: vec![0.0; ((PREDELAY_MS * 0.001 * rate) as usize).max(1)],
            pre_at: 0,
            diffusers: DIFFUSERS.map(|(ms, gain)| Diffuser {
                line: vec![0.0; ((ms * 0.001 * rate) as usize).max(1)],
                at: 0,
                gain,
            }),
            decay: Ramp::at(1.2),
            damping: Ramp::at(0.4),
            wet: Ramp::at(0.0),
            tuned: (0.0, 0.0),
            damping_coef: 0.0,
            silent: true,
        };
        r.tune(1.2, 0.4);
        r
    }

    fn set(&mut self, decay: f32, damping: f32, wet: f32) {
        self.decay.set(decay.clamp(0.1, 12.0));
        self.damping.set(damping.clamp(0.0, 0.95));
        self.wet.set(wet.clamp(0.0, 2.0));
    }

    fn tune(&mut self, decay: f32, damping: f32) {
        for (g, line) in self.feedback.iter_mut().zip(&self.lines) {
            // Down 60 dB over `decay` seconds, whatever the line's length.
            *g = 10f32.powf(-3.0 * line.len() as f32 / (decay * self.rate));
        }
        self.damping_coef = damping;
        self.tuned = (decay, damping);
    }

    #[allow(clippy::needless_range_loop)] // eight lines' parallel arrays, read side by side
    fn run(&mut self, input: &[f32], left: &mut [f32], right: &mut [f32], k: f32) {
        let n = input.len();
        let (decay, _) = self.decay.step(k, n);
        let (damping, _) = self.damping.step(k, n);
        let (mut wet, dwet) = self.wet.step(k, n);
        if wet <= 1e-5 && self.wet.settled() && input.iter().all(|s| *s == 0.0) {
            // Off, with nothing going in: what still rang is let go at once, or it would be heard,
            // frozen, when the space opens again.
            if !self.silent {
                self.lines.iter_mut().for_each(|line| line.fill(0.0));
                self.pre.fill(0.0);
                self.diffusers.iter_mut().for_each(|d| d.line.fill(0.0));
                self.damp = [0.0; 8];
                self.silent = true;
            }
            return;
        }
        self.silent = false;
        if (decay, damping) != self.tuned {
            self.tune(decay, damping);
        }
        let d = self.damping_coef;
        for i in 0..n {
            let mut x = self.pre[self.pre_at];
            self.pre[self.pre_at] = input[i];
            self.pre_at = (self.pre_at + 1) % self.pre.len();
            for diffuser in &mut self.diffusers {
                x = diffuser.run(x);
            }
            let mut y = [0.0f32; 8];
            let mut sum = 0.0;
            for j in 0..8 {
                let out = self.lines[j][self.at[j]];
                // Damped in the loop: highs die sooner, as in a room.
                self.damp[j] = out * (1.0 - d) + self.damp[j] * d;
                y[j] = self.damp[j] * self.feedback[j];
                sum += y[j];
            }
            let house = sum * 0.25;
            for j in 0..8 {
                let sign = if j & 1 == 0 { 1.0 } else { -1.0 };
                self.lines[j][self.at[j]] = y[j] - house + x * sign * 0.35;
                self.at[j] += 1;
                if self.at[j] == self.lines[j].len() {
                    self.at[j] = 0;
                }
            }
            left[i] += (y[0] - y[2] + y[4] - y[6]) * wet;
            right[i] += (y[1] - y[3] + y[5] - y[7]) * wet;
            wet += dwet;
        }
    }
}
