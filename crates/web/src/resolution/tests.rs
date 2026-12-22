//! Dynamic resolution on simulated machines: a display beating at its refresh, a page's thread
//! doing its own work (and maybe other work its laps do not see), a GPU whose frame costs a fixed
//! part and a part by area, at most two frames in flight, and timestamps coming back a frame after
//! the GPU finished (where it has them).

use super::*;
use std::collections::VecDeque;
use std::rc::Rc;

/// What a frame costs the GPU at second `t`: its fixed part and its part by area at scale 1, ms.
type Gpu = Rc<dyn Fn(f64) -> (f64, f64)>;

#[derive(Clone)]
struct Machine {
    hz: f64,
    timer: bool,
    gpu: Gpu,
    /// The page's own work a frame (its laps), and the page thread's other work its laps do not
    /// see (the browser's style and layout, a script), ms.
    cpu: f64,
    other: f64,
    /// Every frame's costs vary by up to this share either way.
    noise: f64,
    /// Spans (s) the page is hidden, and play covered (a menu).
    hidden: Vec<(f64, f64)>,
    menus: Vec<(f64, f64)>,
    /// Moments (s) the page's thread is held for a while (ms): a load, a shader compiled.
    hitches: Vec<(f64, f64)>,
}

impl Machine {
    fn new(hz: f64, timer: bool, gpu: impl Fn(f64) -> (f64, f64) + 'static) -> Machine {
        Machine {
            hz,
            timer,
            gpu: Rc::new(gpu),
            cpu: 3.0,
            other: 0.0,
            noise: 0.05,
            hidden: vec![],
            menus: vec![],
            hitches: vec![],
        }
    }

    /// What a frame costs the GPU at scale `s` at second `t`, ms, without noise.
    fn cost(&self, t: f64, s: f32) -> f64 {
        let (fixed, area) = (self.gpu)(t);
        fixed + area * f64::from(s * s)
    }
}

/// What a run showed: each change (second, from, to, why), and the frames' gaps by second.
struct Run {
    changes: Vec<(f64, f32, f32, Why)>,
    /// (second, gap ms) of every frame.
    gaps: Vec<(f64, f64)>,
    last: f32,
}

impl Run {
    /// The scale at second `t`.
    fn scale_at(&self, t: f64, ceiling: f32) -> f32 {
        self.changes.iter().take_while(|c| c.0 <= t).last().map_or(ceiling, |c| c.2)
    }

    /// The scale held longest between `from` and `to` (s): where it settled, a trial aside.
    fn held(&self, from: f64, to: f64, ceiling: f32) -> f32 {
        let mut spans: Vec<(f32, f64)> = Vec::new();
        let mut at = from;
        let mut scale = self.scale_at(from, ceiling);
        for c in self.changes.iter().filter(|c| c.0 > from && c.0 < to).chain([&(to, 0.0, 0.0, Why::Room)]) {
            match spans.iter_mut().find(|s| s.0 == scale) {
                Some(span) => span.1 += c.0 - at,
                None => spans.push((scale, c.0 - at)),
            }
            (at, scale) = (c.0, c.2);
        }
        spans.into_iter().max_by(|a, b| a.1.total_cmp(&b.1)).map_or(ceiling, |s| s.0)
    }

    fn changes_between(&self, from: f64, to: f64) -> usize {
        self.changes.iter().filter(|c| (from..to).contains(&c.0)).count()
    }

    /// The second of the last change (0: none).
    fn settled(&self) -> f64 {
        self.changes.last().map_or(0.0, |c| c.0)
    }

    /// The share of frames between `from` and `to` (s) that came within `budget_ms`.
    fn on_time(&self, from: f64, to: f64, budget_ms: f64) -> f64 {
        let frames: Vec<f64> = self.gaps.iter().filter(|g| (from..to).contains(&g.0)).map(|g| g.1).collect();
        frames.iter().filter(|&&g| g <= budget_ms * 1.05).count() as f64 / frames.len().max(1) as f64
    }
}

/// A small, seeded random number generator (xorshift).
struct Random(u64);

impl Random {
    fn jitter(&mut self, share: f64) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        1.0 + share * ((self.0 >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0)
    }
}

const LEAST: f32 = 0.5;

