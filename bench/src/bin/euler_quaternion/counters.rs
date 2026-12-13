//! This thread's retired instructions, cycles and branch misses in user space
//! (`perf_event_open(2)`), for the native arenas' `*_COUNTERS` modes: `euler_quaternion.rs`
//! (`EULER_COUNTERS`) and `rotation_arc.rs` (`ARC_COUNTERS`). Linux only; a VM without a PMU
//! fails the open (this sandbox's does; the i9-11900H's WSL2 exposes one). The variable's value
//! picks the events: `1` the three above; otherwise up to three comma-separated raw event codes,
//! `umask << 8 | event` in hex (`0x479,0x879` are IDQ.MITE_UOPS and IDQ.DSB_UOPS on Ice Lake and
//! Tiger Lake: micro-ops from the legacy decoders and from the decoded-icache).

pub struct Counters([i32; 3]);

impl Counters {
    /// The events `spec` names (see the module comment).
    pub fn open(spec: &std::ffi::OsStr) -> Counters {
        unsafe extern "C" {
            fn syscall(number: i64, ...) -> i64;
        }
        let spec = spec.to_str().expect("counter events");
        let events: [(u64, u64); 3] = if spec == "1" {
            // PERF_TYPE_HARDWARE: 1 instructions, 0 cycles, 5 branch misses.
            [(0, 1), (0, 0), (0, 5)]
        } else {
            let mut raw = spec
                .split(',')
                .map(|code| (4, u64::from_str_radix(code.trim_start_matches("0x"), 16).expect("raw event")));
            [(); 3].map(|_| raw.next().unwrap_or((0, 0)))
        };
        Counters(events.map(|(kind, config)| {
            // perf_event_attr: `kind` (0 hardware, 4 raw), size 128, `config`, exclude_kernel and
            // exclude_hv; enabled, this thread on any core.
            let mut attr = [0u64; 16];
            attr[0] = kind | 128 << 32;
            attr[1] = config;
            attr[5] = (1 << 5) | (1 << 6);
            // SAFETY: a zeroed perf_event_attr of the declared size, read by the kernel only.
            let fd = unsafe { syscall(298, attr.as_ptr(), 0i32, -1i32, -1i32, 0u64) };
            assert!(fd >= 0, "perf_event_open: no hardware counters here");
            fd as i32
        }))
    }

    pub fn read(&self) -> [u64; 3] {
        unsafe extern "C" {
            fn read(fd: i32, buf: *mut core::ffi::c_void, n: usize) -> isize;
        }
        self.0.map(|fd| {
            let mut value = 0u64;
            // SAFETY: an open counter's descriptor and an 8-byte buffer.
            assert_eq!(unsafe { read(fd, (&raw mut value).cast(), 8) }, 8);
            value
        })
    }

    /// Instructions, cycles and branch misses per element of `run(runs)` over `elements` items,
    /// the minimum of `samples` passes (counts are exact; the minimum drops interrupts).
    pub fn per_element(&self, samples: usize, elements: usize, mut run: impl FnMut()) -> [f64; 3] {
        let mut best = [f64::INFINITY; 3];
        for _ in 0..samples {
            let start = self.read();
            run();
            let end = self.read();
            for k in 0..3 {
                best[k] = best[k].min((end[k] - start[k]) as f64 / elements as f64);
            }
        }
        best
    }
}
