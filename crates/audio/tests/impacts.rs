//! Layered events, duck envelopes, muffles, moments aimed ahead and the look-ahead limiter.

use integra_audio::command::{self, Commands, Params};
use integra_audio::mixer::{CEILING, Limiter};
use integra_audio::spatial::OPEN;
use integra_audio::{Audio, Bank, Clear, Emit, Library, Mixer, Muffle, Pcm, Settings};

const RATE: f32 = 48_000.0;

fn bank(json: serde_json::Value) -> Result<Bank, String> {
    let library: Library = serde_json::from_value(json).map_err(|e| e.to_string())?;
    Bank::new(library)
}

fn library() -> serde_json::Value {
    serde_json::json!({
        "buses": {"effects": {}, "ambience": {}, "impacts": {}, "moments": {"world": false}},
        "sounds": {
            "a": {"recipe": "r", "bus": "impacts", "travels": false, "far": 200},
            "b": {"recipe": "r", "bus": "impacts", "travels": false, "far": 200},
            "c": {"recipe": "r", "bus": "impacts", "travels": false, "far": 200},
            "d": {"recipe": "r", "bus": "impacts", "travels": false, "far": 200},
            "close": {"recipe": "r", "bus": "moments", "spatial": false},
            "bed": {"recipe": "r", "bus": "ambience", "loop": true, "spatial": false},
            "swing": {"recipe": "r", "bus": "moments", "spatial": false, "peak": 0.2},
            "boom1": {"recipe": "r", "bus": "impacts", "spatial": false,
                "duck": {"buses": {"ambience": 0.5}, "hold": 0.2, "release": 0.3}},
            "boom2": {"recipe": "r", "bus": "impacts", "spatial": false,
                "duck": {"buses": {"ambience": 0.8, "effects": 0.3}, "attack": 0.05, "hold": 0.1, "release": 0.2}},
            "far-boom": {"recipe": "r", "bus": "impacts", "near": 50, "far": 400,
                "duck": {"buses": {"ambience": 0.5}, "hold": 1.0, "release": 0.3}}
        },
        "recipes": {"r": {"length": 1.0, "loop": 0.2, "layers": [{"source": {"noise": "white"}}]}},
        "events": {
            "plain": "a",
            "fan": {"layers": [
                {"sound": "a"},
                {"sound": "b", "delay": 0.1},
                {"sound": "c", "chance": 0},
                {"sound": ["d"], "chance": 1, "volume": 0.5}
            ]},
            "reach": {"layers": [
                {"sound": "a", "within": [10, 20]},
                {"sound": "b", "beyond": [10, 20]}
            ]},
            "who": {"layers": [
                {"sound": "close", "who": "mine"},
                {"sound": "b", "who": "others"},
                {"sound": "c"}
            ]},
            "swing": "swing",
            "swing.late": {"layers": [{"sound": "swing", "delay": 0.1}]},
            "hush": {"layers": []}
        }
    })
}

fn audio() -> Audio {
    let mut audio = Audio::new(bank(library()).unwrap(), RATE, Settings::default());
    for sample in 0..audio.bank().samples().len() as u32 {
        audio.loaded(sample, RATE as usize, RATE);
    }
    audio
}

#[derive(Debug)]
struct Play {
    sample: u32,
    offset: f32,
    params: Params,
}

/// What a frame's commands say: the voices started, the buses' gains, the world's filter.
#[derive(Debug, Default)]
struct Frame {
    plays: Vec<Play>,
    buses: Vec<(u32, f32)>,
    world: Option<(f32, f32)>,
}

fn read(words: &[u32]) -> Frame {
    let f = |w: u32| f32::from_bits(w);
    let mut frame = Frame::default();
    let mut at = 0;
    while at < words.len() {
        at += match words[at] {
            command::PLAY => {
                frame.plays.push(Play {
                    sample: words[at + 2],
                    offset: f(words[at + 5]),
                    params: Params::read(&words[at + 7..]).unwrap(),
                });
                15
            }
            command::SET => 10,
            command::STOP => 3,
            command::WORLD => {
                frame.world = Some((f(words[at + 1]), f(words[at + 2])));
                3
            }
            command::BUS => {
                frame.buses.push((words[at + 1], f(words[at + 2])));
                4
            }
            command::REVERB => 4,
            command::MASTER | command::HUSH => 2,
            op => panic!("unexpected command {op}"),
        };
    }
    frame
}

