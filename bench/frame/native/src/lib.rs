//! The frame arena, native: what both of its programs share (`frame-arena-integra`,
//! `frame-arena-bevy`): their options, the clock a run keeps, what each frame records and the
//! report a run writes.
//!
//! A run is one process carrying one engine: it opens a window of `--size`, draws the scene of
//! `--count` objects ([`integra_frame_scene`]) moving as `--motion` says, lit as `--config` says,
//! paced as `--pacing` says. Its first frame starts the clock; `--warmup` seconds later the
//! measured stretch begins (`t = 0` for the scene's formulas: warm-up frames play `t` from
//! `-warmup`), and after `--seconds` more the run writes its report (`--out`) and exits. Every
//! frame of the measured stretch records its columns ([`Recorder`]); the report holds each
//! column's frames and its statistics ([`stats`]).
//!
//! With `--shot T` a run draws the scene frozen at `t = T` (camera and objects), writes the
//! picture to `--shot-out` (PNG) once the engine draws it whole, and exits: the parity pictures.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use integra_frame_scene::{Motion, Scene};
use serde_json::{Value, json};

/// What the scene is lit with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Config {
    /// 4× MSAA, the sun and an ambient light, no shadows, nothing after the scene but tone mapping.
    Lit,
    /// `Lit` with each engine's standard sun shadow as it ships.
    Shadows,
}

impl Config {
    pub fn name(self) -> &'static str {
        match self {
            Config::Lit => "lit",
            Config::Shadows => "shadows",
        }
    }
}

/// How frames are paced.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pacing {
    /// No vsync: frames as fast as the engine draws them (immediate presentation, tearing).
    Uncapped,
    /// Presentation waits for the display's refresh (FIFO).
    Vsync,
}

impl Pacing {
    pub fn name(self) -> &'static str {
        match self {
            Pacing::Uncapped => "uncapped",
            Pacing::Vsync => "vsync",
        }
    }
}

pub struct Args {
    pub count: usize,
    pub motion: Motion,
    pub config: Config,
    pub pacing: Pacing,
    pub width: u32,
    pub height: u32,
    pub warmup: f64,
    pub seconds: f64,
    pub out: Option<PathBuf>,
    /// Draw the scene frozen at this `t` and write it to `shot_out` (PNG).
    pub shot: Option<f32>,
    pub shot_out: PathBuf,
    /// integra only: how moving objects reach the renderer (`transient`: a fresh instance list a
    /// frame, the idiom; `retained`: one retained set rewritten every frame).
    pub moving: String,
    /// integra only: what starts a frame (`redraw`: the window's redraw event, asked for after
    /// each frame; `poll`: the event loop running dry).
    pub drive: String,
    /// Whether the window is shown (`--visible false`: drawn and presented, never shown; where
    /// nobody is signed in, a shown window is never repainted and Bevy's runner, driven by
    /// repaints, stalls).
    pub visible: bool,
}

impl Args {
    pub fn parse() -> Args {
        let mut args = Args {
            count: 16_384,
            motion: Motion::Dynamic,
            config: Config::Lit,
            pacing: Pacing::Uncapped,
            width: 1920,
            height: 1080,
            warmup: 3.0,
            seconds: 15.0,
            out: None,
            shot: None,
            shot_out: PathBuf::from("shot.png"),
            moving: "transient".into(),
            drive: "poll".into(),
            visible: true,
        };
        let mut it = std::env::args().skip(1);
        while let Some(a) = it.next() {
            let mut next = || it.next().unwrap_or_else(|| panic!("{a} takes a value"));
            match a.as_str() {
                "--count" => args.count = next().parse().expect("--count is a number"),
                "--motion" => {
                    args.motion = Motion::parse(&next()).expect("--motion is static, orbit, dynamic or churn")
                }
                "--config" => {
                    args.config = match next().as_str() {
                        "lit" => Config::Lit,
                        "shadows" => Config::Shadows,
                        other => panic!("--config is lit or shadows, not {other}"),
                    }
                }
                "--pacing" => {
                    args.pacing = match next().as_str() {
                        "uncapped" => Pacing::Uncapped,
                        "vsync" => Pacing::Vsync,
                        other => panic!("--pacing is uncapped or vsync, not {other}"),
                    }
                }
                "--size" => {
                    let size = next();
                    let (w, h) = size.split_once('x').expect("--size is WIDTHxHEIGHT");
                    (args.width, args.height) = (w.parse().expect("width"), h.parse().expect("height"));
                }
                "--warmup" => args.warmup = next().parse().expect("--warmup is seconds"),
                "--seconds" => args.seconds = next().parse().expect("--seconds is seconds"),
                "--out" => args.out = Some(PathBuf::from(next())),
                "--shot" => args.shot = Some(next().parse().expect("--shot is a time, seconds")),
                "--shot-out" => args.shot_out = PathBuf::from(next()),
                "--moving" => args.moving = next(),
                "--drive" => args.drive = next(),
                "--visible" => args.visible = next().parse().expect("--visible is true or false"),
                other => panic!("unknown option {other}"),
            }
        }
        if args.shot.is_some()
            && let Some(dir) = args.shot_out.parent()
        {
            std::fs::create_dir_all(dir).expect("the picture's folder");
        }
        args
    }