/// `machine` for `seconds` under `resolution` (its ceiling as it stands).
fn play(machine: &Machine, seconds: f64, resolution: &mut Resolution) -> Run {
    let period = 1000.0 / machine.hz;
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let (mut t, mut frame) = (0.0f64, 0u64);
    let mut gpu_free = 0.0f64;
    // Frames submitted: their number, when the GPU finishes them and what they took.
    let mut flight: VecDeque<(u64, f64, f64)> = VecDeque::new();
    let mut finishes: VecDeque<f64> = VecDeque::new();
    let mut timed: Option<(u64, f64)> = None;
    let mut run = Run { changes: vec![], gaps: vec![], last: resolution.scale() };
    let inside = |spans: &[(f64, f64)], s: f64| spans.iter().find(|span| (span.0..span.1).contains(&s)).copied();
    while t < seconds * 1000.0 {
        let second = t / 1000.0;
        if let Some((_, end)) = inside(&machine.hidden, second) {
            // A hidden page gets no frames.
            t = (end * 1000.0 / period).ceil() * period;
            continue;
        }
        while let Some(&(number, finish, ms)) = flight.front() {
            if finish + period > t {
                break;
            }
            timed = Some((number, ms));
            flight.pop_front();
        }
        let scale = resolution.scale();
        let gpu = machine.cost(second, scale) * random.jitter(machine.noise);
        let work = machine.cpu * random.jitter(machine.noise);
        let steer = inside(&machine.menus, second).is_none();
        let timing = if machine.timer { timed } else { None };
        if let Some(change) = resolution.frame(t, work, timing, steer) {
            assert_eq!(change.from, scale);
            run.changes.push((second, change.from, change.to, change.why));
        }
        frame += 1;
        let start = (t + work).max(gpu_free);
        gpu_free = start + gpu;
        flight.push_back((frame, gpu_free, gpu));
        finishes.push_back(gpu_free);
        if finishes.len() > 2 {
            finishes.pop_front();
        }
        // The next frame waits for the page's thread, and for the frame before this one on the
        // GPU (two in flight at most), then for the display's next beat.
        let mut ready = t + work + machine.other;
        if finishes.len() == 2 {
            ready = ready.max(finishes[0]);
        }
        for &(at, ms) in &machine.hitches {
            if (t..t + period).contains(&(at * 1000.0)) {
                ready += ms;
            }
        }
        let next = ((ready / period - 1e-9).ceil() * period).max(t + period);
        run.gaps.push((second, next - t));
        t = next;
    }
    run.last = resolution.scale();
    run
}

fn fresh(ceiling: f32) -> Resolution {
    Resolution::new(LEAST, ceiling)
}

/// The rungs from `ceiling` down, as the controller makes them.
fn rungs(ceiling: f32) -> Vec<f32> {
    let r = fresh(ceiling);
    r.rungs[..r.count].to_vec()
}

/// The rung above `scale` (none at the ceiling).
fn above(ceiling: f32, scale: f32) -> Option<f32> {
    rungs(ceiling).into_iter().rev().find(|&s| s > scale + 1e-6)
}

const BUDGET_60: f64 = 1000.0 / 60.0;

#[test]
fn a_fast_card_keeps_the_presets_own() {
    for timer in [true, false] {
        for hz in [60.0, 120.0, 144.0] {
            let machine = Machine::new(hz, timer, |_| (1.0, 3.0));
            let run = play(&machine, 600.0, &mut fresh(1.0));
            assert!(run.changes.is_empty(), "{hz} Hz, timer {timer}: {:?}", run.changes);
        }
    }
}