fn frame(audio: &mut Audio, dt: f32) -> Frame {
    audio.update(dt, &mut Clear);
    read(audio.take_commands())
}

fn sample(audio: &Audio, name: &str) -> u32 {
    audio.bank().get(audio.bank().sound(name).unwrap()).samples[0]
}

fn started(frame: &Frame, audio: &Audio) -> Vec<String> {
    let mut names: Vec<String> = frame
        .plays
        .iter()
        .map(|p| {
            let s = audio.bank().sounds().iter().find(|s| s.samples.contains(&p.sample)).unwrap();
            s.name.clone()
        })
        .collect();
    names.sort();
    names
}

#[test]
fn an_event_fans_out_to_every_layer_with_its_delay_and_chance() {
    let mut audio = audio();
    assert!(audio.play_event("fan", Emit::at([0.0, 0.0, -1.0])));
    let first = frame(&mut audio, 0.02);
    assert_eq!(started(&first, &audio), ["a", "d"], "c never plays; b waits for its delay");
    let gain = |name: &str| first.plays.iter().find(|p| p.sample == sample(&audio, name)).unwrap().params.gain[0];
    assert!((gain("d") / gain("a") - 0.5).abs() < 1e-4, "a layer's volume scales its sound");
    let mut elapsed = 0.0;
    let mut b_at = None;
    for _ in 0..20 {
        let f = frame(&mut audio, 0.02);
        elapsed += 0.02;
        if !f.plays.is_empty() {
            assert_eq!(started(&f, &audio), ["b"]);
            b_at = Some(elapsed);
            break;
        }
    }
    let b_at = b_at.expect("the delayed layer starts");
    assert!((0.1..=0.14).contains(&b_at), "b started after {b_at} s");
}

#[test]
fn near_and_far_layers_fade_with_the_listeners_distance() {
    let reach = |d: f32| {
        let bank = bank(library()).unwrap();
        let layers = bank.layers("reach");
        (layers[0].reach(d), layers[1].reach(d))
    };
    assert_eq!(reach(5.0), (1.0, 0.0));
    let (near, far) = reach(15.0);
    assert!((near - 0.5).abs() < 1e-6 && (far - 0.5).abs() < 1e-6);
    assert_eq!(reach(25.0), (0.0, 1.0));

    for (distance, expected) in [(5.0, vec!["a"]), (15.0, vec!["a", "b"]), (25.0, vec!["b"])] {
        let mut audio = audio();
        audio.play_event("reach", Emit::at([0.0, 0.0, -distance]));
        let layered = frame(&mut audio, 0.02);
        assert_eq!(started(&layered, &audio), expected, "at {distance} m");
        if distance == 15.0 {
            let mut plain = self::audio();
            plain.play_event("plain", Emit::at([0.0, 0.0, -distance]));
            let full = frame(&mut plain, 0.02).plays[0].params.gain[0];
            let half = layered.plays.iter().find(|p| p.sample == sample(&audio, "a")).unwrap().params.gain[0];
            assert!((half / full - 0.5).abs() < 1e-4, "{half} vs {full}");
        }
    }
}

#[test]
fn layers_choose_by_who_the_moment_involves() {
    let mut audio = audio();
    audio.play_event("who", Emit::flat());
    assert_eq!(started(&frame(&mut audio, 0.02), &audio), ["b", "c"]);
    audio.play_event("who", Emit::flat().mine());
    assert_eq!(started(&frame(&mut audio, 0.02), &audio), ["c", "close"]);
}

#[test]
fn an_event_of_no_layers_is_named_and_silent() {
    let mut audio = audio();
    assert!(audio.bank().names("hush") && !audio.bank().names("nobody"));
    assert!(audio.bank().event("hush").is_empty());
    assert!(!audio.play_event("hush", Emit::at([0.0, 0.0, -1.0])), "nothing is heard");
    assert!(frame(&mut audio, 0.02).plays.is_empty());
}

