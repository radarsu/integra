//! Link the shipping integra-kernel with rustc. See bench/OPTIMIZATIONS.md.
use integra_kernel::math::exp;

mod common;
use common::{DATASETS, MAX, checksum, fixture, previous, repeat, verification_inputs};

static mut INPUT: [f32; MAX] = [0.0; MAX];
static mut OUTPUT: [f32; MAX] = [0.0; MAX];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *mut f32 {
    std::ptr::addr_of_mut!(INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut f32 {
    std::ptr::addr_of_mut!(OUTPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn load_fixture(dataset: usize) {
    assert!(dataset < DATASETS.len());
    // SAFETY: INPUT is a fixed allocation accessed through synchronous, single-threaded calls.
    unsafe { std::ptr::addr_of_mut!(INPUT).write(fixture(dataset)) };
}

#[unsafe(no_mangle)]
pub extern "C" fn run(engine: u32, count: usize, runs: usize) {
    assert!(count <= MAX);
    // SAFETY: fixed disjoint allocations, used by one synchronous JS call at a time.
    let input = unsafe { std::slice::from_raw_parts(input_pointer(), count) };
    let out = unsafe { std::slice::from_raw_parts_mut(output_pointer(), count) };
    match engine {
        0 => repeat(input, out, runs, previous),
        1 => repeat(input, out, runs, exp),
        // Bevy's default ops::exp forwards directly to f32::exp.
        2 => repeat(input, out, runs, f32::exp),
        _ => panic!("unknown engine"),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn verify_checksum() -> u64 {
    checksum(verification_inputs().map(exp))
}
