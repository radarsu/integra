//! The simulation tier held to the closed form where they should agree, and to what it adds
//! where they should not.

use crate::*;

const RAMPS: &str = r#"{ "fire": [[0.0, [0, 0, 0]], [1.0, [6, 5, 4]]] }"#;

const SPARKS: &str = r#"{
  "duration": 2.0,
  "layers": [
    { "name": "sparks", "role": "cosmetic", "kind": "sprites", "sprite": "spark", "end": 0.1,
      "spawn": { "burst": 30, "rate": 200 }, "life": [0.6, 1.4], "size": 0.02, "color": [1, 0.6, 0.2], "glow": [8, 0],
      "shape": { "kind": "sphere", "radius": 0.1 }, "offset": [0, 0.5, 0],
      "velocity": { "speed": [2, 6], "direction": "up", "spread": 60 }, "gravity": [0, -12, 0], "drag": 1.5,
      "stretch": 0.02, "simulate": SIM }
  ]
}"#;

const SPLASH: &str = r#"{
  "duration": 2.0,
  "layers": [
    { "name": "drops", "role": "cosmetic", "kind": "sprites", "sprite": "drop", "end": 0.05,
      "spawn": { "burst": 20 }, "life": 1.5, "size": 0.02, "color": [0.6, 0.7, 0.8], "offset": [0, 1.5, 0],
      "velocity": { "speed": [0.5, 1], "direction": "random" }, "gravity": [0, -9.8, 0],
      "simulate": { "collide": { "hit": "die" }, "on_hit": { "spawn": "splash", "count": 3 } } },
    { "name": "splash", "role": "cosmetic", "kind": "sprites", "sprite": "drop", "life": 0.4, "size": 0.01,
      "color": [0.6, 0.7, 0.8], "velocity": { "speed": [0.5, 1.5], "direction": "normal", "spread": 50 },
      "gravity": [0, -9.8, 0], "simulate": {} },
    { "name": "stand-in", "role": "cosmetic", "kind": "sprites", "sprite": "drop", "without": "simulation", "start": 0.4,
      "spawn": { "burst": 20 }, "life": 0.3, "size": 0.01, "color": [0.6, 0.7, 0.8] }
  ]
}"#;

fn library_of(effects: &[(&str, &str)]) -> Result<Library, String> {
    Library::parse(&Sources {
        textures: Vec::new(),
        ramps: RAMPS.as_bytes(),
        effects: effects.iter().map(|(n, t)| (*n, t.as_bytes())).collect(),
        debris: Vec::new(),
    })
}

fn sparks(sim: &str) -> Library {
    library_of(&[("sparks", &SPARKS.replace("SIM", sim))]).unwrap()
}

fn flat(_: f32, _: f32) -> f32 {
    0.0
}

/// `effect` played at `ages` in turn into one output at `high`, simulated or not, over level ground or none.
fn frames(library: &Library, effect: &str, ages: &[f32], simulated: bool, ground: bool) -> Output {
    frames_at(library, effect, ages, simulated, ground, Quality::High)
}

/// `frames` at `quality`.
fn frames_at(library: &Library, effect: &str, ages: &[f32], simulated: bool, ground: bool, quality: Quality) -> Output {
    let id = library.id(effect).unwrap();
    let mut out = Output::default();
    out.simulated = simulated;
    for &age in ages {
        out.clear();
        let instance = Instance { ground: ground.then_some(&flat as &dyn Fn(f32, f32) -> f32), ..Instance::at(id, 11, age, [0.0; 3], [0.0, 0.0, 1.0]) };
        play(library, &instance, quality, &mut out);
    }
    out
}

fn centres(out: &Output) -> Vec<[f32; 3]> {
    let mut c: Vec<[f32; 3]> = out.particles.iter().map(|p| p.center).collect();
    c.sort_by(|a, b| a.partial_cmp(b).unwrap());
    c
}

#[test]
fn a_free_simulated_particle_is_where_the_closed_form_puts_it() {
    let library = sparks("{}");
    for age in [0.05, 0.3, 0.71, 1.2] {
        let closed = centres(&frames(&library, "sparks", &[age], false, false));
        let simulated = centres(&frames(&library, "sparks", &[age], true, false));
        assert_eq!(closed.len(), simulated.len(), "at {age}: as many");
        assert!(!closed.is_empty());
        // Each within 5 mm of one of the closed form's (the last step's remainder carried on by
        // its velocity alone).
        for p in &simulated {
            let nearest = closed.iter().map(|q| integra_math::vec::distance(*p, *q)).fold(f32::INFINITY, f32::min);
            assert!(nearest < 5e-3, "at {age}: {p:?} is {nearest} m from the closed form's");
        }
    }
}

