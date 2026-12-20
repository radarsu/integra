//! What a frame cost the GPU, pass by pass, and what each pass drew.
//!
//! - **GPU time** comes from timestamp queries, where the adapter has them (WebGPU's
//!   `timestamp-query`, wgpu's `TIMESTAMP_QUERY` natively; never on WebGL2): every pass of a
//!   real-time frame ([`crate::Renderer::render`], [`crate::Renderer::draw`]) writes a timestamp
//!   at its start and end into one of a small ring of query sets, which is resolved and copied
//!   into a buffer mapped for reading after the frame is submitted. Nothing waits for it: a later
//!   frame picks up whatever has arrived ([`crate::Renderer::gpu_timings`]), and a frame that finds
//!   every set of the ring still on its way is simply not timed. Times are what the GPU reports;
//!   a browser may coarsen them (Chrome rounds them to a tenth of a millisecond unless its WebGPU
//!   developer features are on), and a CPU rasteriser (lavapipe, llvmpipe) measures its own
//!   emulation, which says nothing about a GPU's budget.
//! - **Frame stats** are counted on the CPU as the frame is encoded, for every adapter
//!   ([`crate::Renderer::frame_stats`]): per pass the logical draws, triangles and instances, and the
//!   frame's local lights.
//!
//! - **CPU time** is the wall clock between marks the frame leaves as it goes (natively; never in
//!   the browser, whose clock is coarsened): waiting for the surface's next image, each step of
//!   the preparation (`prepare …`), the encoding of each pass (`encode …`, from the pass's start
//!   to the next mark), the submission and the presentation ([`crate::Renderer::cpu_timings`]).
//!   It is the frame just drawn's, at once.
//!
//! Passes are named as the frame encodes them (`shadows`, `scene`, `bloom down`, `composite`, …);
//! a pass encoded several times in one frame (each bloom level) is one entry with the sum.

use std::cell::RefCell;

use crate::readback::{self, Readback};

/// The most passes a frame times; past it, passes are counted but not timed.
const MAX_PASSES: u32 = 48;
/// Frames whose timestamps can be on their way back at once.
const RING: usize = 4;

/// What one pass drew (see the module documentation).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PassStats {
    pub pass: &'static str,
    /// Each indexed draw in a multi-draw command counts separately.
    pub draws: u32,
    pub triangles: u64,
    pub instances: u64,
}

/// What a frame drew, pass by pass ([`crate::Renderer::frame_stats`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameStats {
    /// The frame's number ([`crate::Renderer::submitted_frames`] once it was submitted).
    pub frame: u64,
    /// The size the scene was drawn at, and the output's (they differ under a render scale).
    pub size: (u32, u32),
    pub output: (u32, u32),
    /// Local lights shading the frame (at `High`, those its clusters list).
    pub lights: u32,
    /// How the frame's lights were binned into clusters (`High`; lights.rs).
    pub clusters: crate::lights::ClusterStats,
    /// What the fill budget did to the frame's soft sprites (fill.rs).
    pub fill: crate::fill::FillStats,
    /// Bytes sent to the GPU since the frame before (uploads.rs): buffers and textures written,
    /// and buffers made with their contents.
    pub uploaded: u64,
    pub passes: Vec<PassStats>,
}

impl FrameStats {
    pub fn draws(&self) -> u32 {
        self.passes.iter().map(|p| p.draws).sum()
    }

    pub fn triangles(&self) -> u64 {
        self.passes.iter().map(|p| p.triangles).sum()
    }

    pub fn instances(&self) -> u64 {
        self.passes.iter().map(|p| p.instances).sum()
    }
}

/// One frame's CPU time, step by step ([`crate::Renderer::cpu_timings`]): what each mark of the
/// frame took until the next (merged by name, in order of first appearance), and the whole span.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CpuTimings {
    /// The frame they were measured on (its [`FrameStats::frame`]).
    pub frame: u64,
    pub phases: Vec<PassTime>,
    pub total_ms: f32,
}

