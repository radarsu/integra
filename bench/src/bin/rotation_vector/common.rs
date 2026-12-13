use integra_model::{Quat, V3};

pub const MAX: usize = 4096;
#[cfg(not(target_arch = "wasm32"))]
pub const DATASETS: [&str; 8] = ["zero", "tiny", "small", "wide", "mixed", "turns", "huge", "extreme"];
#[cfg(not(target_arch = "wasm32"))]
pub const COUNTS: [usize; 3] = [1, 32, MAX];
pub type Sample = [f32; 4];
pub type Runner = fn(&[Sample], &mut [Sample], usize);

#[derive(Clone, Copy)]
pub enum Op {
    Axis,
    Scaled,
}

impl Op {
    pub const ALL: [Self; 2] = [Self::Axis, Self::Scaled];

    #[cfg(not(target_arch = "wasm32"))]
    pub fn name(self) -> &'static str {
        match self {
            Self::Axis => "axis",
            Self::Scaled => "scaled",
        }
    }
}

#[inline]
pub fn previous_axis(axis: V3, angle: f32) -> Quat {
    let (s, c) = (angle * 0.5).sin_cos();
    Quat { x: axis.x * s, y: axis.y * s, z: axis.z * s, w: c }
}

#[inline]
pub fn previous_scaled(v: V3, _: f32) -> Quat {
    let a = v.length();
    if a < 1e-7 {
        Quat { x: v.x * 0.5, y: v.y * 0.5, z: v.z * 0.5, w: 1.0 }.normalize()
    } else {
        previous_axis(V3::new(v.x / a, v.y / a, v.z / a), a)
    }
}

#[inline(never)]
fn previous_axis_call(axis: V3, angle: f32) -> Quat {
    previous_axis(axis, angle)
}

#[inline(never)]
fn previous_scaled_call(v: V3, _: f32) -> Quat {
    let a = v.length();
    if a < 1e-7 {
        Quat { x: v.x * 0.5, y: v.y * 0.5, z: v.z * 0.5, w: 1.0 }.normalize()
    } else {
        previous_axis_call(v / a, a)
    }
}

#[inline]
pub fn array(q: Quat) -> Sample {
    [q.x, q.y, q.z, q.w]
}

#[inline(always)]
pub fn run(input: &[Sample], output: &mut [Sample], runs: usize, compute: impl Fn(V3, f32) -> Quat) {
    for _ in 0..runs {
        let input = std::hint::black_box(input);
        for (&[x, y, z, angle], out) in input.iter().zip(output.iter_mut()) {
            *out = array(compute(V3::new(x, y, z), angle));
        }
        std::hint::black_box(&*output);
    }
}

