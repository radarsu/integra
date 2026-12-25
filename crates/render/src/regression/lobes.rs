//! The lobes surfaces are shaded by (`brdf.wgsl`), against integrals of them worked out here.

use super::*;

/// Roughnesses and cosines to the eye asked about, each from its first to 1.
const SIDE: u32 = 16;
const ROUGHNESS: f32 = 0.05;
const COSINE: f32 = 0.06;

/// `(roughness, cosine)` of case `i`.
fn case(i: u32) -> (f64, f64) {
    let along = |k: u32, from: f32| f64::from(from + (1.0 - from) * k as f32 / (SIDE - 1) as f32);
    (along(i % SIDE, ROUGHNESS), along(i / SIDE, COSINE))
}

/// What `statements` leave in `out` from `r` and `n_v`, for every case ([`ask::answers`]).
fn asked(gpu: &crate::Gpu, statements: &str) -> Vec<[f32; 4]> {
    let library = format!("const PI: f32 = 3.14159265;\n{}", include_str!("../shaders/brdf.wgsl"));
    let last = (SIDE - 1) as f32;
    let case = format!(
        "let r = mix({ROUGHNESS:?}, 1.0, f32(id.x) / {last:?});
         let n_v = mix({COSINE:?}, 1.0, f32(id.y) / {last:?});
         {statements}"
    );
    ask::answers(gpu, &library, &case, SIDE, &[])
}

/// The two integrals `specular_albedo` stands for, by the visible share of half vectors drawn from the
/// distribution (GGX, height-correlated Smith).
fn albedo(roughness: f64, n_v: f64) -> [f64; 2] {
    const N: u32 = 96;
    const M: u32 = 64;
    let a2 = roughness.powi(4);
    let mut sum = [0.0; 2];
    for i in 0..N {
        let u = (f64::from(i) + 0.5) / f64::from(N);
        let n_h = ((1.0 - u) / (1.0 + (a2 - 1.0) * u)).sqrt();
        for j in 0..M {
            let turn = std::f64::consts::PI * (f64::from(j) + 0.5) / f64::from(M);
            let v_h = (1.0 - n_v * n_v).sqrt() * (1.0 - n_h * n_h).sqrt() * turn.cos() + n_v * n_h;
            let n_l = 2.0 * v_h * n_h - n_v;
            if v_h <= 0.0 || n_l <= 0.0 {
                continue;
            }
            let smith = n_l * (n_v * n_v * (1.0 - a2) + a2).sqrt() + n_v * (n_l * n_l * (1.0 - a2) + a2).sqrt();
            let share = 0.5 / smith * n_l * 4.0 * v_h / n_h;
            sum[0] += share;
            sum[1] += share * (1.0 - v_h).powi(5);
        }
    }
    sum.map(|s| s / f64::from(N * M))
}

/// What the fit of a rough surface's reflectance says is what its lobe integrates to; with the light
/// that bounces again a white metal gives back all a sky sends it, however rough; and a dielectric
/// lets through to the matter under it what it does not mirror.
#[test]
fn a_rough_metal_loses_no_light() {
    let Some(gpu) = ask::computer() else { return };
    let found = asked(
        &gpu,
        "let e = specular_albedo(r, n_v);
         out = vec4<f32>(e, env_brdf(vec3<f32>(1.0), r, n_v).x, env_brdf(vec3<f32>(0.04), r, n_v).x);",
    );
    let mut squares = [0.0; 3];
    for (i, got) in found.iter().enumerate() {
        let (roughness, n_v) = case(i as u32);
        let [e, grazing] = albedo(roughness, n_v);
        let plain = (0.04 * (e - grazing) + grazing) * (1.0 + 0.04 * (1.0 / e - 1.0));
        for (k, (got, want, most)) in
            [(got[0], e, 0.06), (got[1], grazing, 0.08), (got[3], plain, 0.08)].into_iter().enumerate()
        {
            let off = f64::from(got) - want;
            assert!(off.abs() < most, "roughness {roughness:.2}, cosine {n_v:.2}: {k} is {got}, integrated {want:.4}");
            squares[k] += off * off;
        }
        assert!((got[2] - 1.0).abs() < 1e-3, "roughness {roughness:.2}, cosine {n_v:.2}: white gives back {}", got[2]);
    }
    let rms = squares.map(|s| (s / found.len() as f64).sqrt());
    eprintln!("rms: albedo {:.4}, grazing {:.4}, at 4% {:.4}", rms[0], rms[1], rms[2]);
    assert!(rms.iter().all(|&r| r < 0.02), "{rms:?}");

    let through = "out.x = under_the_surface(specular_albedo(r, n_v)) + env_brdf(vec3<f32>(0.04), r, n_v).x;";
    for (i, got) in asked(&gpu, through).iter().enumerate() {
        assert!((got[0] - 1.0).abs() < 0.01, "{:?}: a white dielectric gives back {}", case(i as u32), got[0]);
    }
}
