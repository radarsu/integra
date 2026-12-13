//! Hardware counters for one engine on one row (`DEPTH_COUNTERS=1`), through `perf_event_open`:
//! cycles, instructions, branch misses, and on Intel cores loads blocked by store forwarding and
//! by 4 KiB address aliasing. User space only, so `perf_event_paranoid` 2 is enough. Where the
//! kernel exposes no counters (this sandbox's WSL 2 VM on the Core Ultra 9 275HX), each reads as
//! unavailable; the i9-11900H's (radarsu-omen) exposes them.

use std::fs::File;
use std::io::Read;
use std::os::fd::FromRawFd;

/// A counter: its `perf_event_attr` type and config, and its name.
pub const EVENTS: [(u32, u64, &str); 6] = [
    (0, 0, "cycles"),
    (0, 1, "instructions"),
    (0, 5, "branch_misses"),
    // Raw Intel events (Skylake through Tiger Lake encodings): LD_BLOCKS.STORE_FORWARD,
    // LD_BLOCKS_PARTIAL.ADDRESS_ALIAS, MACHINE_CLEARS.MEMORY_ORDERING. Four programmable counters
    // at most (a core shared by two threads has four), so none is multiplexed.
    (4, 0x0203, "store_forward_blocks"),
    (4, 0x0107, "alias_4k"),
    (4, 0x02c3, "memory_ordering_clears"),
];

#[repr(C)]
#[derive(Default)]
struct Attr {
    kind: u32,
    size: u32,
    config: u64,
    sample_period: u64,
    sample_type: u64,
    read_format: u64,
    flags: u64,
    wakeup_events: u32,
    bp_type: u32,
    config1: u64,
    config2: u64,
}

unsafe extern "C" {
    fn syscall(number: i64, ...) -> i64;
}

pub struct Counters(Vec<Option<File>>);

impl Counters {
    /// Opens every counter for this thread, counting from now, user space only.
    pub fn open() -> Self {
        Counters(
            EVENTS
                .iter()
                .map(|&(kind, config, _)| {
                    let attr = Attr {
                        kind,
                        size: size_of::<Attr>() as u32,
                        config,
                        // exclude_kernel, exclude_hv
                        flags: 1 << 5 | 1 << 6,
                        ..Attr::default()
                    };
                    // SAFETY: `perf_event_open` (298 on x86-64) reads the attribute it is given; this
                    // thread (0), any CPU (-1), no group (-1), no flags.
                    let fd = unsafe { syscall(298, &raw const attr, 0i32, -1i32, -1i32, 0u64) } as i32;
                    // SAFETY: a descriptor the kernel just opened, owned by the file from here on.
                    (fd >= 0).then(|| unsafe { File::from_raw_fd(fd) })
                })
                .collect(),
        )
    }

    /// Every counter's value so far (`None`: not available here).
    pub fn read(&self) -> Vec<Option<u64>> {
        self.0
            .iter()
            .map(|file| {
                let mut value = [0; 8];
                file.as_ref()?.read_exact(&mut value).ok()?;
                Some(u64::from_ne_bytes(value))
            })
            .collect()
    }
}