pub fn runner(op: Op, id: usize) -> Runner {
    use super::research as r;
    match (op, id) {
        (Op::Axis, 0) => |i, o, n| run(i, o, n, Quat::from_axis_angle),
        (Op::Axis, 1) => |i, o, n| run(i, o, n, previous_axis),
        (Op::Axis, 2) => |i, o, n| run(i, o, n, |v, a| r::construct(v, r::half_polynomial(a * 0.5))),
        (Op::Axis, 3) => |i, o, n| run(i, o, n, |v, a| r::construct(v, r::half_reduced(a * 0.5))),
        (Op::Axis, 4) => |i, o, n| run(i, o, n, |v, a| r::construct(v, r::half_tiny(a * 0.5))),
        (Op::Axis, 5) => |i, o, n| run(i, o, n, |v, a| r::construct(v, r::half_wide_polynomial(a * 0.5))),
        (Op::Axis, 6) => |i, o, n| run(i, o, n, |v, a| r::construct(v, r::half_combined(a * 0.5))),
        (Op::Axis, 7) => |i, o, n| run(i, o, n, |v, a| r::construct(v, r::half_always_reduce(a * 0.5))),
        (Op::Axis, 8) => |i, o, n| run(i, o, n, previous_axis_call),
        (Op::Axis, 9) => |i, o, n| run(i, o, n, |v, a| r::construct(v, r::half_check_low_first(a * 0.5))),
        #[cfg(target_arch = "x86_64")]
        (Op::Axis, 10) => |i, o, n| run(i, o, n, |v, a| r::construct(v, r::half_estrin(a * 0.5))),
        #[cfg(target_arch = "x86_64")]
        (Op::Axis, 11) => |i, o, n| run(i, o, n, |v, a| r::construct(v, r::half_unified(a * 0.5))),
        #[cfg(target_arch = "x86_64")]
        (Op::Axis, 12) => |i, o, n| run(i, o, n, |v, a| r::construct(v, r::half_unified_horner(a * 0.5))),
        #[cfg(target_arch = "x86_64")]
        (Op::Axis, 13) => |i, o, n| run(i, o, n, |v, a| r::construct(v, r::angle_table(a))),
        #[cfg(target_arch = "x86_64")]
        (Op::Axis, 14) => |i, o, n| run(i, o, n, |v, a| r::construct(v, r::angle_table_estrin(a))),
        #[cfg(target_arch = "x86_64")]
        (Op::Axis, 15) => |i, o, n| run(i, o, n, |v, a| r::construct(v, r::angle_unified_table(a))),
        #[cfg(target_arch = "x86_64")]
        (Op::Axis, 16) => |i, o, n| run(i, o, n, |v, a| r::construct(v, r::angle_table3(a))),
        #[cfg(target_arch = "x86_64")]
        (Op::Axis, 17) => |i, o, n| run(i, o, n, |v, a| r::construct(v, r::angle_table3_estrin(a))),
        #[cfg(target_arch = "x86_64")]
        (Op::Axis, 18) => |i, o, n| run(i, o, n, |v, a| r::construct(v, r::angle_table23(a))),
        (Op::Axis, 19) => |i, o, n| run(i, o, n, r::axis_plane_abwz),
        (Op::Scaled, 0) => |i, o, n| run(i, o, n, |v, _| Quat::from_scaled_axis(v)),
        (Op::Scaled, 1) => |i, o, n| run(i, o, n, previous_scaled),
        (Op::Scaled, 2) => |i, o, n| run(i, o, n, r::scaled_sinc),
        (Op::Scaled, 3) => |i, o, n| run(i, o, n, r::scaled_series),
        (Op::Scaled, 4) => |i, o, n| run(i, o, n, r::scaled_sophus),
        (Op::Scaled, 5) => |i, o, n| run(i, o, n, r::scaled_ordered),
        (Op::Scaled, 6) => |i, o, n| run(i, o, n, r::scaled_series_f32),
        (Op::Scaled, 7) => |i, o, n| run(i, o, n, r::scaled_series_small),
        (Op::Scaled, 8) => |i, o, n| run(i, o, n, previous_scaled_call),
        (Op::Scaled, 9) => |i, o, n| run(i, o, n, r::scaled_plane_abwz),
        (Op::Scaled, 10) => |i, o, n| run(i, o, n, r::scaled_early),
        #[cfg(target_arch = "x86_64")]
        (Op::Scaled, 11) => |i, o, n| run(i, o, n, r::scaled_sse),
        #[cfg(target_arch = "x86_64")]
        (Op::Scaled, 12) => |i, o, n| run(i, o, n, r::scaled_estrin),
        #[cfg(target_arch = "x86_64")]
        (Op::Scaled, 13) => |i, o, n| run(i, o, n, r::scaled_packed_tail),
        #[cfg(target_arch = "x86_64")]
        (Op::Scaled, 14) => |i, o, n| run(i, o, n, r::scaled_packed_early),
        #[cfg(target_arch = "x86_64")]
        (Op::Scaled, 15) => |i, o, n| run(i, o, n, r::scaled_octant_fold),
        #[cfg(target_arch = "x86_64")]
        (Op::Scaled, 16) => |i, o, n| run(i, o, n, r::scaled_octant),
        #[cfg(target_arch = "x86_64")]
        (Op::Scaled, 17) => |i, o, n| run(i, o, n, r::scaled_lanes),
        #[cfg(target_arch = "x86_64")]
        (Op::Scaled, 18) => |i, o, n| run(i, o, n, r::scaled_tiny_lanes),
        #[cfg(target_arch = "x86_64")]
        (Op::Scaled, 19) => |i, o, n| run(i, o, n, r::scaled_lanes_tiny::<false>),
        #[cfg(target_arch = "x86_64")]
        (Op::Scaled, 20) => |i, o, n| run(i, o, n, r::scaled_lanes_tiny::<true>),
        (Op::Scaled, 21) => |i, o, n| run(i, o, n, r::scaled_creek),
        _ => unreachable!(),
    }
}

pub fn bits(state: &mut u64) -> u32 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let z = *state;
    let z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (z ^ (z >> 31)) as u32
}

pub fn random(state: &mut u64) -> f32 {
    (bits(state) >> 8) as f32 * (1.0 / 8_388_608.0) - 1.0
}

