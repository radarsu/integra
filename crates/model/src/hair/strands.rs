//! Strand textures, generated: one region per hair palette, [`COLUMNS`] columns side by side,
//! each a different kind of card (dense volume, loose, clumped, spike, wavy, scalp, fly-aways).
//! Rows run from the root (top) to the tip (bottom).
//!
//! - **base colour**: sRGB root→tip gradient per strand, varied in brightness; alpha is strand
//!   coverage (empty texels keep the hair's colour, so filtering never darkens edges).
//! - **normal**: tangent space with x along the strand and y across it: each strand a little
//!   cylinder, so highlights break up into strands.
//! - **ORM**: R occlusion (strands further back darker), G roughness, B the strand's highlight
//!   shift (0..1, 0.5 none), A transmission (light through the strands, more at the tips).

use integra_math::color::linear_to_srgb8;
use integra_math::ease::smoothstep;
use integra_math::random::Rng;

use super::Hair;
use crate::gltf::Image;
use crate::texture::Region;

/// Card kinds in a strand region, one column each, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Column {
    /// Opaque-cored, many strands: the inner volume layer and the cores of tails.
    Dense = 0,
    Loose = 1,
    Clumped = 2,
    /// Strands converging to a point.
    Spike = 3,
    WavyLoose = 4,
    WavyClumped = 5,
    /// Opaque short hair fading out at the bottom (the hairline): the scalp cap.
    Scalp = 6,
    /// A few thin stray strands.
    Flyaway = 7,
}

pub const COLUMNS: u32 = 8;
/// Transparent rows above and below the strands (a fraction of the height), so filtering at the
/// roots and tips never reaches whatever the atlas holds next to the region. Cards map their
/// length into `MARGIN..1 - MARGIN`.
pub const MARGIN: f32 = 1.0 / 32.0;
const ALL: [Column; COLUMNS as usize] = [
    Column::Dense,
    Column::Loose,
    Column::Clumped,
    Column::Spike,
    Column::WavyLoose,
    Column::WavyClumped,
    Column::Scalp,
    Column::Flyaway,
];

struct Style {
    /// Strands as a multiple of the hair's `strands`.
    density: f32,
    clump: f32,
    /// Wave amplitude as a fraction of the column width.
    wave: f32,
    /// Shortest strand (fraction of the card's length).
    shortest: f32,
    /// Strand thickness multiple.
    thickness: f32,
    /// Opaque core: fraction of the width (0: none).
    core: f32,
}

fn style(c: Column) -> Style {
    let s = |density, clump, wave, shortest, thickness, core| Style { density, clump, wave, shortest, thickness, core };
    match c {
        Column::Dense => s(1.5, 0.25, 0.0, 0.7, 1.1, 0.7),
        Column::Loose => s(1.0, 0.15, 0.0, 0.35, 1.0, 0.0),
        Column::Clumped => s(1.0, 0.55, 0.0, 0.45, 1.0, 0.0),
        Column::Spike => s(1.15, 0.95, 0.0, 0.8, 1.05, 0.0),
        Column::WavyLoose => s(1.0, 0.2, 0.07, 0.35, 1.0, 0.0),
        Column::WavyClumped => s(1.0, 0.6, 0.06, 0.45, 1.0, 0.0),
        Column::Scalp => s(2.6, 0.0, 0.0, 0.25, 0.8, 1.0),
        Column::Flyaway => s(0.3, 0.1, 0.05, 0.4, 0.6, 0.0),
    }
}

struct Strand {
    x0: f32,
    /// Coverage of this strand (fine hairs are fainter than the body of the lock).
    opacity: f32,
    target: f32,
    start: f32,
    end: f32,
    half_width: f32,
    bright: f32,
    depth: f32,
    shift: f32,
    roughness: f32,
    wave: f32,
    frequency: f32,
    phase: f32,
    frizz_phase: f32,
}

