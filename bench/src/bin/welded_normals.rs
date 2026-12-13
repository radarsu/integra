//! Seam-welded, area-weighted vertex normals, native: integra's `vec::welded_vertex_normals`
//! against Bevy's mesh API at its own contract (`Mesh::duplicate_vertices`, then
//! `merge_duplicate_vertices`, which welds bit-identical positions, then
//! `compute_area_weighted_normals`, zero for a vertex with no area) and Bevy held to integra's
//! (weld keys in a `bevy_platform` hash map, the sums through `compute_custom_smooth_normals`,
//! `UP` where there is no direction), the production before lucid-anchor-aogb and this
//! session's candidates. Allocation, mesh building and the scatter back to the input's vertices
//! are timed on every side. Meshes, kernels, the f64 oracle and the bit-identity check live in
//! `welded_normals/common.rs`; the SIMD128 side is `welded_normals/wasm.rs` and
//! `js/welded_normals.mjs` (three.js `mergeVertices` + `computeVertexNormals`, PlayCanvas
//! `calculateNormals`). Method and tables: `optimizations/vector-math.md`. Bevy 0.20.1.

#[path = "welded_normals/common.rs"]
mod common;

use bevy_asset::RenderAssetUsages;
use bevy_math::Vec3;
use bevy_mesh::{Indices, Mesh, VertexAttributeValues};
use bevy_platform::collections::HashMap;
use common::{CASES, Kernel, SIZES, V, agrees, mesh, oracle};
use integra_math::vec::{self, UP, ZERO, weld_key};
use std::hint::black_box;
use wgpu_types::PrimitiveTopology;

fn indexed(positions: &[V], triangles: &[[u32; 3]]) -> Mesh {
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions.to_vec())
        .with_inserted_indices(Indices::U32(triangles.as_flattened().to_vec()))
}

fn normals(mesh: &Mesh) -> &[V] {
    let Some(VertexAttributeValues::Float32x3(normals)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL) else {
        unreachable!()
    };
    normals
}

/// Bevy's API, its own contract: weld only bit-identical positions; zero where no area.
fn bevy(positions: &[V], triangles: &[[u32; 3]]) -> Vec<V> {
    let mut mesh = indexed(positions, triangles);
    mesh.duplicate_vertices();
    mesh.merge_duplicate_vertices().unwrap();
    mesh.compute_area_weighted_normals();
    let normals = normals(&mesh);
    let mut out = vec![ZERO; positions.len()];
    for (&original, merged) in triangles.as_flattened().iter().zip(mesh.indices().unwrap().iter()) {
        out[original as usize] = normals[merged];
    }
    out
}

/// Bevy held to integra's contract: integra's weld keys in Bevy's hash map, each triangle's area
/// normal (`triangle_area_normal`) summed at its corners' groups by Bevy's own smoothing pass,
/// `UP` for a group with no direction. Bevy normalizes any nonzero sum (no `MIN_LENGTH`).
fn bevy_keyed(positions: &[V], triangles: &[[u32; 3]]) -> Vec<V> {
    let mut groups: HashMap<[i64; 3], usize> = HashMap::default();
    let ids: Vec<usize> = positions
        .iter()
        .map(|&p| {
            let next = groups.len();
            *groups.entry(weld_key(p)).or_insert(next)
        })
        .collect();
    let mut mesh = indexed(positions, triangles);
    mesh.compute_custom_smooth_normals(|[a, b, c], p, n| {
        let w = Vec3::from(bevy_mesh::triangle_area_normal(p[a], p[b], p[c]));
        for k in [a, b, c] {
            n[ids[k]] += w;
        }
    });
    let normals = normals(&mesh);
    ids.into_iter().map(|g| if normals[g] == ZERO { UP } else { normals[g] }).collect()
}

fn now_ns() -> u64 {
    #[repr(C)]
    struct Timespec(i64, i64);
    unsafe extern "C" {
        fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
    }
    let mut time = Timespec(0, 0);
    // SAFETY: The writable Timespec matches the 64-bit ABI of Linux's thread CPU clock.
    assert_eq!(unsafe { clock_gettime(3, &mut time) }, 0);
    time.0 as u64 * 1_000_000_000 + time.1 as u64
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() {
    let checksum = common::verify();
    println!("# checksum={checksum:016x}");
    let quick = std::env::var_os("WELD_QUICK").is_some();
    let research = std::env::var_os("WELD_RESEARCH").is_some();
    let (samples, sample_ns) = if quick { (7, 4_000_000) } else { (15, 20_000_000) };
    let mut engines: Vec<(&str, Kernel)> = vec![
        ("integra", vec::welded_vertex_normals),
        ("previous", common::previous),
        ("bevy", bevy),
        ("bevy_keyed", bevy_keyed),
    ];
    if research {
        engines.extend([
            ("narrow", common::narrow as Kernel),
            ("fast", common::fast),
            ("compact", common::compact),
            ("lean", common::lean),
        ]);
    }
    println!("dataset,size,vertices,triangles,engine,ns_per_vertex,mad,valid");
    for (case, name) in CASES.into_iter().enumerate() {
        for size in SIZES {
            let (p, t) = mesh(case, size);
            let expected = oracle(&p, &t);
            let valid: Vec<bool> = engines
                .iter()
                .map(|&(engine, f)| {
                    let ok = f(&p, &t).iter().zip(&expected).all(|(&g, &e)| agrees(e, g));
                    assert!(ok || engine.starts_with("bevy"), "{name}/{size}: {engine} differs from the oracle");
                    ok
                })
                .collect();
            let time = |f: Kernel, runs: usize| {
                let start = now_ns();
                for _ in 0..runs {
                    black_box(f(black_box(&p), black_box(&t)));
                }
                now_ns() - start
            };
            let runs: Vec<usize> = engines
                .iter()
                .map(|&(_, f)| {
                    let mut n = 1;
                    while time(f, n) < sample_ns {
                        n *= 2;
                    }
                    n
                })
                .collect();
            let mut times = vec![vec![0.0; samples]; engines.len()];
            for sample in 0..samples {
                for offset in 0..engines.len() {
                    let i = (sample + offset) % engines.len();
                    times[i][sample] = time(engines[i].1, runs[i]) as f64 / (p.len() * runs[i]) as f64;
                }
            }
            for (((engine, _), mut values), ok) in engines.iter().zip(times).zip(&valid) {
                let ns = median(&mut values);
                values.iter_mut().for_each(|v| *v = (*v - ns).abs());
                println!("{name},{size},{},{},{engine},{ns:.3},{:.3},{ok}", p.len(), t.len(), median(&mut values));
            }
        }
    }
}
