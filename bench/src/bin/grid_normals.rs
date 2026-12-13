//! Indexed area-weighted normals on cloth grids. See OPTIMIZATIONS.md for the WASM arena.

#[path = "grid_normals/common.rs"]
mod common;

use std::hint::black_box;

use bevy_math::Vec3;
use common::{CASES, Mesh};
use integra_math::vec;

/// Bevy's pass (`Mesh::compute_area_weighted_normals`' cross and scatter, at integra's cutoff
/// and `UP` fallback) inlined into the timing loop, as integra's `#[inline]` pass is.
fn bevy((positions, triangles): &Mesh, out: &mut [Vec3], repeat: usize) {
    for _ in 0..repeat {
        let (positions, triangles) = black_box((positions.as_slice(), triangles.as_slice()));
        out.fill(Vec3::ZERO);
        for &triangle in triangles {
            let [a, b, c] = triangle.map(|i| i as usize);
            let [p, q, r] = [a, b, c].map(|i| Vec3::from_array(positions[i]));
            let area = (q - p).cross(r - p);
            for i in [a, b, c] {
                out[i] += area;
            }
        }
        for sum in &mut *out {
            let square = sum.length_squared();
            *sum = if (f32::from_bits(0x2b8c_bcce)..f32::INFINITY).contains(&square) {
                *sum * square.sqrt().recip()
            } else {
                Vec3::Y
            };
        }
        black_box(&mut *out);
    }
}

fn now_ns() -> u64 {
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    {
        #[repr(C)]
        struct Timespec(i64, i64);
        unsafe extern "C" {
            fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
        }
        let mut time = Timespec(0, 0);
        // SAFETY: 3 selects the Linux thread CPU clock and Timespec matches its 64-bit ABI.
        assert_eq!(unsafe { clock_gettime(3, &mut time) }, 0);
        time.0 as u64 * 1_000_000_000 + time.1 as u64
    }
    #[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
    {
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        START.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64
    }
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() {
    println!("case,vertices,kernel,ns_per_vertex,mad");
    for (id, case) in CASES.into_iter().enumerate() {
        let mesh = case.fixture();
        let expected = case.verify(&mesh);
        let mut out = vec![vec::ZERO; case.vertices()];
        let mut sums = vec![Vec3::ZERO; case.vertices()];
        bevy(&mesh, &mut sums, 1);
        assert!(
            sums.iter().flat_map(|n| n.to_array()).zip(expected.iter().flatten()).all(|(a, b)| (a - b).abs() < 2e-6)
        );
        let mut run = |engine: usize, repeat| {
            let start = now_ns();
            match engine {
                0 | 1 => case.run(&mesh, &mut out, engine == 1, repeat),
                2 => case.run_scalar(&mesh, &mut out, repeat),
                _ => bevy(&mesh, &mut sums, repeat),
            }
            now_ns() - start
        };
        let counts = std::array::from_fn::<_, 4, _>(|i| {
            let mut n = 16;
            loop {
                let elapsed = run(i, n);
                if elapsed >= 2_000_000 {
                    break (n * 20_000_000 / elapsed as usize).max(1);
                }
                n *= 4;
            }
        });
        let mut times = [[0.0; 15]; 4];
        for sample in 0..15 {
            for offset in 0..4 {
                let i = (sample + offset) % 4;
                times[i][sample] = run(i, counts[i]) as f64 / (counts[i] * case.vertices()) as f64;
            }
        }
        for (name, mut values) in ["previous", "current", "scalar", "bevy"].into_iter().zip(times) {
            let med = median(&mut values);
            let mad = median(&mut values.map(|x| (x - med).abs()));
            println!("{id},{},{name},{med:.3},{mad:.3}", case.vertices());
        }
    }
}