#[test]
fn bad_layers_are_refused_naming_their_event() {
    let mut json = library();
    json["events"]["broken"] = serde_json::json!({"layers": [{"sound": "nobody"}]});
    let error = bank(json).unwrap_err();
    assert!(error.contains("event `broken`") && error.contains("nobody"), "{error}");
    for layer in [
        serde_json::json!({"sound": "a", "within": [20, 10]}),
        serde_json::json!({"sound": "a", "beyond": [-1, 10]}),
        serde_json::json!({"sound": "a", "chance": 1.5}),
        serde_json::json!({"sound": "a", "pitch": [1.2, 0.8]}),
        serde_json::json!({"sound": "a", "delay": -0.1}),
    ] {
        let mut json = library();
        json["events"]["broken"] = serde_json::json!({"layers": [layer]});
        let error = bank(json).unwrap_err();
        assert!(error.contains("event `broken`"), "{error}");
    }
    let mut json = library();
    json["sounds"]["a"]["duck"] = serde_json::json!({"buses": {"nowhere": 0.5}, "release": 0.2});
    assert!(bank(json).unwrap_err().contains("nowhere"));
    let mut json = library();
    json["sounds"]["a"]["peak"] = serde_json::json!(3.0);
    assert!(bank(json).unwrap_err().contains("peak"));
}

#[test]
fn sounds_sharing_a_recipe_have_their_own_variants() {
    let bank = bank(library()).unwrap();
    let (a, b) = (bank.get(bank.sound("a").unwrap()), bank.get(bank.sound("b").unwrap()));
    assert_ne!(a.samples, b.samples);
    assert_ne!(bank.render(a.samples[0], RATE).unwrap().data, bank.render(b.samples[0], RATE).unwrap().data);
}

/// The ambience and effects buses' gains, frame by frame, `dt` apart, with what `act` does at each
/// frame's time first.
fn bus_gains(audio: &mut Audio, frames: usize, dt: f32, mut act: impl FnMut(&mut Audio, f32)) -> Vec<(f32, f32, f32)> {
    let ambience = audio.bank().bus("ambience").unwrap();
    let effects = audio.bank().bus("effects").unwrap();
    let mut gains = (1.0, 1.0);
    let mut out = Vec::new();
    for n in 0..frames {
        let t = n as f32 * dt;
        act(audio, t);
        let f = frame(audio, dt);
        for (bus, gain) in f.buses {
            if bus == ambience {
                gains.0 = gain;
            } else if bus == effects {
                gains.1 = gain;
            }
        }
        out.push((t, gains.0, gains.1));
    }
    out
}

fn at(gains: &[(f32, f32, f32)], t: f32) -> (f32, f32) {
    let g = gains.iter().min_by(|a, b| (a.0 - t).abs().total_cmp(&(b.0 - t).abs())).unwrap();
    (g.1, g.2)
}

#[test]
fn duck_envelopes_overlap_and_the_deepest_wins_until_each_releases() {
    let mut audio = audio();
    let (boom1, boom2) = (audio.bank().sound("boom1").unwrap(), audio.bank().sound("boom2").unwrap());
    let gains = bus_gains(&mut audio, 80, 0.01, |audio, t| {
        if t.abs() < 1e-4 {
            audio.play(boom1, Emit::flat());
        }
        if (t - 0.1).abs() < 1e-4 {
            audio.play(boom2, Emit::flat());
        }
    });
    let near = |a: f32, b: f32| (a - b).abs() < 0.02;
    // Boom 1 at once: no attack, held.
    let (ambience, effects) = at(&gains, 0.03);
    assert!(near(ambience, 0.5) && near(effects, 1.0), "{ambience} {effects}");
    // Boom 2 deeper on the ambience, and on the effects too, once its attack is over.
    let (ambience, effects) = at(&gains, 0.17);
    assert!(near(ambience, 0.2) && near(effects, 0.7), "{ambience} {effects}");
    // Both releasing (boom 1 half way, boom 2 half way): the deeper of the two.
    let (ambience, effects) = at(&gains, 0.35);
    assert!(near(ambience, 0.6) && near(effects, 0.85), "{ambience} {effects}");
    // Both over: back to full.
    assert_eq!(at(&gains, 0.75), (1.0, 1.0));
    // Smooth: no frame jumps far once both are ringing down.
    for w in gains.windows(2).filter(|w| w[0].0 > 0.21) {
        assert!((w[1].1 - w[0].1).abs() < 0.1, "{w:?}");
    }
}

#[test]
fn a_duck_begins_when_its_sound_arrives() {
    let mut audio = audio();
    let boom = audio.bank().sound("far-boom").unwrap();
    // 34.3 m: heard a tenth of a second late.
    let gains = bus_gains(&mut audio, 30, 0.01, |audio, t| {
        if t.abs() < 1e-4 {
            audio.play(boom, Emit::at([0.0, 0.0, -34.3]));
        }
    });
    assert_eq!(at(&gains, 0.05).0, 1.0);
    assert!(at(&gains, 0.2).0 < 0.9);
}