    /// The run's settings, as its report names them.
    pub fn json(&self) -> Value {
        json!({
            "count": self.count,
            "motion": self.motion.name(),
            "config": self.config.name(),
            "pacing": self.pacing.name(),
            "size": format!("{}x{}", self.width, self.height),
            "warmup_s": self.warmup,
            "visible": self.visible,
            "seconds": self.seconds,
        })
    }
}

/// A run's clock: the process's start, its first frame, the measured stretch.
pub struct Clock {
    pub process_start: Instant,
    pub first_frame: Option<Instant>,
    pub warmup: f64,
    pub seconds: f64,
    /// Frozen at this `t` (`--shot`).
    pub frozen: Option<f32>,
}

impl Clock {
    pub fn new(args: &Args, process_start: Instant) -> Clock {
        Clock { process_start, first_frame: None, warmup: args.warmup, seconds: args.seconds, frozen: args.shot }
    }

    /// The scene's `t` at `now`: seconds since the measured stretch began (negative in the warm-up).
    pub fn t(&self, now: Instant) -> f32 {
        if let Some(t) = self.frozen {
            return t;
        }
        match self.first_frame {
            Some(first) => (now.duration_since(first).as_secs_f64() - self.warmup) as f32,
            None => -self.warmup as f32,
        }
    }

    /// Whether `now` is in the measured stretch.
    pub fn measuring(&self, now: Instant) -> bool {
        self.first_frame.is_some_and(|first| {
            let s = now.duration_since(first).as_secs_f64();
            s >= self.warmup && s < self.warmup + self.seconds
        })
    }

    /// Whether the measured stretch is over.
    pub fn done(&self, now: Instant) -> bool {
        self.first_frame.is_some_and(|first| now.duration_since(first).as_secs_f64() >= self.warmup + self.seconds)
    }

    /// Milliseconds from the process's start to its first frame.
    pub fn first_frame_ms(&self) -> Option<f64> {
        self.first_frame.map(|f| ms(f.duration_since(self.process_start)))
    }
}

