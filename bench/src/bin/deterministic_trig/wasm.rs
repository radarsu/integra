//! Shipping deterministic sin/cos, the production before the folded quadrant table, and the
//! `f32::sin_cos` that Bevy's default `ops::sin_cos` forwards to (Rust's libm in WASM).
//! Build integra-kernel for wasm32-unknown-unknown, then link this arena with rustc,
//! --extern integra_kernel=<rlib> --extern integra_math=<rlib> and both dependency
//! directories (target/wasm32-unknown-unknown/release/deps and target/release/deps).
use integra_kernel::math::sin_cos;
mod before_fold;
mod samples;

static mut INPUT: [f32; 65536] = [0.0; 65536];
static mut OUTPUT: [f32; 65536 * 2] = [0.0; 65536 * 2];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *mut f32 {
    std::ptr::addr_of_mut!(INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut f32 {
    std::ptr::addr_of_mut!(OUTPUT).cast()
}

fn repeat<const ENGINE: u32>(count: usize, runs: usize) {
    assert!(count <= 65536);
    // SAFETY: fixed, disjoint buffers; synchronous single-threaded calls from JavaScript.
    let input = unsafe { std::slice::from_raw_parts(input_pointer(), count) };
    let output = unsafe { std::slice::from_raw_parts_mut(output_pointer(), count * 2) };
    for _ in 0..runs {
        for (&x, out) in std::hint::black_box(input).iter().zip(output.chunks_exact_mut(2)) {
            let (s, c) = match ENGINE {
                0 => before_fold::sin_cos(x),
                1 => sin_cos(x),
                _ => x.sin_cos(),
            };
            out.copy_from_slice(&[s, c]);
        }
        std::hint::black_box(&*output);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn run(engine: u32, count: usize, runs: usize) {
    match engine {
        0 => repeat::<0>(count, runs),
        1 => repeat::<1>(count, runs),
        2 => repeat::<2>(count, runs),
        _ => panic!("unknown engine"),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn checksum() -> u64 {
    samples::checksum(|x| {
        let (s, c) = sin_cos(x);
        (u64::from(s.to_bits()) << 32) | u64::from(c.to_bits())
    })
}