#[test]
fn a_slow_card_gets_smaller_pictures_and_keeps_up() {
    for full in [9.0, 16.0, 25.0, 40.0, 60.0] {
        for timer in [true, false] {
            let machine = Machine::new(60.0, timer, move |_| (1.5, full));
            let run = play(&machine, 600.0, &mut fresh(1.0));
            let what = format!("{full} ms by area, timer {timer}: {:?}", run.changes);
            let scale = run.held(500.0, 600.0, 1.0);
            let cost = machine.cost(0.0, scale);
            if scale > LEAST {
                assert!(cost <= BUDGET_60, "{what}: {cost:.1} ms at {scale}");
            }
            // And no smaller than it has to be.
            let could = above(1.0, scale).map_or(f64::MAX, |s| machine.cost(0.0, s));
            let room = if timer { GOOD as f64 * 0.9 } else { 0.6 };
            assert!(could > BUDGET_60 * room, "{what}: {scale} is smaller than it has to be");
            // Changes are seen: few, and soon over.
            let most = if timer { 3 } else { 10 };
            assert!(run.changes.len() <= most, "{what}: {} changes in ten minutes", run.changes.len());
            if timer {
                assert!(run.settled() <= 15.0, "{what}: settled only after {} s", run.settled());
            }
            let late = 1.5 + full > BUDGET_60;
            assert_eq!(run.scale_at(4.5, 1.0) < 1.0, late, "{what}: too late");
        }
    }
}

#[test]
fn a_fixed_cost_is_learned_and_the_step_is_not_too_timid() {
    // Half the frame is fixed: an area-only guess would land too high and need a second step.
    let machine = Machine::new(60.0, true, |_| (10.0, 10.0));
    let run = play(&machine, 600.0, &mut fresh(1.0));
    let cost = machine.cost(0.0, run.last);
    assert!(cost <= BUDGET_60, "{:?}: {cost:.1} ms", run.changes);
    assert!(run.changes.len() <= 2, "{:?}", run.changes);
    // Mostly fixed: only the least would fit, at nearly half the pixels for under a millisecond.
    // It goes only as far as saves something worth seeing.
    let machine = Machine::new(60.0, true, |_| (15.0, 5.0));
    let run = play(&machine, 600.0, &mut fresh(1.0));
    assert!(run.changes.len() <= 2, "{:?}", run.changes);
    assert!(machine.cost(0.0, run.last) <= BUDGET_60 * 1.05, "{:?}", run.changes);
    assert!(run.last > 0.6, "{:?}", run.changes);
}

#[test]
fn a_slow_cpu_never_lowers_the_resolution() {
    for timer in [true, false] {
        // The page's own work is the frame: the GPU has room either way.
        let mut machine = Machine::new(60.0, timer, |_| (2.0, 8.0));
        machine.cpu = 25.0;
        assert!(play(&machine, 600.0, &mut fresh(1.0)).changes.is_empty(), "timer {timer}");
        // The GPU is slower than the display allows but keeps pace with the CPU.
        machine.gpu = Rc::new(|_| (2.0, 18.0));
        let run = play(&machine, 600.0, &mut fresh(1.0));
        assert!(run.changes.is_empty(), "timer {timer}: {:?}", run.changes);
    }
}

#[test]
fn frames_late_for_other_reasons_cost_a_step_tried_rarely() {
    // The page's thread is held by work its laps do not see (the browser's own, a script): the
    // frames are late, but drawing fewer pixels changes nothing.
    for timer in [true, false] {
        let mut machine = Machine::new(60.0, timer, |_| (2.0, 6.0));
        (machine.cpu, machine.other) = (5.0, 16.0);
        let run = play(&machine, 600.0, &mut fresh(1.0));
        assert_eq!(run.last, 1.0, "timer {timer}: {:?}", run.changes);
        let most = if timer { 0 } else { 6 };
        assert!(run.changes.len() <= most, "timer {timer}: {:?}", run.changes);
        assert!(run.changes.iter().all(|c| c.3 != Why::Room), "only undone: {:?}", run.changes);
    }
}

#[test]
fn noise_does_not_make_it_wander() {
    for timer in [true, false] {
        let mut machine = Machine::new(60.0, timer, |_| (2.0, 15.0));
        machine.noise = 0.3;
        let run = play(&machine, 600.0, &mut fresh(1.0));
        let most = if timer { 3 } else { 10 };
        assert!(run.changes.len() <= most, "timer {timer}: {:?}", run.changes);
        assert!(run.on_time(300.0, 600.0, BUDGET_60) > 0.9, "timer {timer}");
    }
}