/// A strand texture region for `hair` in the palette `root`→`tip` (linear RGB): `size`×`size`.
pub fn strand_region(hair: &Hair, root: [f32; 3], tip: [f32; 3]) -> Region {
    let size = hair.size;
    let cw = size / COLUMNS;
    let (w, h) = (cw * COLUMNS, size);
    let mut base = vec![0u8; (w * h * 4) as usize];
    let mut normal = vec![0u8; (w * h * 4) as usize];
    let mut orm = vec![0u8; (w * h * 4) as usize];
    // The root colour shows only near the roots: past the first third a strand is its tip colour.
    // (Spread along the whole strand, overlapping locks would lay dark roots over light tips in a
    // camouflage of patches; the shade near the scalp is occlusion's work.)
    let gradient = |v: f32| -> [f32; 3] {
        let t = smoothstep(0.0, 0.38, v);
        std::array::from_fn(|k| root[k] + (tip[k] - root[k]) * t)
    };
    for (ci, &column) in ALL.iter().enumerate() {
        let st = style(column);
        let mut rng = Rng::seeded(ci as u64);
        let cwf = cw as f32;
        let n = ((hair.strands as f32 * st.density).round() as usize).max(2);
        let mut strands: Vec<Strand> = (0..n)
            .map(|i| {
                // A lock is dense in the middle and wispy at its edges: most strands gather
                // towards the centre line (a triangular spread), the rest anywhere.
                let even = (i as f32 + rng.range(0.1, 0.9)) / n as f32;
                let gathered = 0.5 + (rng.unit() + rng.unit() - 1.0) * 0.5;
                let spread =
                    if column == Column::Scalp || st.core > 0.0 { even } else { even * 0.35 + gathered * 0.65 };
                let x0 = (spread * 0.9 + 0.05) * cwf;
                let edge = (spread - 0.5).abs() * 2.0;
                let short = column == Column::Scalp;
                let (start, end) = if short {
                    let len = rng.range(0.15, 0.4);
                    let s = rng.range(-0.1, 1.0 - len * 0.5);
                    (s, s + len)
                } else {
                    // Strand ends staggered over the lock's last half: its tip thins out over a
                    // length instead of ending in one comb-like edge.
                    (rng.range(-0.04, 0.1), rng.range(st.shortest * 0.6, 1.0).powf(0.6))
                };
                Strand {
                    x0,
                    opacity: rng.range(0.55, 1.0) * (1.0 - 0.45 * smoothstep(0.5, 1.0, edge)),
                    target: cwf * (0.5 + rng.range(-0.06, 0.06)),
                    start,
                    end,
                    // Fine strands: about a texel across at the default size (a region of 1024).
                    half_width: rng.range(0.38, 0.8) * st.thickness * (cwf / 128.0).max(0.5),
                    bright: rng.range(0.86, 1.1),
                    depth: rng.unit(),
                    shift: rng.unit(),
                    roughness: rng.range(0.85, 1.15),
                    wave: st.wave * cwf * rng.range(0.6, 1.2),
                    frequency: rng.range(1.3, 2.0),
                    phase: rng.unit(),
                    frizz_phase: rng.unit(),
                }
            })
            .collect();
        // Back to front.
        strands.sort_by(|a, b| a.depth.total_cmp(&b.depth));
        let frizz = hair.frizz * cwf * 0.02;
        for y in 0..h {
            let v = ((y as f32 + 0.5) / h as f32 - MARGIN) / (1.0 - 2.0 * MARGIN);
            if !(0.0..=1.0).contains(&v) {
                let g = gradient(v.clamp(0.0, 1.0));
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    base[i..i + 4].copy_from_slice(&[
                        linear_to_srgb8(g[0]),
                        linear_to_srgb8(g[1]),
                        linear_to_srgb8(g[2]),
                        0,
                    ]);
                    normal[i..i + 4].copy_from_slice(&[128, 128, 255, 255]);
                    orm[i..i + 4].copy_from_slice(&[128, 128, 128, 0]);
                }
                continue;
            }
            let g = gradient(v);
            // Per texel of the column: colour, alpha, normal y, occlusion, roughness, shift.
            let mut acc =
                vec![([g[0] * 0.75, g[1] * 0.75, g[2] * 0.75], 0.0f32, 0.0f32, 0.5f32, 1.0f32, 0.5f32); cw as usize];
            if st.core > 0.0 {
                // The opaque core, narrowing towards the tip (the scalp: fading out at the bottom).
                let (half, fade) = if column == Column::Scalp {
                    (cwf, 1.0 - smoothstep(0.88, 0.99, v))
                } else {
                    (
                        st.core * cwf * 0.5 * (1.0 - 0.6 * v),
                        smoothstep(0.0, 0.12, v) * (1.0 - smoothstep(0.75, 0.98, v)),
                    )
                };
                for (x, texel) in acc.iter_mut().enumerate() {
                    let dx = (x as f32 + 0.5 - cwf * 0.5).abs();
                    let a = (1.0 - smoothstep(half * 0.75, half, dx)) * fade * 0.95;
                    texel.0 = g.map(|c| c * 0.6);
                    texel.1 = a;
                    texel.3 = 0.45;
                }
            }
            for s in &strands {
                if v < s.start || v > s.end {
                    continue;
                }
                let l = ((v - s.start) / (s.end - s.start).max(1e-3)).clamp(0.0, 1.0);
                let pull = st.clump * l.powf(1.5);
                let x = s.x0
                    + (s.target - s.x0) * pull
                    + s.wave * ((v * s.frequency + s.phase) * std::f32::consts::TAU).sin()
                    + frizz * ((v * 9.0 + s.frizz_phase) * std::f32::consts::TAU).sin();
                let hw = s.half_width * (1.0 - 0.45 * l);
                // Each strand thins out to nothing at its tip; the lock's tips are where the
                // shorter strands have already ended, so it tapers softly instead of stopping.
                let fade = smoothstep(0.0, 0.08, l) * (1.0 - smoothstep(0.5, 1.0, l)) * s.opacity;
                let colour = g.map(|c| c * s.bright * (0.82 + 0.18 * s.depth));
                let lo = (x - hw - 1.0).floor().max(0.0) as usize;
                let hi = ((x + hw + 1.0).ceil() as usize).min(cw as usize);
                for (xi, texel) in acc.iter_mut().enumerate().take(hi).skip(lo) {
                    let dx = xi as f32 + 0.5 - x;
                    let a = (hw + 0.5 - dx.abs()).clamp(0.0, 1.0) * fade;
                    if a <= 0.0 {
                        continue;
                    }
                    let across = (dx / hw.max(0.3)).clamp(-1.0, 1.0);
                    texel.0 = std::array::from_fn(|k| texel.0[k] * (1.0 - a) + colour[k] * a);
                    texel.1 += a * (1.0 - texel.1);
                    texel.2 = texel.2 * (1.0 - a) + across * a;
                    texel.3 = texel.3 * (1.0 - a) + (0.68 + 0.32 * s.depth) * a;
                    texel.4 = texel.4 * (1.0 - a) + s.roughness * a;
                    texel.5 = texel.5 * (1.0 - a) + s.shift * a;
                }
            }
            for (x, &(c, a, ny, occ, rough, shift)) in acc.iter().enumerate() {
                let i = ((y * w + ci as u32 * cw + x as u32) * 4) as usize;
                base[i..i + 4].copy_from_slice(&[
                    linear_to_srgb8(c[0]),
                    linear_to_srgb8(c[1]),
                    linear_to_srgb8(c[2]),
                    (a.clamp(0.0, 1.0) * 255.0).round() as u8,
                ]);
                let ny = ny * 0.6;
                let nz = (1.0 - ny * ny).max(0.0).sqrt();
                normal[i..i + 4].copy_from_slice(&[
                    128,
                    ((ny * 0.5 + 0.5) * 255.0).round() as u8,
                    ((nz * 0.5 + 0.5) * 255.0).round() as u8,
                    255,
                ]);
                let unit = |f: f32| (f.clamp(0.0, 1.0) * 255.0).round() as u8;
                orm[i..i + 4].copy_from_slice(&[
                    unit(occ),
                    unit(hair.roughness * rough),
                    unit(shift),
                    unit(hair.transmission * (0.5 + 0.5 * v)),
                ]);
            }
        }
    }
    Region {
        base_color: Image { width: w, height: h, rgba: base },
        normal: Image { width: w, height: h, rgba: normal },
        orm: Image { width: w, height: h, rgba: orm },
    }
}