/// The CPU's clock where it can be read precisely (natively); nothing in the browser.
#[cfg(not(target_arch = "wasm32"))]
type Clock = std::time::Instant;
#[cfg(not(target_arch = "wasm32"))]
fn now() -> Option<Clock> {
    Some(Clock::now())
}
#[cfg(target_arch = "wasm32")]
type Clock = ();
#[cfg(target_arch = "wasm32")]
fn now() -> Option<Clock> {
    None
}

/// One pass's GPU time.
#[derive(Clone, Debug, PartialEq)]
pub struct PassTime {
    pub pass: &'static str,
    pub ms: f32,
}

/// One frame's GPU time, pass by pass ([`crate::Renderer::gpu_timings`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuTimings {
    /// The frame they were measured on (its [`FrameStats::frame`]).
    pub frame: u64,
    pub passes: Vec<PassTime>,
    /// From the first pass's start to the last one's end (gaps between passes included).
    pub total_ms: f32,
}

/// Where a pass writes its two timestamps.
pub(crate) struct Stamp {
    set: wgpu::QuerySet,
    index: u32,
}

impl Stamp {
    pub(crate) fn render(&self) -> wgpu::RenderPassTimestampWrites<'_> {
        wgpu::RenderPassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: Some(self.index),
            end_of_pass_write_index: Some(self.index + 1),
        }
    }

    pub(crate) fn compute(&self) -> wgpu::ComputePassTimestampWrites<'_> {
        wgpu::ComputePassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: Some(self.index),
            end_of_pass_write_index: Some(self.index + 1),
        }
    }
}

struct Slot {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
    /// The pass of each pair of timestamps, and how many timestamps were written.
    labels: Vec<&'static str>,
    frame: u64,
    state: Readback,
}

#[derive(Default)]
struct Recording {
    /// Between [`Profiler::begin`] and [`Profiler::finish`].
    active: bool,
    slot: Option<usize>,
    labels: Vec<&'static str>,
    passes: Vec<PassStats>,
}