#[test]
fn a_muffle_closes_the_world_and_lets_it_open_again() {
    let mut audio = audio();
    let mut world = (OPEN, 1.0);
    let mut track = |audio: &mut Audio| {
        if let Some(w) = frame(audio, 0.01).world {
            world = w;
        }
        world
    };
    track(&mut audio);
    audio.muffle(Muffle { cutoff_hz: 500.0, gain: 0.5, attack: 0.05, hold: 0.1, release: 0.2 });
    let mut seen = Vec::new();
    for _ in 0..40 {
        seen.push(track(&mut audio));
    }
    let (cutoff, gain) = seen[9]; // within the hold
    assert!((cutoff / 500.0 - 1.0).abs() < 0.02 && (gain - 0.5).abs() < 0.01, "{cutoff} {gain}");
    let (cutoff, gain) = seen[1]; // in the attack
    assert!(cutoff > 600.0 && gain > 0.55);
    assert_eq!(*seen.last().unwrap(), (OPEN, 1.0), "open again, exactly");

    // Two at once, over the world's own filter: the lowest cutoff, the lowest gain, times the world's.
    audio.set_world(3000.0, 0.8);
    audio.muffle(Muffle { cutoff_hz: 500.0, gain: 0.5, attack: 0.0, hold: 0.3, release: 0.1 });
    audio.muffle(Muffle { cutoff_hz: 2000.0, gain: 0.3, attack: 0.0, hold: 0.3, release: 0.1 });
    let (cutoff, gain) = track(&mut audio);
    assert!((cutoff / 500.0 - 1.0).abs() < 0.02 && (gain - 0.8 * 0.3).abs() < 0.01, "{cutoff} {gain}");
    for _ in 0..50 {
        track(&mut audio);
    }
    assert_eq!(track(&mut audio), (3000.0, 0.8));
}

#[test]
fn a_moment_ahead_delays_the_start_and_a_moment_passed_starts_into_the_sound() {
    let swing_peak = 0.2;
    // Early: the peak is 0.5 s away, so the sound waits 0.3 s. Its wait runs out within a frame
    // (frames that do not divide it): it starts as far into its sound as the frame ran past it,
    // so it is heard from exactly then, not a frame late.
    let mut audio = audio();
    assert!(audio.play_event_toward("swing", Emit::flat(), 0.5));
    let dt = 0.007;
    let mut when = None;
    for n in 0..100 {
        let f = frame(&mut audio, dt);
        if let Some(p) = f.plays.first() {
            assert!(p.offset > 0.0 && p.offset < dt * RATE, "{}", p.offset);
            when = Some(n as f32 * dt - p.offset / RATE);
            break;
        }
    }
    let when = when.expect("it starts");
    assert!((when - (0.5 - swing_peak)).abs() <= 1e-4, "heard from {when} s");

    // Late: the peak is 0.05 s away, so it starts 0.15 s into its sound, at once.
    let mut audio = self::audio();
    assert!(audio.play_event_toward("swing", Emit::flat(), 0.05));
    let f = frame(&mut audio, 0.01);
    assert!((f.plays[0].offset - (swing_peak - 0.05) * RATE).abs() < 1.0, "{}", f.plays[0].offset);

    // A layer's delay moves its moment.
    let mut audio = self::audio();
    assert!(audio.play_event_toward("swing.late", Emit::flat(), 0.05));
    let f = frame(&mut audio, 0.01);
    assert!((f.plays[0].offset - (swing_peak - 0.15) * RATE).abs() < 1.0, "{}", f.plays[0].offset);

    // Past its end: nothing.
    let mut audio = self::audio();
    assert!(!audio.play_event_toward("swing", Emit::flat(), -2.0));
    assert!(frame(&mut audio, 0.01).plays.is_empty());

    // How long before its moment each must start to be heard whole: its peak, less its delay.
    let audio = self::audio();
    assert!((audio.lead("swing") - swing_peak).abs() < 1e-6);
    assert!((audio.lead("swing.late") - (swing_peak - 0.1)).abs() < 1e-6);
    assert_eq!(audio.lead("fan"), 0.0, "no peaks: at once");

    // Now: from its start, its peak heard after `peak`.
    let mut audio = self::audio();
    assert!(audio.play_event("swing", Emit::flat()));
    assert_eq!(frame(&mut audio, 0.01).plays[0].offset, 0.0);
}

