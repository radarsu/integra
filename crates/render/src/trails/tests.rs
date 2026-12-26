use super::*;

/// A blade a metre long, its hilt half a metre from the middle it is swung about, turning in a
/// plane tilted against the ground at `rate` radians a second.
fn swung(time: f32, rate: f32) -> TrailBlade {
    let (sin, cos) = (rate * time).sin_cos();
    let out = [cos, 0.3 * sin, (1.0f32 - 0.09).sqrt() * sin];
    let body = [0.0, 1.2, 0.0];
    TrailBlade { hilt: add(body, scale(out, 0.5)), tip: add(body, scale(out, 1.5)), carrier: body, cut: 1.0 }
}

fn camera() -> Camera {
    Camera { eye: [0.0, 2.2, 6.0], target: [0.0, 1.2, 0.0], fov_y: 0.9, near: 0.1, far: 100.0, up: Camera::UP }
}

/// `trails` after `frames` frames of `rate` radians a second, `fps` of them a second.
fn after(trails: &mut Trails, spec: &TrailSpec, frames: usize, fps: f32, rate: f32) {
    for i in 0..=frames {
        let time = i as f32 / fps;
        trails.begin(f64::from(time));
        trails.blade(7, spec, swung(time, rate));
    }
}

fn unlimited() -> TrailSpec {
    TrailSpec { screen: 1.0, ..TrailSpec::default() }
}

/// How far a trail sweeps from its first cross section with any life left to its last, radians.
fn swept(points: &[TrailPoint]) -> f32 {
    points.windows(2).map(|p| turn([[0.0, 1.2, 0.0], p[0].tip], [[0.0, 1.2, 0.0], p[1].tip]).1).sum()
}

#[test]
fn a_fast_swing_at_a_low_frame_rate_runs_on_its_circle() {
    // 20 radians a second at 30 frames a second: 38° between poses; and 16 frames a second: 72°.
    for (fps, rate) in [(30.0, 20.0), (16.0, 20.0), (240.0, 20.0)] {
        let mut trails = Trails::default();
        after(&mut trails, &unlimited(), (fps * 0.4) as usize, fps, rate);
        let frame = trails.build(&camera(), 1.6);
        assert_eq!(frame.strips.len(), 1);
        for p in frame.points {
            let (tip, inner) = (distance(p.tip, [0.0, 1.2, 0.0]), distance(p.inner, [0.0, 1.2, 0.0]));
            assert!((tip - 1.5).abs() < 0.004, "{fps} frames a second: the edge at {tip} m off a circle of 1.5");
            assert!((inner - 0.95).abs() < 0.006, "{fps} frames a second: the body at {inner} m off a circle of 0.95");
        }
        for pair in frame.points.windows(2) {
            assert!(swept(pair) < STEP * 1.3, "{fps} frames a second: {} radians between cross sections", swept(pair));
        }
        // The same stretch of time behind the blade at any frame rate.
        let expected = rate * unlimited().life;
        assert!(
            (swept(frame.points) - expected).abs() < 0.12,
            "{fps} frames a second: swept {} of {expected}",
            swept(frame.points)
        );
    }
}

#[test]
fn a_long_frame_makes_no_wedge() {
    let mut trails = Trails::default();
    let spec = unlimited();
    after(&mut trails, &spec, 12, 60.0, 20.0);
    // A frame of a fifth of a second: the blade is 230° on.
    trails.begin(0.4);
    trails.blade(7, &spec, swung(0.4, 20.0));
    let frame = trails.build(&camera(), 1.6);
    assert!(frame.is_empty(), "nothing is drawn across the gap: {} cross sections", frame.points.len());
    // And it goes on from there.
    for i in 1..4 {
        let time = 0.4 + i as f32 / 60.0;
        trails.begin(f64::from(time));
        trails.blade(7, &spec, swung(time, 20.0));
    }
    let frame = trails.build(&camera(), 1.6);
    assert_eq!(frame.strips.len(), 1);
    assert!((swept(frame.points) - 1.0).abs() < 0.05, "from the frame after the gap: {}", swept(frame.points));
}

#[test]
fn a_blade_that_jumps_with_its_carrier_leaves_nothing_between() {
    let mut trails = Trails::default();
    let spec = unlimited();
    after(&mut trails, &spec, 12, 60.0, 20.0);
    let mut blade = swung(13.0 / 60.0, 20.0);
    for p in [&mut blade.hilt, &mut blade.tip, &mut blade.carrier] {
        p[0] += 8.0;
    }
    trails.begin(13.0 / 60.0);
    trails.blade(7, &spec, blade);
    let frame = trails.build(&camera(), 1.6);
    assert!(frame.points.iter().all(|p| p.tip[0] < 2.0), "it was put there, not swung there");
}