pub fn axis(state: &mut u64) -> V3 {
    loop {
        let v = V3::new(random(state), random(state), random(state));
        let square = v.dot(v);
        if (0.001..=1.0).contains(&square) {
            return v * square.sqrt().recip();
        }
    }
}

pub fn fixture(op: Op, dataset: usize, input: &mut [Sample]) {
    let mut state = 0x8c6b_1883_cd91_6e3f;
    for sample in input {
        let dataset = if dataset == 4 { [0, 1, 2, 3, 5, 6, 7][bits(&mut state) as usize % 7] } else { dataset };
        let limit = [0.0, 4e-7, 0.5, std::f32::consts::PI, 0.0, 25.0, 500_000.0, 1e8][dataset];
        let angle = random(&mut state) * limit;
        let mut axis = axis(&mut state);
        if matches!(op, Op::Scaled) {
            axis = axis * angle;
        }
        *sample = [axis.x, axis.y, axis.z, angle];
    }
}

fn reference(op: Op, [x, y, z, angle]: Sample) -> [f64; 4] {
    let v = [x, y, z].map(f64::from);
    let (angle, scale) = match op {
        Op::Axis => (f64::from(angle), 1.0),
        Op::Scaled => {
            let [a, b, c] = v;
            let norm = (a * a + b * b + c * c).sqrt();
            // Beyond one turn, compare at the API's rounded single-precision angle.
            // Absolute phase error then comes from the public f32 vector's length.
            let norm = if norm > std::f64::consts::TAU { f64::from(V3::new(x, y, z).length()) } else { norm };
            (norm, if norm == 0.0 { 0.0 } else { norm.recip() })
        }
    };
    let half = angle * 0.5;
    let [a, b, c] = v.map(|x| (x * scale) * half.sin());
    [a, b, c, half.cos()]
}

pub fn error(op: Op, inputs: &[Sample], outputs: &[Sample]) -> f64 {
    let mut max: f64 = 0.0;
    for (&input, &out) in inputs.iter().zip(outputs) {
        for (actual, expected) in out.into_iter().zip(reference(op, input)) {
            if !actual.is_finite() {
                return f64::INFINITY;
            }
            max = max.max((f64::from(actual) - expected).abs());
        }
    }
    max
}