/// Three full-scale transients (each a click into a ringing decay), a few milliseconds apart.
fn transients() -> Vec<Vec<f32>> {
    (0..3)
        .map(|k| {
            let start = 200 + k * 96;
            let mut data = vec![0.0; RATE as usize / 2];
            for (i, s) in data.iter_mut().enumerate().skip(start) {
                let t = (i - start) as f32 / RATE;
                let ring = (std::f32::consts::TAU * (90.0 + 40.0 * k as f32) * t).sin();
                *s = (ring * 0.7 + if i == start { 0.3 } else { 0.0 }) * (-t / 0.08).exp();
            }
            let peak = data.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            data.iter_mut().for_each(|s| *s /= peak);
            data
        })
        .collect()
}

#[test]
fn the_limiter_holds_the_ceiling_with_a_smooth_gain() {
    // Through the mixer: three full-scale transients summed never pass the ceiling.
    let mut mixer = Mixer::new(RATE);
    let mut commands = Commands::default();
    let params = Params { rate: 1.0, gain: [1.0, 1.0], delay: [0.0; 2], cutoff: [OPEN; 2], send: 0.0 };
    for (id, data) in transients().into_iter().enumerate() {
        mixer.load(id as u32, Pcm { channels: 1, rate: RATE, data });
        commands.play(id as u32, id as u32, 0, 0, 0.0, 0.0, &params);
    }
    mixer.apply(&commands.words);
    let (mut left, mut right) = (vec![0.0; RATE as usize / 2], vec![0.0; RATE as usize / 2]);
    mixer.render(&mut left, &mut right);
    let loudest = left.iter().chain(&right).fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(loudest <= CEILING + 1e-5, "{loudest}");
    assert!(loudest > CEILING * 0.9, "it limits, it does not crush: {loudest}");
    let stats = mixer.take_stats();
    assert!(stats.peak > 2.0 && stats.limited < 0.5, "{stats:?}");

    // The gain it applies: never a step.
    let sum: Vec<f32> = {
        let t = transients();
        (0..t[0].len()).map(|i| t[0][i] + t[1][i] + t[2][i]).collect()
    };
    let mut limiter = Limiter::new(RATE, CEILING);
    let mut last = 1.0;
    let mut out = Vec::new();
    for &s in &sum {
        let (l, _, gain) = limiter.run(s, s);
        assert!((gain - last).abs() <= 0.006, "the gain jumped from {last} to {gain}");
        last = gain;
        out.push(l);
    }
    assert!(out.iter().all(|s| s.abs() <= CEILING + 1e-5));
    // Quiet signal passes untouched, only late.
    let mut limiter = Limiter::new(RATE, CEILING);
    let delay = limiter.delay();
    let quiet: Vec<f32> = sum.iter().map(|s| s * 0.2).collect();
    let passed: Vec<f32> = quiet.iter().map(|&s| limiter.run(s, s).0).collect();
    for i in delay..quiet.len() {
        assert_eq!(passed[i], quiet[i - delay]);
    }
}

/// A level falling steadily above the ceiling keeps every frame in the sliding minimum (each
/// needs more gain than the one before it): a slow loud sine's falling half, and a ramp down.
/// The ring holds them all without running over, and the output stays under the ceiling.
#[test]
fn the_limiter_holds_a_level_falling_steadily_above_its_ceiling() {
    let mut sine = Limiter::new(RATE, CEILING);
    for hz in [20.0f32, 30.0] {
        for amplitude in [1.5f32, 2.0] {
            for i in 0..RATE as usize {
                let s = amplitude * (std::f32::consts::TAU * hz * i as f32 / RATE).sin();
                let (l, r, gain) = sine.run(s, -s);
                assert!(l.abs() <= CEILING + 1e-5 && r.abs() <= CEILING + 1e-5, "{l} {r}");
                assert!(gain > 0.0 && gain <= 1.0, "{gain}");
            }
        }
    }
    let mut ramp = Limiter::new(RATE, CEILING);
    let frames = RATE as usize / 4;
    let mut out = Vec::with_capacity(frames);
    for i in 0..frames {
        let s = 3.0 - 2.0 * i as f32 / frames as f32;
        out.push(ramp.run(s, s).0);
    }
    assert!(out.iter().all(|s| s.abs() <= CEILING + 1e-5));
}