#[test]
fn a_blade_that_is_only_carried_or_slow_cuts_nothing() {
    let spec = unlimited();
    // Carried at a run: fast over the ground, still against its carrier.
    let mut trails = Trails::default();
    for i in 0..20 {
        let time = i as f32 / 60.0;
        let mut blade = swung(0.0, 0.0);
        for p in [&mut blade.hilt, &mut blade.tip, &mut blade.carrier] {
            p[2] += 25.0 * time;
        }
        trails.begin(f64::from(time));
        trails.blade(1, &spec, blade);
    }
    assert!(trails.build(&camera(), 1.6).is_empty());
    // Turned slowly.
    let mut trails = Trails::default();
    after(&mut trails, &spec, 30, 60.0, 2.0);
    assert!(trails.build(&camera(), 1.6).is_empty());
}

#[test]
fn a_blade_held_at_contact_lets_its_trail_die_and_starts_again_where_it_stood() {
    let spec = unlimited();
    for fps in [30.0f32, 60.0, 144.0] {
        let mut trails = Trails::default();
        // Swung for 0.2 s, held for 0.2 s, swung on.
        let at = |time: f32| swung(time.min(0.2) + (time - 0.4).max(0.0), 20.0);
        let mut i = 0;
        let mut show = |until: f32, trails: &mut Trails| {
            while i as f32 / fps <= until {
                let time = i as f32 / fps;
                trails.begin(f64::from(time));
                trails.blade(7, &spec, at(time));
                i += 1;
            }
        };
        show(0.38, &mut trails);
        assert!(trails.build(&camera(), 1.6).is_empty(), "{fps} frames a second: gone while it stands");
        show(0.47, &mut trails);
        let frame = trails.build(&camera(), 1.6);
        assert_eq!(frame.strips.len(), 1);
        let stood = swung(0.2, 20.0).tip;
        let (first, last) = (frame.points[0], frame.points[frame.points.len() - 1]);
        assert!(distance(first.tip, stood) < 0.05, "{fps} frames a second: from where it stood");
        // What it swept since has the age of when it swept it: the start is as old as the start.
        assert!(last.age < 1e-3 && first.age > 0.35, "{fps} frames a second: ages {} to {}", last.age, first.age);
        for p in frame.points {
            assert!((distance(p.tip, [0.0, 1.2, 0.0]) - 1.5).abs() < 0.01);
        }
    }
}

#[test]
fn a_blade_swung_back_draws_no_loop() {
    let mut trails = Trails::default();
    let spec = unlimited();
    // Out to 1.2 radians and back at 30 frames a second.
    for i in 0..=6 {
        let time = i as f32 / 30.0;
        let angle = 1.2 - (1.2f32 - 0.6 * i as f32).abs();
        trails.begin(f64::from(time));
        trails.blade(7, &spec, swung(angle, 1.0));
        for p in trails.build(&camera(), 1.6).points {
            let far = distance(p.tip, [0.0, 1.2, 0.0]);
            assert!((far - 1.5).abs() < 0.05, "the edge {far} m out of a circle of 1.5");
        }
    }
}

#[test]
fn a_trail_takes_no_more_of_the_picture_than_its_look_allows() {
    // From above, close: the blade sweeps across most of the picture.
    let camera = Camera { eye: [0.0, 3.8, 0.9], target: [0.0, 1.2, 0.0], ..camera() };
    let share = |screen: f32| {
        let mut trails = Trails::default();
        after(&mut trails, &TrailSpec { screen, life: 0.2, blade: [0.0, 1.0], ..TrailSpec::default() }, 12, 60.0, 20.0);
        let frame = trails.build(&camera, 1.6);
        let view = camera.view(1.6);
        let place = |p: [f32; 3]| view.project(p).expect("in front").0.map(|c| c.clamp(0.0, 1.0));
        let area: f32 = frame
            .points
            .windows(2)
            .map(|p| {
                let [a, b, c, d] = [p[0].inner, p[0].tip, p[1].inner, p[1].tip].map(place);
                let shown = 0.5 * (p[0].show * (1.0 - p[0].age) + p[1].show * (1.0 - p[1].age));
                0.5 * ((d[0] - a[0]) * (c[1] - b[1]) - (d[1] - a[1]) * (c[0] - b[0])).abs() * shown
            })
            .sum();
        area * frame.strips[0].look.more[1]
    };
    let whole = share(1.0);
    assert!(whole > 0.15, "it would cover {whole} of the picture");
    for most in [0.1, 0.05, 0.02] {
        let held = share(most);
        assert!(held < most * 1.1 && held > most * 0.6, "held to {held} of {most}");
    }
}

