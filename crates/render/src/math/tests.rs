use super::Mat4;

type Matrix = [[f32; 4]; 4];

fn check_product(a: Matrix, b: Matrix) {
    let product = Mat4(a).mul(&Mat4(b)).0;
    for c in 0..4 {
        for r in 0..4 {
            // Preserve the original f32 sum, including cancellation and signed zero.
            let previous: f32 = (0..4).map(|k| a[k][r] * b[c][k]).sum();
            assert_eq!(product[c][r].to_bits(), previous.to_bits(), "[{c}][{r}]: {a:?} * {b:?}");
            let terms = std::array::from_fn::<_, 4, _>(|k| f64::from(a[k][r]) * f64::from(b[c][k]));
            let reference: f64 = terms.iter().sum();
            let magnitude: f64 = terms.iter().map(|v| v.abs()).sum();
            assert!((f64::from(product[c][r]) - reference).abs() <= 4.0 * f64::from(f32::EPSILON) * magnitude);
        }
    }
}

#[test]
fn both_multiplication_kernels_give_the_same_bits() {
    // The VEX kernel (x86-64 with AVX) and the lane kernel (baseline, browser) must agree on
    // every bit, infinities, signed zeros and subnormals included. Which payload survives
    // when two NaNs meet is not part of it: LLVM commutes the lane kernel's operands as it
    // likes, and WebAssembly leaves NaN bits unspecified.
    let bits = |v: f32| if v.is_nan() { u32::MAX } else { v.to_bits() };
    let special = [
        0.0,
        -0.0,
        1.0,
        -1.0,
        f32::MIN_POSITIVE,
        -f32::from_bits(1),
        f32::MAX,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::from_bits(0x7fc0_1234),
        f32::from_bits(0xffa0_0001),
        3.0e38,
        1.0e-30,
    ];
    let mut seed = 7u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed
    };
    for round in 0..200_000 {
        let mut pick = || {
            let word = next();
            match (word >> 28, round % 4) {
                (0..=2, 0) | (0, _) => special[(word as usize >> 8) % special.len()],
                _ => ((word >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0) * [1.0, 100.0, 1e-3][word as usize % 3],
            }
        };
        let a: Matrix = std::array::from_fn(|_| std::array::from_fn(|_| pick()));
        let b: Matrix = std::array::from_fn(|_| std::array::from_fn(|_| pick()));
        let dispatched = Mat4(a).mul(&Mat4(b)).0.map(|c| c.map(bits));
        let lanes = Mat4(a).mul_lanes(&Mat4(b)).0.map(|c| c.map(bits));
        assert_eq!(dispatched, lanes, "{a:?} * {b:?}");
        #[cfg(target_arch = "x86_64")]
        if std::is_x86_feature_detected!("avx") {
            // SAFETY: the processor supports AVX.
            let vex = unsafe { super::vex::mul(&a, super::vex::columns(&b), &b) }.map(|c| c.map(bits));
            assert_eq!(vex, lanes, "{a:?} * {b:?}");
        }
    }
}

#[test]
fn multiplication_keeps_column_order_and_float_results() {
    let identity = std::array::from_fn(|c| std::array::from_fn(|r| f32::from(c == r)));
    let a = [[2.0, -3.0, 4.0, 0.0], [0.5, 6.0, -7.0, 0.0], [-8.0, 9.0, 10.0, 0.0], [11.0, -12.0, 13.0, 1.0]];
    assert_eq!(Mat4(a).mul(&Mat4(identity)).0, a);
    assert_eq!(Mat4(identity).mul(&Mat4(a)).0, a);
    check_product(a, a);
    for zero in [0.0, -0.0] {
        check_product([[zero; 4]; 4], a);
        check_product(a, [[zero; 4]; 4]);
    }
    // Distinct columns catch reversed operands and accidental transposes.
    let b = [[0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 0.0], [2.0, 3.0, 4.0, 1.0]];
    check_product(a, b);
    assert_ne!(Mat4(a).mul(&Mat4(b)).0, Mat4(b).mul(&Mat4(a)).0);

    let mut seed = 42u32;
    let mut random = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
    };
    for _ in 0..10_000 {
        let a = std::array::from_fn(|_| std::array::from_fn(|_| random() * 100.0));
        let b = std::array::from_fn(|_| std::array::from_fn(|_| random() * 100.0));
        check_product(a, b);
        let view = Mat4::look_at([random() * 100.0, 10.0, random() * 100.0], [0.0; 3], [0.0, 1.0, 0.0]);
        check_product(Mat4::perspective(1.1, 1.7, 0.1, 500.0).0, view.0);
        check_product(Mat4::orthographic(-20.0, 30.0, -10.0, 40.0, 0.1, 500.0).0, view.0);
    }
}