#[test]
fn a_heavy_moment_passes_and_the_full_picture_comes_back() {
    for timer in [true, false] {
        let machine = Machine::new(60.0, timer, |t| if (60.0..80.0).contains(&t) { (2.0, 24.0) } else { (2.0, 7.0) });
        let run = play(&machine, 200.0, &mut fresh(1.0));
        assert!(run.changes.iter().all(|c| c.0 >= 60.0), "timer {timer}: {:?}", run.changes);
        assert!(run.scale_at(63.5, 1.0) < 0.8, "timer {timer}: {:?}", run.changes);
        let back = if timer { 95.0 } else { 140.0 };
        assert_eq!(run.scale_at(back, 1.0), 1.0, "timer {timer}: {:?}", run.changes);
    }
}

#[test]
fn whoever_leaves_a_hard_place_soon_sees_sharply_again() {
    // Twenty seconds easy, twenty hard, for three minutes: climbs keep failing, so it learns to
    // wait; then an easy place.
    let machine = Machine::new(60.0, true, |t| {
        if t >= 180.0 {
            (3.0, 5.0)
        } else if t % 40.0 < 20.0 {
            (3.0, 9.0)
        } else {
            (3.0, 20.0)
        }
    });
    let mut resolution = fresh(1.0);
    let run = play(&machine, 200.0, &mut resolution);
    assert!(run.changes_between(0.0, 180.0) <= 8, "{:?}", run.changes);
    assert!(run.scale_at(179.0, 1.0) < 1.0, "{:?}", run.changes);
    assert_eq!(run.scale_at(195.0, 1.0), 1.0, "{:?}", run.changes);
}

#[test]
fn a_fast_display_is_chased_only_where_it_costs_little() {
    for timer in [true, false] {
        // 100 frames a second on a 144 Hz display would need much less: it keeps its resolution.
        let machine = Machine::new(144.0, timer, |_| (1.0, 9.0));
        let run = play(&machine, 300.0, &mut fresh(1.0));
        assert!(run.changes.is_empty(), "timer {timer}: {:?}", run.changes);
        let machine = Machine::new(120.0, timer, |_| (1.0, 9.0));
        let run = play(&machine, 300.0, &mut fresh(1.0));
        assert!(run.changes.is_empty(), "timer {timer}: {:?}", run.changes);
    }
    // A little over 144 Hz's budget: two rungs down buy the display's rate.
    let machine = Machine::new(144.0, true, |_| (1.0, 5.5));
    let mut resolution = fresh(1.0);
    let run = play(&machine, 300.0, &mut resolution);
    assert!((resolution.refresh_ms() - 1000.0 / 144.0).abs() < 0.1, "{}", resolution.refresh_ms());
    assert!(run.last < 1.0 && run.last >= rungs(1.0)[FAST_RUNGS], "{:?}", run.changes);
    assert!(machine.cost(0.0, run.last) <= 1000.0 / 144.0, "{:?}", run.changes);
    assert!(run.changes.len() <= 2, "{:?}", run.changes);
    // Far over it: 60 Hz is the budget.
    for timer in [true, false] {
        let machine = Machine::new(144.0, timer, |_| (2.0, 18.0));
        let run = play(&machine, 600.0, &mut fresh(1.0));
        let held = run.held(500.0, 600.0, 1.0);
        assert!(machine.cost(0.0, held) <= BUDGET_60, "timer {timer}: {:?}", run.changes);
        let could = above(1.0, held).map_or(f64::MAX, |s| machine.cost(0.0, s));
        assert!(could > BUDGET_60 * 0.6, "timer {timer}: {:?}", run.changes);
    }
}

#[test]
fn a_slower_display_is_learned() {
    // A 30 Hz beat (a remote desktop, a browser saving power): frames at it are not late.
    for timer in [true, false] {
        let machine = Machine::new(30.0, timer, |_| (2.0, 10.0));
        let mut resolution = fresh(1.0);
        let run = play(&machine, 600.0, &mut resolution);
        assert_eq!(run.last, 1.0, "timer {timer}: {:?}", run.changes);
        assert!(run.changes.len() <= 2, "timer {timer}: {:?}", run.changes);
        assert!((resolution.refresh_ms() - 1000.0 / 30.0).abs() < 0.5, "timer {timer}: {}", resolution.refresh_ms());
    }
}