#[test]
fn simulated_sparks_bounce_off_the_ground_where_the_closed_form_falls_through_it() {
    let library = sparks(r#"{ "collide": { "bounce": 0.4, "friction": 0.3 } }"#);
    let ages: Vec<f32> = (0..=60).map(|k| k as f32 / 60.0).collect();
    let closed = frames(&library, "sparks", &[1.0], false, true);
    assert!(closed.particles.iter().any(|p| p.center[1] < -0.2), "the closed form falls through");
    let simulated = frames(&library, "sparks", &ages, true, true);
    assert!(!simulated.particles.is_empty());
    assert!(simulated.particles.iter().all(|p| p.center[1] >= -1e-3), "none under the ground");
    assert!(simulated.particles.iter().filter(|p| p.center[1] < 0.01).count() > 10, "many on it");
}

#[test]
fn embers_that_come_to_rest_lie_still_and_glow_out_over_their_rest() {
    let library = sparks(r#"{ "collide": { "bounce": 0.2, "friction": 0.6, "rest": 1.5 } }"#);
    let ages: Vec<f32> = (0..=96).map(|k| k as f32 / 60.0).collect();
    let out = frames(&library, "sparks", &ages, true, true);
    // Past the longest life (1.4 s), those that settled still lie on the ground.
    assert!(out.particles.len() > 5, "settled embers outlive their life: {}", out.particles.len());
    assert!(out.particles.iter().all(|p| p.center[1].abs() < 1e-3), "on the ground");
    let ages: Vec<f32> = (0..=150).map(|k| k as f32 / 60.0).collect();
    let out = frames(&library, "sparks", &ages, true, true);
    assert!(out.particles.iter().all(|p| p.stretch == [0.0; 3]), "still, by now");
    let closed = frames(&library, "sparks", &[1.6], false, true);
    assert!(closed.particles.is_empty(), "the closed form's are gone");
}

#[test]
fn a_run_reached_a_frame_at_a_time_is_the_run_jumped_to() {
    let library = sparks(r#"{ "collide": { "bounce": 0.4 }, "flow": [{ "kind": "curl", "strength": 1, "scale": 0.5, "evolve": 0.3 }] }"#);
    let ages: Vec<f32> = (0..=37).map(|k| k as f32 / 37.0).collect();
    let stepped = centres(&frames(&library, "sparks", &ages, true, true));
    let jumped = centres(&frames(&library, "sparks", &[1.0], true, true));
    assert_eq!(stepped, jumped);
    // And back: an earlier age is played again from the start.
    let back = centres(&frames(&library, "sparks", &[1.0, 0.4], true, true));
    assert_eq!(back, centres(&frames(&library, "sparks", &[0.4], true, true)));
}

#[test]
fn a_drop_that_lands_splashes_and_the_stand_in_plays_where_nothing_is_simulated() {
    let library = library_of(&[("splash", SPLASH)]).unwrap();
    let ages: Vec<f32> = (0..=40).map(|k| k as f32 / 60.0).collect();
    let out = frames(&library, "splash", &ages, true, true);
    let small = out.particles.iter().filter(|p| (p.size - 0.01).abs() < 1e-4).count();
    assert!(small >= 30, "the drops' splashes: {small}");
    assert!(out.particles.iter().all(|p| p.center[1] >= -1e-3));
    let closed = frames(&library, "splash", &[0.5], false, true);
    assert_eq!(closed.particles.len(), 20 + 20, "the drops in closed form and the stand-in; no splash");
}

#[test]
fn air_moves_simulated_particles() {
    let still = sparks("{}");
    let windy = sparks(r#"{ "flow": [{ "kind": "gust", "strength": 4, "direction": [1, 0, 0] }] }"#);
    let mean_x = |out: &Output| out.particles.iter().map(|p| p.center[0]).sum::<f32>() / out.particles.len() as f32;
    let a = mean_x(&frames(&still, "sparks", &[0.8], true, false));
    let b = mean_x(&frames(&windy, "sparks", &[0.8], true, false));
    assert!(b - a > 0.5, "blown downwind: {a} → {b}");
}

#[test]
fn curl_noise_is_divergence_free() {
    let e = 1e-3;
    for p in [[0.1, 0.2, 0.3], [1.7, -0.4, 2.2], [-3.0, 0.9, 0.05]] {
        let d = |axis: usize| {
            let mut a = p;
            let mut b = p;
            a[axis] += e;
            b[axis] -= e;
            (curl(a, 0.7)[axis] - curl(b, 0.7)[axis]) / (2.0 * e)
        };
        let div = d(0) + d(1) + d(2);
        let size = integra_math::vec::length(curl(p, 0.7));
        assert!(div.abs() < 2e-2 * size.max(1.0), "divergence {div} at {p:?}");
        assert!(size > 0.05 && size < 3.0, "about unit speed: {size}");
    }
}

#[test]
fn a_use_may_simulate_a_layer_of_what_it_uses_and_its_events_name_this_effect_s_layers() {
    let part = r#"{ "part": true, "duration": 1, "layers": [
      { "name": "flecks", "kind": "sprites", "sprite": "spark", "role": "cosmetic", "spawn": { "burst": 4 }, "life": 1, "size": 0.02 } ] }"#;
    let user = r#"{ "duration": 1, "layers": [
      { "use": "flecks", "name": "f", "simulate": { "flecks": { "collide": {}, "on_hit": { "spawn": "puff" } } } },
      { "name": "puff", "kind": "sprites", "sprite": "puff", "role": "cosmetic", "life": 0.5, "size": 0.1, "simulate": {} } ] }"#;
    let library = library_of(&[("flecks", part), ("user", user)]).unwrap();
    let effect = library.effect(library.id("user").unwrap());
    let What::Sprites(e) = &effect.layers[0].what else { panic!() };
    let sim = e.sim.as_ref().expect("simulated by the use");
    assert_eq!(sim.on_hit.as_ref().unwrap().layer, 1, "`puff` is this effect's");
    // Used again, the names follow the layers under the new `use`.
    let outer = r#"{ "duration": 1, "layers": [ { "use": "user", "name": "u" } ] }"#;
    let library = library_of(&[("flecks", part), ("user", user), ("outer", outer)]).unwrap();
    let effect = library.effect(library.id("outer").unwrap());
    let What::Sprites(e) = &effect.layers[0].what else { panic!() };
    assert_eq!(e.sim.as_ref().unwrap().on_hit.as_ref().unwrap().name, "u/puff");
}