#[test]
fn an_arc_runs_from_its_tail_to_its_head() {
    let mut trails = Trails::default();
    trails.begin(1.0);
    let arc = TrailArc {
        centre: [1.0, 1.0, 1.0],
        across: [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        head: 0.5,
        sweep: -1.5,
        radii: [0.4, 1.0],
        ages: [0.1, 1.0],
        show: 1.0,
        ends: 0.0,
    };
    trails.arc(&unlimited(), &arc);
    trails.arc(&unlimited(), &TrailArc { show: 0.0, ..arc });
    trails.arc(&unlimited(), &TrailArc { head: f32::NAN, ..arc });
    let frame = trails.build(&camera(), 1.6);
    assert_eq!(frame.counts().0, 1, "one worth drawing");
    let (tail, head) = (frame.points[0], frame.points[frame.points.len() - 1]);
    assert!((tail.age, head.age) == (1.0, 0.1));
    let at = |angle: f32| [1.0 + angle.cos(), 1.0, 1.0 + angle.sin()];
    assert!(distance(head.tip, at(0.5)) < 1e-5 && distance(tail.tip, at(2.0)) < 1e-5);
    // It runs the way its blade did, and its streaks with it.
    assert!(head.along > tail.along);
    assert!(dot(head.way, sub(head.tip, tail.tip)) > 0.0);
}

#[test]
fn a_blade_thrown_back_leaves_two_cuts_and_no_noose() {
    // Swung, parried, and thrown back the way it came, a hand's breadth higher.
    let back = |time: f32| {
        let turned = 20.0 * (time - 2.0 * (time - 0.15).max(0.0));
        let mut blade = swung(turned / 20.0, 20.0);
        blade.tip[1] += 0.1 * smoothstep(0.14, 0.16, time);
        blade
    };
    let mut trails = Trails::default();
    let spec = TrailSpec { life: 0.2, ..unlimited() };
    for i in 0..=30 {
        let time = i as f32 / 120.0;
        trails.begin(f64::from(time));
        trails.blade(7, &spec, back(time));
    }
    let frame = trails.build(&camera(), 1.6);
    let turn_at = frame.points.iter().min_by(|a, b| a.show.total_cmp(&b.show)).expect("a trail");
    assert!(turn_at.show < 0.05, "it opens where it is thrown back: {}", turn_at.show);
    assert!(distance(turn_at.tip, back(0.15).tip) < 0.3, "and there alone");
    let whole = frame.points.iter().filter(|p| p.show > 0.95).count();
    assert!(whole * 2 > frame.points.len(), "{whole} of {} cross sections whole", frame.points.len());
}

#[test]
fn nothing_is_allocated_once_the_blades_were_all_out() {
    let mut trails = Trails::default();
    let spec = unlimited();
    let mut held = (0, 0, 0);
    for i in 0..600 {
        let time = i as f32 / 60.0;
        trails.begin(f64::from(time));
        for key in 0..4 {
            // Each put away for half of every second.
            if (time + 0.25 * key as f32).fract() < 0.5 {
                trails.blade(key, &spec, swung(time, 20.0));
            }
        }
        let strips = trails.build(&camera(), 1.6).counts().0;
        assert!(strips <= 4);
        let now = (trails.points.capacity(), trails.strips.capacity(), trails.trails.len() + trails.spare.len());
        if i > 120 {
            assert_eq!(now, held, "frame {i}");
        }
        held = now;
    }
    assert!(trails.trails.iter().chain(&trails.spare).all(|t| t.poses.capacity() == POSES));
}

/// What a trail costs the processor (`cargo test -p integra-render --release trails::tests::cost -- --ignored --nocapture`).
#[test]
#[ignore = "a measurement"]
fn cost() {
    for blades in [1u64, 4, 16] {
        let mut trails = Trails::default();
        let (frames, spec) = (20_000, TrailSpec::default());
        let start = std::time::Instant::now();
        let mut points = 0;
        for i in 0..frames {
            let time = i as f32 / 60.0;
            trails.begin(f64::from(time));
            for key in 0..blades {
                trails.blade(key, &spec, swung(time + key as f32, 20.0));
            }
            points += std::hint::black_box(trails.build(&camera(), 1.6)).points.len();
        }
        let each = start.elapsed().as_secs_f64() * 1e6 / frames as f64 / blades as f64;
        println!(
            "{blades} blades: {each:.2} µs a trail a frame, {} cross sections each",
            points / frames as usize / blades as usize
        );
    }
}