#[test]
fn a_hidden_page_a_menu_and_hitches_change_nothing() {
    for timer in [true, false] {
        let mut machine = Machine::new(60.0, timer, |_| (2.0, 20.0));
        machine.hidden = vec![(100.0, 130.0), (400.0, 400.5)];
        machine.menus = vec![(300.0, 330.0)];
        // Loads holding the page's thread every few seconds for a minute.
        machine.hitches = (0..20).map(|i| (200.0 + 3.0 * f64::from(i), 180.0)).collect();
        let run = play(&machine, 600.0, &mut fresh(1.0));
        let settled = run.scale_at(99.0, 1.0);
        assert!(settled < 1.0, "timer {timer}: {:?}", run.changes);
        if timer {
            assert_eq!(run.changes_between(99.0, 600.0), 0, "timer {timer}: {:?}", run.changes);
        } else {
            assert!(
                run.changes.iter().filter(|c| c.0 >= 99.0).all(|c| c.3 == Why::Room || c.2 >= settled),
                "{:?}",
                run.changes
            );
        }
    }
    // A machine at its ceiling, its frames held by loads: the hitches lower nothing.
    let mut machine = Machine::new(60.0, false, |_| (2.0, 9.0));
    machine.hitches = (0..60).map(|i| (10.0 + 2.0 * f64::from(i), 120.0)).collect();
    assert!(play(&machine, 200.0, &mut fresh(1.0)).changes.is_empty());
}

#[test]
fn a_changed_preset_starts_afresh_and_keeps_the_display() {
    let machine = Machine::new(144.0, true, |_| (2.0, 30.0));
    let mut resolution = fresh(1.25);
    let run = play(&machine, 60.0, &mut resolution);
    assert!(run.last < 1.0);
    let refresh = resolution.refresh_ms();
    resolution.restart(0.7);
    assert_eq!(resolution.scale(), 0.7);
    assert_eq!(resolution.refresh_ms(), refresh);
    assert_eq!(rungs(0.7).first(), Some(&0.7));
    assert_eq!(rungs(0.7).last(), Some(&LEAST));
    // Never above the ceiling, never below the least.
    for ceiling in [0.4, 0.5, 0.7, 1.0, 1.25, 2.0] {
        let all = rungs(ceiling);
        assert!(all.windows(2).all(|w| w[0] > w[1]), "{ceiling}: {all:?}");
        assert_eq!(all[0], ceiling.max(LEAST));
        assert_eq!(*all.last().unwrap(), LEAST);
    }
    // A card far too slow (ten frames a second) ends at the least, or a rung that costs nearly
    // as little.
    let machine = Machine::new(60.0, true, |_| (2.0, 100.0));
    let last = play(&machine, 120.0, &mut fresh(1.0)).last;
    assert!(last <= rungs(1.0)[rungs(1.0).len() - 2], "{last}");
}

#[test]
fn strange_times_choose_something_sound() {
    let mut resolution = fresh(1.0);
    let all = rungs(1.0);
    let mut now = 0.0;
    for (i, gap) in
        [16.7, 0.0, -5.0, f64::NAN, f64::INFINITY, 1e300, 16.7, 1e-9].into_iter().cycle().take(5000).enumerate()
    {
        now += gap;
        let odd = [f64::NAN, -1.0, 0.0, f64::INFINITY, 1e30][i % 5];
        resolution.frame(now, odd, Some((i as u64, odd)), true);
        assert!(all.contains(&resolution.scale()));
        if !now.is_finite() {
            now = 0.0;
        }
    }
}

/// What one frame costs the controller (`cargo test -p integra-web --lib resolution::tests::cost
/// -- --ignored --nocapture`, on the `dev` profile).
#[test]
#[ignore]
fn cost_of_a_frame() {
    let machine = Machine::new(144.0, true, |t| (2.0, 10.0 + 10.0 * (t / 30.0).sin().abs()));
    let mut resolution = fresh(1.0);
    let started = std::time::Instant::now();
    let run = play(&machine, 3600.0, &mut resolution);
    let elapsed = started.elapsed();
    println!(
        "{} frames simulated and steered in {elapsed:?}: {:.0} ns a frame, simulation included",
        run.gaps.len(),
        elapsed.as_nanos() as f64 / run.gaps.len() as f64
    );
}