#[test]
fn what_cannot_be_simulated_is_an_error_saying_why() {
    let gameplay = SPARKS.replace("\"role\": \"cosmetic\"", "\"role\": \"gameplay\"").replace("SIM", "{}");
    assert!(library_of(&[("g", &gameplay)]).err().unwrap().contains("never simulated"));
    let unknown = SPARKS.replace("SIM", r#"{ "on_death": { "spawn": "sparkz" } }"#);
    assert!(library_of(&[("u", &unknown)]).err().unwrap().contains("sparks"), "names what was meant");
    let plain = SPLASH.replace(r#""gravity": [0, -9.8, 0], "simulate": {} }"#, r#""gravity": [0, -9.8, 0] }"#);
    assert!(library_of(&[("p", &plain)]).err().unwrap().contains("not a simulated sprite layer"));
}

/// What a frame hands the GPU, stepped here as vfx_sim.wgsl steps it (its pool, its rings, its
/// events): the hand-over's bookkeeping held to the CPU tier.
fn emulate(pool: &mut [integra_render::VfxSimParticle], heads: &mut [u32], frame: &integra_render::VfxSimFrame, ground: &dyn Fn(f32, f32) -> f32) {
    use integra_render::vfx_sim::{child, fires, step, BLOCK};
    for [first, count] in frame.clears {
        for p in &mut pool[*first as usize..(*first + *count) as usize] {
            *p = bytemuck::Zeroable::zeroed();
        }
        heads[(*first / BLOCK) as usize] = 0;
    }
    for (slot, p) in frame.births {
        pool[*slot as usize] = *p;
    }
    for k in 0..frame.steps {
        let mut spawned = Vec::new();
        for l in frame.layers {
            if k >= l.steps {
                continue;
            }
            let t0 = l.start + k as f32 * frame.dt;
            let t1 = t0 + frame.dt;
            let mut events = Vec::new();
            for p in &mut pool[l.first as usize..(l.first + l.capacity) as usize] {
                if p.alive() && p.born < t1 {
                    let from = t0.max(p.born);
                    step(l, p, from, t1, ground, &mut events);
                }
            }
            let mut fired = [0u32; 2];
            for e in &events {
                if !fires(l, e) {
                    continue;
                }
                let spec = if e.hit { l.on_hit } else { l.on_death };
                for j in 0..spec[1] {
                    let n = &mut fired[e.hit as usize];
                    if *n < spec[2] {
                        *n += 1;
                        spawned.push((spec[0] as usize, *e, j, t1));
                    }
                }
            }
        }
        for (li, e, j, t1) in spawned {
            let c = &frame.layers[li];
            let head = &mut heads[(c.first / BLOCK) as usize];
            let slot = c.first + *head % c.capacity;
            *head += 1;
            pool[slot as usize] = child(c, &e, j, t1, ground);
        }
    }
}

#[test]
fn a_simulation_handed_to_the_gpu_is_the_one_stepped_here() {
    // `sparks` bounce and chip; `swarm` bursts more than a pool holds at `high` and fewer than at `max`.
    let chips = r#"{ "duration": 2.0, "layers": [
      { "name": "sparks", "role": "cosmetic", "kind": "sprites", "sprite": "spark", "end": 0.1,
        "spawn": { "burst": 30, "rate": 200 }, "life": [0.6, 1.4], "size": 0.02, "color": [1, 0.6, 0.2], "glow": [8, 0],
        "shape": { "kind": "sphere", "radius": 0.1 }, "offset": [0, 0.5, 0],
        "velocity": { "speed": [2, 6], "direction": "up", "spread": 60 }, "gravity": [0, -12, 0], "drag": 1.5,
        "simulate": { "collide": { "bounce": 0.4, "rest": 0.5 }, "on_hit": { "spawn": "chips", "count": 2, "chance": 0.3, "most": 12 } } },
      { "name": "chips", "role": "cosmetic", "kind": "sprites", "sprite": "spark", "life": [0.12, 0.3], "size": 0.01,
        "velocity": { "speed": [1, 2.5], "direction": "normal", "spread": 75, "inherit": 0.25 }, "gravity": [0, -12, 0], "drag": 3,
        "simulate": { "collide": { "bounce": 0.2 } } },
      { "name": "swarm", "role": "cosmetic", "kind": "sprites", "sprite": "spark", "end": 0.05,
        "spawn": { "burst": 3000 }, "life": 2.0, "size": 0.01, "shape": { "kind": "sphere", "radius": 0.5 }, "offset": [0, 1, 0],
        "velocity": { "speed": [0.2, 0.6], "direction": "random" }, "drag": 2, "simulate": {} } ] }"#;
    let library = library_of(&[("chips", chips)]).unwrap();
    let id = library.id("chips").unwrap();
    let effect = library.effect(id);
    let ages: Vec<f32> = (0..=45).map(|k| k as f32 / 45.0).collect();
    let instance = |age: f32| Instance { ground: Some(&flat as &dyn Fn(f32, f32) -> f32), ..Instance::at(id, 11, age, [0.0; 3], [0.0, 0.0, 1.0]) };
    for quality in [Quality::High, Quality::Max] {
        // On the CPU.
        let cpu = frames_at(&library, "chips", &ages, true, true, quality);
        let run = cpu.sims.runs.values().next().expect("a run");
        let swarm = run.pools[2].iter().filter(|k| k.p.alive()).count();
        assert_eq!(swarm, 3000.min(most_in_pool(quality)), "{quality:?}: the swarm as many as its pool holds");
        // Handed over, stepped by the emulation.
        let mut out = Output::default();
        (out.simulated, out.gpu) = (true, true);
        let mut pool = vec![bytemuck::Zeroable::zeroed(); integra_render::vfx_sim::POOL as usize];
        let mut heads = vec![0u32; (integra_render::vfx_sim::POOL / integra_render::vfx_sim::BLOCK) as usize];
        for &age in &ages {
            out.clear();
            play(&library, &instance(age), quality, &mut out);
            emulate(&mut pool, &mut heads, &out.vfx(&[]).sim, &flat);
        }
        assert!(out.particles.is_empty(), "{quality:?}: drawn by the GPU, not here");
        let gpu_run = out.sims.gpu_runs.values().next().expect("a GPU run");
        for (index, _) in effect.layers.iter().enumerate() {
            let [first, count] = gpu_run.ranges[index].expect("a range");
            let mut theirs: Vec<_> = pool[first as usize..(first + count) as usize].iter().filter(|p| p.alive()).map(|p| (p.id, p.position)).collect();
            let mut ours: Vec<_> = run.pools[index].iter().filter(|k| k.p.alive()).map(|k| (k.p.id, k.p.position)).collect();
            theirs.sort_by_key(|t| t.0);
            ours.sort_by_key(|t| t.0);
            assert_eq!(theirs.len(), ours.len(), "{quality:?}, layer {index}: as many alive");
            assert!(
                theirs.iter().zip(&ours).all(|(a, b)| a.0 == b.0 && integra_math::vec::distance(a.1, b.1) < 1e-4),
                "{quality:?}, layer {index}: the same particles"
            );
        }
    }
}

