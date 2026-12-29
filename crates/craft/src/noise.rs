//! Fractal gradient noise (Perlin's improved noise over Jenkins' hash): 0..1, about a half. The same numbers
//! as Blender's noise texture, so what was graded by eye there reads the same here. And [`cells`], for what
//! cracks, crazes or was struck piece by piece.

fn hash(x: i32, y: i32, z: i32) -> u32 {
    let start = 0xdead_beefu32.wrapping_add(3 << 2).wrapping_add(13);
    let (mut a, mut b, mut c) = (start.wrapping_add(x as u32), start.wrapping_add(y as u32), start.wrapping_add(z as u32));
    let step = |to: &mut u32, by: u32, turn: u32| *to = (*to ^ by).wrapping_sub(by.rotate_left(turn));
    step(&mut c, b, 14);
    step(&mut a, c, 11);
    step(&mut b, a, 25);
    step(&mut c, b, 16);
    step(&mut a, c, 4);
    step(&mut b, a, 14);
    step(&mut c, b, 24);
    c
}

fn slope(hash: u32, x: f32, y: f32, z: f32) -> f32 {
    let h = hash & 15;
    let u = if h < 8 { x } else { y };
    let v = if h < 4 {
        y
    } else if h == 12 || h == 14 {
        x
    } else {
        z
    };
    (if h & 1 == 0 { u } else { -u }) + if h & 2 == 0 { v } else { -v }
}

/// One octave, about -1..1.
fn octave(p: [f32; 3]) -> f32 {
    let cell = p.map(f32::floor);
    let [x, y, z] = std::array::from_fn(|k| p[k] - cell[k]);
    let [i, j, k] = cell.map(|v| v as i32);
    let fade = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (u, v, w) = (fade(x), fade(y), fade(z));
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let at = |a: i32, b: i32, c: i32| slope(hash(i + a, j + b, k + c), x - a as f32, y - b as f32, z - c as f32);
    let near = |c: i32| mix(mix(at(0, 0, c), at(1, 0, c), u), mix(at(0, 1, c), at(1, 1, c), u), v);
    mix(near(0), near(1), w) * 0.982
}

/// `octaves` more octaves over the first (a part of one fades in), each `rough` as strong as the last.
pub fn fractal(p: [f32; 3], octaves: f32, rough: f32) -> f32 {
    let octaves = octaves.clamp(0.0, 15.0);
    let (mut sum, mut most, mut strength, mut fine) = (0.0, 0.0, 1.0, 1.0);
    for _ in 0..=octaves as u32 {
        sum += octave(p.map(|c| c * fine)) * strength;
        most += strength;
        strength *= rough;
        fine *= 2.0;
    }
    let part = octaves.fract();
    let whole = 0.5 * sum / most + 0.5;
    if part == 0.0 {
        return whole;
    }
    let next = sum + octave(p.map(|c| c * fine)) * strength;
    whole + (0.5 * next / (most + strength) + 0.5 - whole) * part
}

/// Where `p` lies among cells about a metre of it wide, each round a middle of its own: how far it is from the
/// nearest line between two of them, how far from its own cell's middle, and that cell's own number (0..1).
pub fn cells(p: [f32; 3]) -> [f32; 3] {
    let cell = p.map(f32::floor);
    let near = |c: [f32; 3]| {
        (0..27).map(move |i| {
            let at = [c[0] + (i % 3) as f32 - 1.0, c[1] + (i / 3 % 3) as f32 - 1.0, c[2] + (i / 9) as f32 - 1.0];
            let own = hash(at[0] as i32, at[1] as i32, at[2] as i32);
            let off = [own, own >> 10, own >> 20].map(|h| (h & 1023) as f32 / 1023.0);
            (at, std::array::from_fn::<f32, 3, _>(|k| at[k] + 0.1 + 0.8 * off[k] - p[k]), own)
        })
    };
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (home, middle, own) = near(cell).min_by(|a, b| dot(a.1, a.1).total_cmp(&dot(b.1, b.1))).expect("27 cells");
    let line = near(home).filter(|(at, ..)| *at != home).map(|(_, other, _)| {
        let across: [f32; 3] = std::array::from_fn(|k| other[k] - middle[k]);
        0.5 * (dot(other, other) - dot(middle, middle)) / dot(across, across).sqrt()
    });
    [line.fold(f32::MAX, f32::min).max(0.0), dot(middle, middle).sqrt(), (own.wrapping_mul(0x9e37_79b9) >> 16) as f32 / 65535.0]
}

#[cfg(test)]
mod tests {
    use super::{cells, fractal};

    #[test]
    fn cells_are_parted_by_lines_and_each_has_its_own_number() {
        let along: Vec<[f32; 3]> = (0..20000).map(|i| cells([i as f32 * 1e-3, 0.4, 7.3])).collect();
        let parted = along.windows(2).filter(|w| w[0][2] != w[1][2]).inspect(|w| assert!(w[0][0] < 2e-3 && w[1][0] < 2e-3, "{w:?}")).count();
        assert!((10..40).contains(&parted), "{parted} lines in twenty metres");
        assert!(along.windows(2).all(|w| (w[0][0] - w[1][0]).abs() < 2e-3), "no steps");
        assert!(along.iter().all(|c| c[1] < 1.5 && (0.0..=1.0).contains(&c[2])));
    }

    #[test]
    fn it_lies_about_a_half_and_never_leaves_its_range() {
        let of: Vec<f32> = (0..4000).map(|i| fractal([i as f32 * 0.37, i as f32 * 0.11, 0.5], 4.0, 0.6)).collect();
        let mean = of.iter().sum::<f32>() / of.len() as f32;
        assert!((mean - 0.5).abs() < 0.02, "{mean}");
        assert!(of.iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(of.iter().any(|v| *v < 0.35) && of.iter().any(|v| *v > 0.65));
    }

    #[test]
    fn it_has_no_steps() {
        for i in 0..200 {
            let at = |d: f32| fractal([i as f32 * 0.25 + d, 1.0, 0.0], 0.0, 0.5);
            assert!((at(1e-3) - at(-1e-3)).abs() < 0.01, "at {i}");
        }
    }
}