// Independent f64 Gauss-Jordan elimination with partial pivoting; no cofactor formulas.
fn reference(m: Matrix) -> [[f64; 4]; 4] {
    let mut a = [[0.0f64; 8]; 4];
    for r in 0..4 {
        for c in 0..4 {
            a[r][c] = f64::from(m[c][r]);
        }
        a[r][r + 4] = 1.0;
    }
    for i in 0..4 {
        let pivot = (i..4).max_by(|&x, &y| a[x][i].abs().total_cmp(&a[y][i].abs())).unwrap();
        a.swap(i, pivot);
        let d = a[i][i];
        assert_ne!(d, 0.0);
        for value in &mut a[i] {
            *value /= d;
        }
        for r in 0..4 {
            if r != i {
                let k = a[r][i];
                for c in 0..8 {
                    a[r][c] -= k * a[i][c];
                }
            }
        }
    }
    std::array::from_fn(|c| std::array::from_fn(|r| a[r][c + 4]))
}
fn check(m: Matrix) {
    let expected = reference(m);
    let actual = Mat4(m).inverse().0;
    for c in 0..4 {
        for r in 0..4 {
            let error = (f64::from(actual[c][r]) - expected[c][r]).abs() / (1.0 + expected[c][r].abs());
            assert!(error < 1e-5, "{m:?}, [{c}][{r}]: {error}");
            for (left, right) in [(m, actual), (actual, m)] {
                let product = (0..4).map(|k| f64::from(left[k][r]) * f64::from(right[c][k])).sum::<f64>();
                assert!((product - f64::from(r == c)).abs() < 2e-3, "{m:?}, [{c}][{r}]: residual {product}");
            }
        }
    }
}
#[test]
fn inverse_handles_basis_permutations_and_singular_blocks() {
    // Every permutation includes matrices with zero diagonal entries or singular 2x2 blocks.
    for a in 0..4 {
        for b in 0..4 {
            for c in 0..4 {
                for d in 0..4 {
                    let order = [a, b, c, d];
                    if (0..4).any(|i| (i + 1..4).any(|j| order[i] == order[j])) {
                        continue;
                    }
                    let mut m = [[0.0; 4]; 4];
                    for i in 0..4 {
                        m[i][order[i]] = 1.0;
                    }
                    check(m);
                }
            }
        }
    }
    check([[2.0, 1.0, 0.0, 0.0], [0.3, 3.0, -0.7, 0.0], [0.8, -0.2, -4.0, 0.0], [12.0, -9.0, 7.0, 1.0]]);
}
#[test]
fn inverse_keeps_the_small_determinant_guard() {
    assert_eq!(Mat4([[0.0; 4]; 4]).inverse().0, [[0.0; 4]; 4]);
    let mut m = [[1.0, 2.0, 3.0, 4.0], [1.0, 2.0, 3.0, 4.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    assert_eq!(Mat4(m).inverse().0, [[0.0; 4]; 4]);
    let cutoff = 1e-20f32.to_bits();
    for bits in cutoff - 1..=cutoff + 1 {
        for sign in [-1.0, 1.0] {
            m = [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, f32::from_bits(bits) * sign],
            ];
            if bits < cutoff {
                assert_eq!(Mat4(m).inverse().0, [[0.0; 4]; 4]);
            } else {
                check(m);
            }
        }
    }
    for scale in [1e-4, 0.1, 1.0, 100.0, 1e4] {
        check([[scale, 0.0, 0.0, 0.0], [0.0, scale, 0.0, 0.0], [0.0, 0.0, scale, 0.0], [0.0, 0.0, 0.0, scale]]);
    }
}
#[test]
fn inverse_matches_elimination_on_dense_and_camera_matrices() {
    let mut seed = 42u32;
    let mut random = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
    };
    for _ in 0..10_000 {
        let mut m = std::array::from_fn::<_, 4, _>(|_| std::array::from_fn(|_| random()));
        for (i, column) in m.iter_mut().enumerate() {
            column[i] += 4.0;
        }
        check(m);
        let view = Mat4::look_at(
            [random() * 100.0, 10.0 + random() * 5.0, random() * 100.0],
            [random() * 10.0, 0.0, random() * 10.0],
            [0.0, 1.0, 0.0],
        );
        let projection = Mat4::perspective(0.8 + random() * 0.3, 1.7, 0.1, 500.0);
        check(projection.mul(&view).0);
        let projection = Mat4::orthographic(-20.0, 30.0, -10.0, 40.0, 0.1, 500.0);
        check(projection.mul(&view).0);
    }
}