#[test]
fn a_stateless_emitter_curls_in_closed_form() {
    let curling = SPARKS.replace(", \"simulate\": SIM", ", \"curl\": [1.5, 0.5, 0.3]");
    let plain = SPARKS.replace(", \"simulate\": SIM", "");
    let a = library_of(&[("sparks", &plain)]).unwrap();
    let b = library_of(&[("sparks", &curling)]).unwrap();
    let pa = centres(&frames(&a, "sparks", &[0.8], false, false));
    let pb = centres(&frames(&b, "sparks", &[0.8], false, false));
    assert_eq!(pa.len(), pb.len());
    let moved = pa.iter().zip(&pb).map(|(x, y)| integra_math::vec::distance(*x, *y)).sum::<f32>() / pa.len() as f32;
    assert!(moved > 0.2, "carried by its eddies: {moved} m");
    // Played twice, the same (a function of the age alone).
    assert_eq!(pb, centres(&frames(&b, "sparks", &[0.8], false, false)));
}

/// A closed-form particle is carried by its eddies no faster than their strength, however old it
/// is: a long-lived puff of chimney smoke (eddies 2 m across at 0.25 m/s, 9 s of life) drifts, it
/// does not swing metres a frame as it rises through them (what carrying it by the field where it
/// is, times its age, did: 4 m/s at the median, 11 m/s at the 90th percentile).
#[test]
fn closed_form_curl_carries_no_faster_than_its_eddies() {
    let (curl, evolve) = ([0.25, 2.0], 0.08);
    let frame = 1.0 / 60.0;
    let mut fastest = 0.0f32;
    for k in 0..400 {
        let at = [k as f32 * 0.37 - 70.0, 12.0 + (k % 7) as f32, (k * 13 % 29) as f32 - 14.0];
        let born = 900.0 + k as f32 * 0.61;
        for step in 0..540 {
            let a = step as f32 * frame;
            let moved = integra_math::vec::distance(
                integra_render::vfx_curled(at, curl, evolve, born, a + frame),
                integra_render::vfx_curled(at, curl, evolve, born, a),
            );
            fastest = fastest.max(moved / frame);
        }
        // Just born, it sets off as the field where it was born carries it.
        let young = integra_render::vfx_curled(at, curl, evolve, born, 1e-3);
        let field = integra_render::vfx_sim::curl(at.map(|v| v / curl[1]), born * evolve * std::f32::consts::TAU);
        assert!(
            integra_math::vec::distance(young, field.map(|v| v * curl[0] * 1e-3)) < 1e-5,
            "{young:?} against {field:?}"
        );
    }
    // The field itself peaks at a little over three times its strength where its waves line up.
    assert!(fastest <= 3.5 * curl[0], "carried at {fastest} m/s by eddies of {} m/s", curl[0]);
}

#[test]
fn the_gpu_pool_holds_a_frame_of_the_highest_quality() {
    assert_eq!(most_in_pool(Quality::High), MOST_IN_POOL);
    assert_eq!(most_in_pool(Quality::Max), 2 * MOST_IN_POOL);
    assert_eq!(most_in_frame(Quality::Max), 2 * MOST_IN_FRAME);
    assert!(integra_render::vfx_sim::POOL as usize >= most_in_frame(Quality::Max), "the GPU holds what `max` steps a frame");
}
