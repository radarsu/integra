//! What shader work every integra-webgl device in the process has done: how many modules were
//! parsed, stages translated and programs linked, and the time each took (natively only: the
//! browser has no `Instant`, so its times stay zero). For startup measurements.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Shader work done so far by every device in the process ([`shader_work`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShaderWork {
    /// WGSL modules parsed and validated.
    pub modules_parsed: u64,
    /// Time spent parsing and validating them.
    pub parse: Duration,
    /// Pipeline stages specialized for their entry point and overrides (naga's
    /// `process_overrides`: compaction and revalidation).
    pub stages_processed: u64,
    /// Time spent on it.
    pub process: Duration,
    /// Stages written as GLSL.
    pub stages_written: u64,
    /// Time spent writing GLSL.
    pub write: Duration,
    /// Programs linked (each one's shaders compiled).
    pub programs_linked: u64,
    /// Time spent in GL compiling and linking, including any wait for a program still being
    /// compiled in parallel when it is first used.
    pub link: Duration,
}

impl std::ops::Sub for ShaderWork {
    type Output = ShaderWork;

    fn sub(self, before: ShaderWork) -> ShaderWork {
        ShaderWork {
            modules_parsed: self.modules_parsed - before.modules_parsed,
            parse: self.parse - before.parse,
            stages_processed: self.stages_processed - before.stages_processed,
            process: self.process - before.process,
            stages_written: self.stages_written - before.stages_written,
            write: self.write - before.write,
            programs_linked: self.programs_linked - before.programs_linked,
            link: self.link - before.link,
        }
    }
}

/// One kind of work: how often it was done and its total time in nanoseconds.
pub(crate) struct Counter {
    count: AtomicU64,
    nanos: AtomicU64,
}

impl Counter {
    const fn new() -> Counter {
        Counter { count: AtomicU64::new(0), nanos: AtomicU64::new(0) }
    }

    /// Run `f`, counting it once and adding its time.
    pub(crate) fn time<R>(&self, f: impl FnOnce() -> R) -> R {
        self.count.fetch_add(1, Ordering::Relaxed);
        self.time_more(f)
    }

    /// Run `f`, adding its time to work already counted.
    pub(crate) fn time_more<R>(&self, f: impl FnOnce() -> R) -> R {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let start = std::time::Instant::now();
            let result = f();
            self.nanos.fetch_add(start.elapsed().as_nanos() as u64, Ordering::Relaxed);
            result
        }
        #[cfg(target_arch = "wasm32")]
        f()
    }

    fn read(&self) -> (u64, Duration) {
        (self.count.load(Ordering::Relaxed), Duration::from_nanos(self.nanos.load(Ordering::Relaxed)))
    }
}

pub(crate) static PARSE: Counter = Counter::new();
pub(crate) static PROCESS: Counter = Counter::new();
pub(crate) static WRITE: Counter = Counter::new();
pub(crate) static LINK: Counter = Counter::new();

/// The shader work every integra-webgl device in this process has done so far; subtract an
/// earlier reading to measure a span.
pub fn shader_work() -> ShaderWork {
    let (modules_parsed, parse) = PARSE.read();
    let (stages_processed, process) = PROCESS.read();
    let (stages_written, write) = WRITE.read();
    let (programs_linked, link) = LINK.read();
    ShaderWork { modules_parsed, parse, stages_processed, process, stages_written, write, programs_linked, link }
}