#[test]
fn perspective_lens_is_within_three_quarters_of_a_step() {
    // Against f64's tan (relative error ~1e-16): within 0.73 of an f32 step for every fov a
    // camera can have (to pi), around the reduction at pi/2, and either sign. `1 / tan` in f32
    // was within 1.49.
    let step = |v: f64| f64::from((v as f32).abs().next_up() - (v as f32).abs());
    let mut worst = 0.0f64;
    let mut fov = 1e-6f32;
    while fov < std::f32::consts::PI {
        for aspect in [1.0f32, 16.0 / 9.0, 0.37, 3.1] {
            for sign in [1.0f32, -1.0] {
                let [x, y] = super::lens(sign * fov, aspect);
                let cot = 1.0 / (f64::from(sign * fov) * 0.5).tan();
                for (actual, exact) in [(y, cot), (x, cot / f64::from(aspect))] {
                    let e = (f64::from(actual) - exact).abs() / step(exact);
                    assert!(e <= 0.73, "fov {fov} aspect {aspect}: {actual} vs {exact} ({e} steps)");
                    worst = worst.max(e);
                }
            }
        }
        fov = (fov * 1.0007).next_up();
    }
    // Every float near the reduction (fov pi/2, half angle pi/4), where the fraction is least
    // exact, and up to pi.
    let quarter = std::f32::consts::FRAC_PI_2.to_bits();
    for bits in (quarter - 200_000..quarter + 200_000).chain(std::f32::consts::PI.to_bits() - 4096..=std::f32::consts::PI.to_bits()) {
        let [_, y] = super::lens(f32::from_bits(bits), 1.0);
        let cot = 1.0 / (f64::from(f32::from_bits(bits)) * 0.5).tan();
        assert!((f64::from(y) - cot).abs() / step(cot) <= 0.73);
    }
    assert!(worst > 0.25, "{worst}");
    // Edge cases as `1 / tan` gives them.
    assert_eq!(super::lens(0.0, 1.0), [f32::INFINITY; 2]);
    assert_eq!(super::lens(-0.0, 1.0), [f32::NEG_INFINITY; 2]);
    assert_eq!(super::lens(1.0, 0.0)[0], f32::INFINITY);
    assert!(super::lens(f32::NAN, 1.0).iter().all(|v| v.is_nan()));
    assert!(super::lens(1.0, f32::NAN)[0].is_nan());
    let [_, y] = super::lens(std::f32::consts::PI, 1.0);
    assert!(y.abs() < 1e-7, "{y}");
    let wide = 4.0f32;
    assert_eq!(super::lens(wide, 2.0), [1.0 / (wide * 0.5).tan() / 2.0, 1.0 / (wide * 0.5).tan()]);
}