pub fn ms(d: std::time::Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// The measured stretch's frames: named columns of one value a frame (`frame`), and samples that
/// come back for some frames only (`sample`: GPU times, read back a few frames late).
#[derive(Default)]
pub struct Recorder {
    pub columns: BTreeMap<&'static str, Vec<f64>>,
    pub samples: BTreeMap<String, Vec<f64>>,
}

impl Recorder {
    pub fn frame(&mut self, column: &'static str, value: f64) {
        self.columns.entry(column).or_default().push(value);
    }

    pub fn sample(&mut self, name: impl Into<String>, value: f64) {
        self.samples.entry(name.into()).or_default().push(value);
    }

    pub fn frames(&self) -> usize {
        self.columns.get("interval_ms").map_or(0, Vec::len)
    }

    /// Every column's and sample's statistics, and (`per_frame`) their values.
    pub fn json(&self) -> Value {
        let stats_of = |m: &mut serde_json::Map<String, Value>, name: &str, v: &[f64]| {
            m.insert(name.to_string(), stats(v));
        };
        let mut s = serde_json::Map::new();
        for (name, v) in &self.columns {
            stats_of(&mut s, name, v);
        }
        for (name, v) in &self.samples {
            stats_of(&mut s, name, v);
        }
        let round = |v: &Vec<f64>| v.iter().map(|x| (x * 1000.0).round() / 1000.0).collect::<Vec<_>>();
        let mut frames = serde_json::Map::new();
        for (name, v) in &self.columns {
            frames.insert(name.to_string(), json!(round(v)));
        }
        for (name, v) in &self.samples {
            frames.insert(name.to_string(), json!(round(v)));
        }
        json!({ "frames": self.frames(), "stats": s, "per_frame": frames })
    }
}

/// Mean, percentiles (nearest rank), max, and the shares over a 60 Hz and a 30 Hz frame.
pub fn stats(values: &[f64]) -> Value {
    if values.is_empty() {
        return Value::Null;
    }
    let mut v = values.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    let pct = |p: f64| v[(((p / 100.0) * n as f64).ceil() as usize).clamp(1, n) - 1];
    let mean = v.iter().sum::<f64>() / n as f64;
    let over = |limit: f64| v.iter().filter(|&&x| x > limit).count() as f64 / n as f64;
    let r = |x: f64| (x * 1000.0).round() / 1000.0;
    json!({
        "n": n,
        "mean": r(mean),
        "p50": r(pct(50.0)),
        "p95": r(pct(95.0)),
        "p99": r(pct(99.0)),
        "max": r(v[n - 1]),
        "over_16_7": r(over(1000.0 / 60.0)),
        "over_33_3": r(over(1000.0 / 30.0)),
    })
}

/// Objects in front of the camera at `t` and the triangles they hold, counted by their bounding
/// spheres against the view's frustum (what any engine's frustum culling keeps, give or take the
/// spheres against its own bounds): both engines are checked against it.
pub fn in_view(scene: &Scene, motion: Motion, t: f32, aspect: f32) -> (usize, usize) {
    let view = integra_frame_scene::camera(scene, motion, t);
    let f = sub(view.target, view.eye);
    let f = norm(f);
    let r = norm(cross(f, [0.0, 1.0, 0.0]));
    let u = cross(r, f);
    let tan_y = (view.fov_y * 0.5).tan();
    let tan_x = tan_y * aspect;
    let (cube, sphere) =
        (integra_frame_scene::cube().indices.len() / 3, integra_frame_scene::sphere().indices.len() / 3);
    let mut objects = 0;
    let mut triangles = 0;
    for o in &scene.objects {
        let (p, _) = integra_frame_scene::pose(o, motion, t);
        // The unit cube's bounding sphere (radius √3/2) at its scale; the sphere's own.
        let radius = o.scale * if o.kind == integra_frame_scene::Kind::Cube { 0.866 } else { 0.5 };
        let d = sub(p, view.eye);
        let z = dot(d, f);
        if z + radius < view.near || z - radius > view.far {
            continue;
        }
        let x = dot(d, r);
        let y = dot(d, u);
        // Distance outside each side plane, the planes' normals unit.
        let side = |c: f32, tan: f32| (c.abs() - z * tan) / (1.0 + tan * tan).sqrt();
        if side(x, tan_x) > radius || side(y, tan_y) > radius {
            continue;
        }
        objects += 1;
        triangles += if o.kind == integra_frame_scene::Kind::Cube { cube } else { sphere };
    }
    (objects, triangles)
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn norm(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt();
    [a[0] / l, a[1] / l, a[2] / l]
}

/// What the process spent on the CPU: every thread's time, from the OS's accounting.
pub mod cpu {
    #[cfg(windows)]
    mod win {
        #[repr(C)]
        #[derive(Default)]
        pub struct FileTime {
            pub low: u32,
            pub high: u32,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            pub fn GetCurrentProcess() -> isize;
            pub fn GetCurrentThread() -> isize;
            pub fn GetProcessTimes(
                h: isize,
                c: *mut FileTime,
                e: *mut FileTime,
                k: *mut FileTime,
                u: *mut FileTime,
            ) -> i32;
            pub fn QueryProcessCycleTime(h: isize, cycles: *mut u64) -> i32;
            pub fn QueryThreadCycleTime(h: isize, cycles: *mut u64) -> i32;
        }
    }

    /// The process's user and kernel time so far, every thread's, seconds (the OS's accounting:
    /// coarse a frame at a time, exact over seconds).
    pub fn process_seconds() -> f64 {
        #[cfg(windows)]
        unsafe {
            let (mut c, mut e, mut k, mut u) = Default::default();
            win::GetProcessTimes(win::GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u);
            let t = |f: &win::FileTime| ((f.high as u64) << 32 | f.low as u64) as f64 * 1e-7;
            t(&k) + t(&u)
        }
        #[cfg(not(windows))]
        0.0
    }

    /// CPU cycles every thread of the process has run (the TSC's, counted at each switch: exact a
    /// frame at a time).
    pub fn process_cycles() -> u64 {
        #[cfg(windows)]
        unsafe {
            let mut c = 0;
            win::QueryProcessCycleTime(win::GetCurrentProcess(), &mut c);
            c
        }
        #[cfg(not(windows))]
        0
    }

    /// CPU cycles the calling thread has run.
    pub fn thread_cycles() -> u64 {
        #[cfg(windows)]
        unsafe {
            let mut c = 0;
            win::QueryThreadCycleTime(win::GetCurrentThread(), &mut c);
            c
        }
        #[cfg(not(windows))]
        0
    }

    /// Cycles a second of the counter [`process_cycles`] and [`thread_cycles`] read: a thread
    /// spinning for `ms` counts them against the wall clock.
    pub fn cycles_per_second(ms: u64) -> f64 {
        let start = std::time::Instant::now();
        let c0 = thread_cycles();
        while start.elapsed().as_millis() < ms as u128 {
            std::hint::spin_loop();
        }
        let c1 = thread_cycles();
        (c1 - c0) as f64 / start.elapsed().as_secs_f64()
    }
}

/// The machine a run measured on, for its report.
pub fn machine() -> Value {
    json!({
        "os": std::env::consts::OS,
        "logical_cpus": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
    })
}

/// Write `rgba` (`width × height`, rows top to bottom, sRGB) as a PNG.
pub fn write_png(path: &std::path::Path, width: u32, height: u32, rgba: &[u8]) {
    let file = std::fs::File::create(path).expect("the picture's file");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().expect("PNG header").write_image_data(rgba).expect("PNG data");
}

/// Write the run's report to `--out` (or print it).
pub fn write_report(out: Option<&std::path::Path>, report: &Value) {
    let text = serde_json::to_string(report).expect("report");
    match out {
        Some(path) => {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).expect("the report's folder");
            }
            std::fs::write(path, text).expect("the report's file")
        }
        None => println!("{text}"),
    }
}