pub(crate) struct Profiler {
    /// None where the adapter has no timestamp queries.
    slots: Vec<Slot>,
    /// Nanoseconds per timestamp tick.
    period: f32,
    recording: RefCell<Recording>,
    stats: FrameStats,
    latest: Option<GpuTimings>,
    first_valid_frame: u64,
    /// The CPU marks of the frame being drawn (`mark`), and the last frame's times.
    marks: RefCell<Vec<(&'static str, Clock)>>,
    cpu: CpuTimings,
}

impl Profiler {
    /// `timed`: the settings ask for GPU times ([`crate::Settings::gpu_timing`]).
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue, tier: crate::Tier, timed: bool) -> Profiler {
        let timed = timed && tier >= crate::Tier::High && device.features().contains(wgpu::Features::TIMESTAMP_QUERY);
        let bytes = MAX_PASSES as u64 * 2 * wgpu::QUERY_SIZE as u64;
        let slots = (0..if timed { RING } else { 0 })
            .map(|_| Slot {
                set: device.create_query_set(&wgpu::QuerySetDescriptor {
                    label: Some("pass timestamps"),
                    ty: wgpu::QueryType::Timestamp,
                    count: MAX_PASSES * 2,
                }),
                resolve: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("pass timestamps"),
                    size: bytes,
                    usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                }),
                readback: readback::buffer(device, "pass timestamps read back", bytes),
                labels: Vec::new(),
                frame: 0,
                state: Readback::new(),
            })
            .collect();
        Profiler {
            slots,
            period: if timed { queue.get_timestamp_period() } else { 0.0 },
            recording: RefCell::default(),
            stats: FrameStats::default(),
            latest: None,
            first_valid_frame: 0,
            marks: RefCell::default(),
            cpu: CpuTimings::default(),
        }
    }

    /// Whether passes are timed on the GPU.
    pub(crate) fn timed(&self) -> bool {
        !self.slots.is_empty()
    }

    /// A real-time frame starts encoding: count its passes, and time them if a set of the ring is
    /// free.
    pub(crate) fn begin(&mut self) {
        let slot = self.slots.iter().position(|s| s.state.is_free());
        *self.recording.get_mut() = Recording { active: true, slot, ..Recording::default() };
    }

    /// A frame starts on the CPU: its first step is `phase`.
    pub(crate) fn cpu_begin(&mut self, phase: &'static str) {
        let marks = self.marks.get_mut();
        marks.clear();
        marks.extend(now().map(|t| (phase, t)));
    }

    /// The frame's CPU moves on to `phase` (until the next mark).
    pub(crate) fn mark(&self, phase: &'static str) {
        let mut marks = self.marks.borrow_mut();
        if !marks.is_empty() {
            marks.extend(now().map(|t| (phase, t)));
        }
    }

    /// The frame numbered `frame` is done on the CPU: its marks become [`Profiler::cpu`].
    pub(crate) fn cpu_end(&mut self, frame: u64) {
        let Some(end) = now() else { return };
        let marks = std::mem::take(self.marks.get_mut());
        let Some(&(_, first)) = marks.first() else { return };
        let mut phases: Vec<PassTime> = Vec::new();
        for (i, &(phase, at)) in marks.iter().enumerate() {
            let next = marks.get(i + 1).map_or(end, |m| m.1);
            let ms = cpu_ms(at, next);
            match phases.iter_mut().find(|p| p.pass == phase) {
                Some(p) => p.ms += ms,
                None => phases.push(PassTime { pass: phase, ms }),
            }
        }
        self.cpu = CpuTimings { frame, phases, total_ms: cpu_ms(first, end) };
    }

    pub(crate) fn cpu(&self) -> &CpuTimings {
        &self.cpu
    }

    /// A pass named `pass` starts: where it writes its timestamps, if it is timed.
    pub(crate) fn pass(&self, pass: &'static str) -> Option<Stamp> {
        self.mark(pass);
        let mut recording = self.recording.borrow_mut();
        if !recording.active {
            return None;
        }
        recording.passes.push(PassStats { pass, ..PassStats::default() });
        let slot = recording.slot?;
        let pair = recording.labels.len() as u32;
        if pair >= MAX_PASSES {
            return None;
        }
        recording.labels.push(pass);
        Some(Stamp { set: self.slots[slot].set.clone(), index: pair * 2 })
    }

    /// The pass begun last drew once: `triangles` and `instances` in all.
    pub(crate) fn draw(&self, triangles: u64, instances: u64) {
        let mut recording = self.recording.borrow_mut();
        if let Some(pass) = recording.passes.last_mut() {
            pass.draws += 1;
            pass.triangles += triangles;
            pass.instances += instances;
        }
    }

    /// The frame is encoded: resolve its timestamps into `encoder`, and keep its stats.
    pub(crate) fn finish(&mut self, encoder: &mut wgpu::CommandEncoder, stats: FrameStats) {
        let recording = std::mem::take(self.recording.get_mut());
        let mut passes: Vec<PassStats> = Vec::new();
        for pass in recording.passes {
            match passes.iter_mut().find(|p| p.pass == pass.pass) {
                Some(p) => {
                    p.draws += pass.draws;
                    p.triangles += pass.triangles;
                    p.instances += pass.instances;
                }
                None => passes.push(pass),
            }
        }
        self.stats = FrameStats { passes, ..stats };
        let Some(index) = recording.slot.filter(|_| !recording.labels.is_empty()) else { return };
        let slot = &mut self.slots[index];
        let count = recording.labels.len() as u32 * 2;
        encoder.resolve_query_set(&slot.set, 0..count, &slot.resolve, 0);
        encoder.copy_buffer_to_buffer(&slot.resolve, 0, &slot.readback, 0, count as u64 * wgpu::QUERY_SIZE as u64);
        slot.labels = recording.labels;
        slot.frame = self.stats.frame;
        slot.state.recorded();
    }

    /// The frame was submitted: ask for its timestamps back.
    pub(crate) fn submitted(&mut self) {
        for slot in &self.slots {
            slot.state.map(&slot.readback, ..);
        }
    }

    /// Take in whatever timestamps have come back (without waiting), and return the newest
    /// frame's times.
    pub(crate) fn collect(&mut self, device: &wgpu::Device) -> Option<&GpuTimings> {
        readback::poll(device, self.slots.iter().map(|s| &s.state));
        for slot in &self.slots {
            let count = slot.labels.len() * 2;
            let bytes = count as u64 * wgpu::QUERY_SIZE as u64;
            let Some(ticks) = slot.state.take(&slot.readback, ..bytes, |b| bytemuck::cast_slice::<u8, u64>(b).to_vec())
            else {
                continue;
            };
            if ticks.len() == count
                && slot.frame >= self.first_valid_frame
                && self.latest.as_ref().is_none_or(|l| l.frame < slot.frame)
            {
                self.latest = Some(timings(slot.frame, &slot.labels, &ticks, self.period));
            }
        }
        self.latest.as_ref()
    }

    pub(crate) fn stats(&self) -> &FrameStats {
        &self.stats
    }

    pub(crate) fn latest(&self) -> Option<&GpuTimings> {
        self.latest.as_ref()
    }

    /// Settings changed. Let pending readbacks finish and give back their slots.
    pub(crate) fn invalidate(&mut self, first_valid_frame: u64) {
        self.latest = None;
        self.first_valid_frame = first_valid_frame;
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn cpu_ms(from: Clock, to: Clock) -> f32 {
    (to - from).as_secs_f32() * 1.0e3
}
#[cfg(target_arch = "wasm32")]
fn cpu_ms(_: Clock, _: Clock) -> f32 {
    0.0
}

/// Per pass (merged by name, in order of first appearance), the time between its two
/// timestamps; and the whole span. Ticks out of order (a GPU that does not keep them in step
/// across passes) count as nothing rather than as a wrapped-around eternity.
fn timings(frame: u64, labels: &[&'static str], ticks: &[u64], period: f32) -> GpuTimings {
    let ms = |ticks: u64| ticks as f64 * period as f64 / 1.0e6;
    let mut passes: Vec<PassTime> = Vec::new();
    for (i, &pass) in labels.iter().enumerate() {
        let spent = ms(ticks[2 * i + 1].saturating_sub(ticks[2 * i])) as f32;
        match passes.iter_mut().find(|p| p.pass == pass) {
            Some(p) => p.ms += spent,
            None => passes.push(PassTime { pass, ms: spent }),
        }
    }
    let first = ticks.iter().step_by(2).copied().min().unwrap_or(0);
    let last = ticks.iter().skip(1).step_by(2).copied().max().unwrap_or(0);
    GpuTimings { frame, passes, total_ms: ms(last.saturating_sub(first)) as f32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_named_alike_add_up() {
        let t = timings(7, &["scene", "bloom down", "bloom down"], &[0, 10, 10, 12, 12, 15], 1.0e5);
        assert_eq!(t.frame, 7);
        assert_eq!(t.passes.len(), 2);
        assert!((t.passes[0].ms - 1.0).abs() < 1e-6);
        assert!((t.passes[1].ms - 0.5).abs() < 1e-6);
        assert!((t.total_ms - 1.5).abs() < 1e-6);
    }

    #[test]
    fn ticks_out_of_order_count_as_nothing() {
        let t = timings(1, &["scene"], &[20, 10], 1.0);
        assert_eq!(t.passes[0].ms, 0.0);
    }
}

impl Profiler {
    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        for slot in &self.slots {
            walk.buffer(crate::GpuUse::Frame, &slot.resolve);
            walk.buffer(crate::GpuUse::Frame, &slot.readback);
        }
    }
}