pub fn tolerance(op: Op) -> f64 {
    match op {
        Op::Axis => 1e-7,
        Op::Scaled => 4e-7,
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn names(op: Op) -> &'static [&'static str] {
    match op {
        Op::Axis => &[
            "production",
            "previous",
            "polynomial",
            "reduced",
            "tiny_path",
            "wide_series",
            "combined",
            "always_reduce",
            "previous_call",
            "low_first",
            "estrin",
            "unified",
            "unified_horner",
            "table",
            "table_estrin",
            "unified_table",
            "table3",
            "table3_estrin",
            "table23",
            "plane_abwz",
        ],
        Op::Scaled => &[
            "production",
            "previous",
            "sinc",
            "series",
            "sophus",
            "ordered",
            "f32_series",
            "small_series",
            "previous_call",
            "plane_abwz",
            "early",
            "sse",
            "estrin",
            "packed_tail",
            "packed_early",
            "octant_fold",
            "octant",
            "lanes",
            "tiny_lanes",
            "lanes_tiny",
            "lanes_tiny_estrin",
            "creek",
        ],
    }
}

/// The extended reduction interval, ordinary constructors, and IEEE edge inputs.
pub fn verify() -> [f64; 6] {
    fn ulps(a: f32, b: f32) -> u32 {
        if a == b {
            return 0;
        }
        let key = |v: f32| {
            let i = v.to_bits() as i32;
            if i < 0 { i32::MIN - i } else { i }
        };
        key(a).abs_diff(key(b))
    }

    fn same_special(before: f32, after: f32) {
        if before.is_nan() {
            assert!(after.is_nan(), "expected NaN, got {after}");
        } else {
            assert!(after.is_finite(), "{before} changed to {after}");
            if before == 0.0 && after == 0.0 {
                assert_eq!(before.to_bits(), after.to_bits());
            }
        }
    }

    // Every positive float in the extension, in addition to sampled negative inputs below.
    let extension = 8192.0f32.to_bits()..262_144.0f32.to_bits();
    let mut reduction_ulps = 0;
    for bit in extension.clone() {
        let angle = f32::from_bits(bit);
        let (s, c) = integra_math::trig::sin_cos_reduced_f32(angle);
        let (expected_sine, expected_cosine) = f64::from(angle).sin_cos();
        reduction_ulps = reduction_ulps.max(ulps(s, expected_sine as f32)).max(ulps(c, expected_cosine as f32));
    }
    assert!(reduction_ulps <= 1, "extended reduction: {reduction_ulps} ULP");

    let mut axis_count = 0;
    let mut axis_ulps = 0;
    let mut check_axis = |angle: f32| {
        let previous = previous_axis(V3::X, angle);
        let actual = Quat::from_axis_angle(V3::X, angle);
        for (before, after) in array(previous).into_iter().zip(array(actual)) {
            same_special(before, after);
        }
        if angle.is_finite() {
            let (s, c) = f64::from(angle * 0.5).sin_cos();
            axis_ulps = axis_ulps.max(ulps(actual.x, s as f32)).max(ulps(actual.w, c as f32));
        }
        axis_count += 1;
    };
    for k in -166_887..=166_887 {
        // Test both sides of quadrant boundaries and zeros of either component.
        for offset in [0.0, 0.5] {
            let angle = ((f64::from(k) + offset) * std::f64::consts::PI) as f32;
            for a in [angle.next_down(), angle, angle.next_up()] {
                check_axis(a);
            }
        }
    }
    for half in [0.0, -0.0, 1.0 / 4096.0, std::f32::consts::FRAC_PI_4, 262_144.0, f32::MAX] {
        for a in [half.next_down(), half, half.next_up()] {
            check_axis(a * 2.0);
            check_axis(a * -2.0);
        }
    }

    let mut scaled_count = 0;
    let mut scaled_error = 0.0f64;
    let mut check_scaled = |v: V3| {
        let previous = array(previous_scaled(v, 0.0));
        let actual = array(Quat::from_scaled_axis(v));
        for (before, after) in previous.into_iter().zip(actual) {
            same_special(before, after);
            if v.length() < 1e-7 {
                assert_eq!(before.to_bits(), after.to_bits());
            }
        }
        if v.length().is_finite() {
            let error = error(Op::Scaled, &[[v.x, v.y, v.z, 0.0]], &[actual]);
            scaled_error = scaled_error.max(error);
        }
        scaled_count += 1;
    };
    for len in [0.0, -0.0, 1e-7, 1.0 / 4096.0, 0.5, std::f32::consts::TAU, 524_288.0] {
        for a in [len.next_down(), len, len.next_up()] {
            check_scaled(V3::new(a, -0.0, 0.0));
            check_scaled(V3::new(-a, 0.0, -0.0));
        }
    }
    let mut state = 0x279e_7dc2_8d64_1f32;
    for i in 0..262_144 {
        let raw = f32::from_bits(bits(&mut state));
        check_axis(raw);
        check_scaled(V3::new(raw, f32::from_bits(bits(&mut state)), f32::from_bits(bits(&mut state))));
        let extent = [1e-7, 1.0 / 4096.0, 0.5, 6.3, 524_288.0, 1e8][i % 6];
        let angle = random(&mut state) * extent;
        check_axis(angle);
        check_scaled(axis(&mut state) * angle);
    }
    assert!(axis_ulps <= 1, "axis trigonometry: {axis_ulps} ULP");
    assert!(scaled_error < tolerance(Op::Scaled), "scaled-axis component error: {scaled_error}");
    [
        extension.len() as f64,
        f64::from(reduction_ulps),
        f64::from(axis_count),
        f64::from(axis_ulps),
        f64::from(scaled_count),
        scaled_error,
    ]
}

/// FNV-1a over production's output bits: every 61st binary32 angle below 2^29 (both signs)
/// through `from_axis_angle`, then 2^20 rotation vectors through `from_scaled_axis`. Native
/// and WASM print the same value when they agree on every one of those bits.
pub fn digest() -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut eat = |q: Quat| {
        for v in array(q) {
            hash = (hash ^ u64::from(v.to_bits())).wrapping_mul(0x0100_0000_01b3);
        }
    };
    let mut bits = 0u32;
    while bits < 536_870_912.0f32.to_bits() {
        for sign in [0, 0x8000_0000] {
            eat(Quat::from_axis_angle(V3::new(0.6, -0.8, 0.0), f32::from_bits(bits | sign)));
        }
        bits += 61;
    }
    let mut state = 0x51ce_d1ce_5eed_0001;
    for i in 0..1 << 20 {
        let extent = [1e-7, 1.0 / 4096.0, 0.5, 6.3, 524_288.0, 1e8, 5e8][i % 7];
        eat(Quat::from_scaled_axis(axis(&mut state) * (random(&mut state) * extent)));
    }
    hash
}
