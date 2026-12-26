use integra_math::vec;

use crate::*;

const EPS: f32 = 1e-5;

#[test]
fn envelope_rises_holds_and_falls() {
    let e = Envelope::new(0.1, 0.2, 0.4);
    assert_eq!(e.at(-0.01), 0.0);
    assert_eq!(e.at(0.0), 0.0);
    let mid = e.at(0.05);
    assert!((mid - 0.5).abs() < EPS, "smooth attack is half way at half time: {mid}");
    assert!(e.at(0.02) < 0.15 && e.at(0.08) > 0.85, "smooth: slow at both ends");
    assert_eq!(e.at(0.1), 1.0);
    assert_eq!(e.at(0.25), 1.0);
    assert_eq!(e.at(0.29), 1.0);
    // Ease-out release: most of the fall happens early.
    assert!(e.at(0.4) < 0.5, "{}", e.at(0.4));
    let mut last = 1.0;
    for i in 0..=40 {
        let v = e.at(0.3 + i as f32 * 0.01);
        assert!(v <= last + EPS);
        last = v;
    }
    assert_eq!(e.at(0.71), 0.0);
    assert!(e.done(0.71) && !e.done(0.69));
    assert_eq!(Envelope::new(0.0, 0.1, 0.0).at(0.0), 1.0, "no attack starts at full");
}

#[test]
fn trauma_decays_and_shakes_within_bounds() {
    let spec = TraumaSpec::default();
    let mut t = Trauma::new(spec, 7);
    assert_eq!(t.sample(1.234), Shake::default(), "no trauma, no shake");
    t.add(0.7);
    t.add(0.7);
    assert_eq!(t.level(), 1.0, "clamped");
    let mut moved = false;
    for i in 0..2000 {
        let s = t.sample(i as f32 * 0.0137);
        assert!(s.yaw.abs() <= spec.max_yaw.to_radians() + EPS);
        assert!(s.pitch.abs() <= spec.max_pitch.to_radians() + EPS);
        assert!(s.roll.abs() <= spec.max_roll.to_radians() + EPS);
        for a in 0..3 {
            assert!(s.offset[a].abs() <= spec.max_offset[a] + EPS);
        }
        moved |= s.yaw != 0.0 && s.offset[2] != 0.0;
    }
    assert!(moved);
    // Channels move independently.
    let s = t.sample(0.5);
    assert_ne!(s.yaw / spec.max_yaw, s.pitch / spec.max_pitch);
    // Smooth: nearby times give nearby shakes (no white noise).
    let max_step = spec.max_yaw.to_radians() * 0.1;
    for i in 0..1000 {
        let time = i as f32 * 0.01;
        let (a, b) = (t.sample(time), t.sample(time + 0.001));
        assert!((a.yaw - b.yaw).abs() < max_step, "jump at {time}");
        assert!((a.offset[0] - b.offset[0]).abs() < spec.max_offset[0] * 0.1);
    }
    // Deterministic per seed, different across seeds.
    let mut same = Trauma::new(spec, 7);
    same.add(1.0);
    assert_eq!(same.sample(3.3), t.sample(3.3));
    let mut other = Trauma::new(spec, 8);
    other.add(1.0);
    assert_ne!(other.sample(3.3), t.sample(3.3));
    // Exponent: half trauma shakes a quarter as hard with the default square.
    let mut half = Trauma::new(spec, 7);
    half.add(0.5);
    let (h, f) = (half.sample(2.0), t.sample(2.0));
    assert!((h.roll - f.roll * 0.5f32.powf(spec.exponent)).abs() < EPS);
    // Linear decay to exactly zero.
    t.update(0.25);
    assert!((t.level() - (1.0 - spec.decay * 0.25)).abs() < EPS);
    for _ in 0..100 {
        t.update(0.1);
    }
    assert_eq!(t.level(), 0.0);
    assert_eq!(t.sample(5.0), Shake::default());
}

#[test]
fn camera_kick_swings_to_its_peak_and_back() {
    let mut k = CameraKick::new(KickSpec::default());
    k.kick(Kick { offset: [0.0, 0.0, 0.2], turn: [0.0, 0.05, 0.0], fov: -0.1 });
    let (mut back, mut pitch, mut fov) = (0f32, 0f32, 0f32);
    for _ in 0..240 {
        k.update(1.0 / 120.0);
        back = back.max(k.offset()[2]);
        pitch = pitch.max(k.turn()[1]);
        fov = fov.min(k.fov());
    }
    assert!((back - 0.2).abs() < 0.005, "{back}");
    assert!((pitch - 0.05).abs() < 0.002, "{pitch}");
    assert!((fov + 0.1).abs() < 0.003, "{fov}");
    for _ in 0..1200 {
        k.update(1.0 / 60.0);
    }
    assert!(k.at_rest());
}

#[test]
fn attenuation_edges() {
    let a = Attenuation { inner: 2.0, outer: 10.0, exponent: 2.0 };
    assert_eq!(a.gain(0.0), 1.0);
    assert_eq!(a.gain(2.0), 1.0);
    assert_eq!(a.gain(10.0), 0.0);
    assert_eq!(a.gain(50.0), 0.0);
    assert!((a.gain(6.0) - 0.25).abs() < EPS);
    assert!(a.gain(3.0) > a.gain(4.0));
    let step = Attenuation { inner: 5.0, outer: 5.0, exponent: 1.0 };
    assert_eq!((step.gain(4.9), step.gain(5.1)), (1.0, 0.0));
}

#[test]
fn dilations_overlap_deepest_wins_and_expire() {
    let mut d = Dilations::<u32>::new(4);
    assert_eq!(d.pace(1), 1.0);
    d.dip(1, Dip { depth: 0.4, attack: 0.0, hold: 0.5, release: 0.0 });
    d.dip(1, Dip { depth: 0.6, attack: 0.0, hold: 0.1, release: 0.0 });
    d.dip(2, Dip { depth: 0.2, attack: 0.0, hold: 1.0, release: 0.0 });
    d.update(0.01);
    assert!((d.pace(1) - 0.4).abs() < EPS, "deepest wins: {}", d.pace(1));
    assert!((d.pace(2) - 0.8).abs() < EPS);
    assert_eq!(d.pace(3), 1.0, "others keep their pace");
    d.update(0.2);
    assert!((d.pace(1) - 0.6).abs() < EPS, "the deeper one ended: {}", d.pace(1));
    assert_eq!(d.len(), 2);
    d.update(0.5);
    assert_eq!(d.pace(1), 1.0);
    assert_eq!(d.len(), 1);
    d.update(1.0);
    assert!(d.is_empty());

    // Never stops a figure.
    d.dip(5, Dip { depth: 1.0, attack: 0.0, hold: 1.0, release: 0.0 });
    assert!(d.pace(5) > 0.0);
    d.forget(5);
    assert_eq!(d.pace(5), 1.0);

    // Bounded: a full store replaces the dip closest to its end, never grows.
    let mut d = Dilations::<u32>::new(2);
    d.dip(1, Dip { depth: 0.5, hold: 0.1, ..Dip::default() });
    d.dip(2, Dip { depth: 0.5, hold: 2.0, ..Dip::default() });
    d.dip(3, Dip { depth: 0.5, hold: 1.0, ..Dip::default() });
    assert_eq!(d.len(), 2);
    assert_eq!(d.pace(1), 1.0);
    assert!(d.pace(2) < 1.0 && d.pace(3) < 1.0);
}

fn pose() -> CameraPose {
    CameraPose { eye: [1.0, 5.0, -3.0], target: [4.0, 1.5, 7.0], up: [0.0, 1.0, 0.0], fov_y: 1.0 }
}

#[test]
fn camera_feel_at_rest_returns_the_base_pose_exactly() {
    let feel = CameraFeel::new(TraumaSpec::default(), KickSpec::default(), 3);
    assert_eq!(feel.apply(pose(), 12.5, 1.0), pose());
    let mut shaken = feel;
    shaken.shake(1.0);
    shaken.kick(Kick { offset: [0.1, 0.1, 0.1], turn: [0.1, 0.1, 0.1], fov: 0.1 });
    shaken.update(0.02);
    assert_eq!(shaken.apply(pose(), 12.5, 0.0), pose(), "the setting off turns it all off");
    assert_ne!(shaken.apply(pose(), 12.5, 1.0), pose());
}

#[test]
fn camera_feel_offsets_and_rolls_in_the_cameras_basis() {
    let base = pose();
    let view = vec::normalize_or_zero(vec::sub(base.target, base.eye));
    let distance = vec::length(vec::sub(base.target, base.eye));

    // A pure push back moves eye and target together, straight back along the view.
    let mut feel = CameraFeel::new(TraumaSpec::default(), KickSpec::default(), 0);
    feel.kick(Kick { offset: [0.0, 0.0, 0.3], ..Kick::default() });
    feel.update(0.05);
    let p = feel.apply(base, 0.0, 1.0);
    let moved = vec::sub(p.eye, base.eye);
    assert!(vec::length(moved) > 0.0);
    assert!((vec::dot(vec::normalize_or_zero(moved), view) + 1.0).abs() < 1e-4, "moved backward");
    assert!(vec::length(vec::sub(vec::sub(p.target, base.target), moved)) < 1e-5);

    // Roll keeps the view, keeps `up` unit and perpendicular to it.
    let mut feel = CameraFeel::new(TraumaSpec::default(), KickSpec::default(), 0);
    feel.kick(Kick { turn: [0.0, 0.0, 0.3], ..Kick::default() });
    feel.update(0.05);
    let p = feel.apply(base, 0.0, 1.0);
    let new_view = vec::sub(p.target, p.eye);
    assert!((vec::length(new_view) - distance).abs() < 1e-4);
    assert!(vec::length(vec::sub(vec::normalize_or_zero(new_view), view)) < 1e-5, "roll alone does not move the view");
    assert!((vec::length(p.up) - 1.0).abs() < 1e-5);
    assert!(vec::dot(p.up, view).abs() < 1e-5);
    assert!(p.up[1] < 0.999, "up tilted");

    // Full shake and kick: up stays unit and perpendicular, the target stays at its distance.
    let mut feel = CameraFeel::new(TraumaSpec::default(), KickSpec::default(), 9);
    feel.shake(1.0);
    feel.kick(Kick { offset: [0.1, -0.1, 0.2], turn: [0.1, -0.05, 0.2], fov: 0.1 });
    for i in 0..30 {
        feel.update(1.0 / 60.0);
        let p = feel.apply(base, i as f32 / 60.0, 0.8);
        let view = vec::sub(p.target, p.eye);
        assert!((vec::length(view) - distance).abs() < 1e-3);
        assert!((vec::length(p.up) - 1.0).abs() < 1e-5);
        assert!(vec::dot(p.up, vec::normalize_or_zero(view)).abs() < 1e-5);
    }

    // Positive yaw turns left; positive pitch looks up.
    let level = CameraPose { eye: [0.0; 3], target: [0.0, 0.0, -10.0], up: [0.0, 1.0, 0.0], fov_y: 1.0 };
    let mut feel = CameraFeel::new(TraumaSpec::default(), KickSpec::default(), 0);
    feel.kick(Kick { turn: [0.1, 0.1, 0.0], ..Kick::default() });
    feel.update(0.05);
    let p = feel.apply(level, 0.0, 1.0);
    assert!(p.target[0] < 0.0 && p.target[1] > 0.0, "{:?}", p.target);
}

#[test]
fn profile_parses_and_escalates() {
    let json = r#"{
        "sound": "impact.light",
        "splash": "spark",
        "roles": {
            "striker": {
                "dilation": { "depth": 0.3, "attack": 0.01, "hold": 0.04, "release": 0.12 },
                "shake": 0.15,
                "kick": { "back": -0.04, "pitch": -0.6, "fov": -1.0 },
                "marker": true,
                "sound": "confirm"
            },
            "struck": {
                "dilation": { "depth": 0.6, "hold": 0.08, "release": 0.2 },
                "shake": 0.4,
                "kick": { "back": 0.12, "yaw": 1.5, "roll": 2.0 },
                "flash": { "color": [1, 1, 1], "amount": 0.8, "hold": 0.03, "fade": 0.1 },
                "pulse": { "radius": 0.2, "amount": 0.5, "tint": [1, 0.9, 0.8], "chroma": 0.3, "duration": 0.25 },
                "edge": { "amount": 0.6, "tint": [0.8, 0.1, 0.1], "duration": 0.4 },
                "react": 1.0,
                "muffle": { "cutoff_hz": 900, "gain": 0.7, "attack": 0.02, "hold": 0.1, "release": 0.4 }
            },
            "near": {
                "shake": 0.1,
                "attenuation": { "inner": 1, "outer": 12, "exponent": 2 },
                "pulse": { "radius": 0.3, "amount": 0.8, "duration": 0.4 }
            }
        },
        "steps": [
            { "hit": 2, "scale": 1.2, "pitch": 1 },
            { "hit": 3, "scale": 1.4, "pitch": 2 },
            { "final": true, "scale": 1.5, "pitch": -3, "sound": "impact.heavy" },
            { "felled": true, "scale": 1.25 }
        ]
    }"#;
    let p: Profile = serde_json::from_str(json).unwrap();
    assert!(p.roles.striker.marker && !p.roles.struck.marker);
    assert_eq!(p.roles.struck.dilation.unwrap().attack, 0.0, "omitted fields default");
    assert_eq!(p.roles.near.sound, None);
    let kick = p.roles.struck.kick.unwrap().kick();
    assert_eq!(kick.offset, [0.0, 0.0, 0.12]);
    assert!((kick.turn[0] - 1.5f32.to_radians()).abs() < EPS);

    let first = p.resolve(1, false, false);
    assert_eq!((first.scale, first.pitch, first.sound), (1.0, 0.0, Some("impact.light")));
    assert_eq!(first.rate(), 1.0);
    let second = p.resolve(2, false, false);
    assert!((second.scale - 1.2).abs() < EPS && second.pitch == 1.0);
    let last = p.resolve(3, true, false);
    assert!((last.scale - 1.4 * 1.5).abs() < EPS);
    assert_eq!((last.pitch, last.sound), (-1.0, Some("impact.heavy")));
    assert!(last.scale > second.scale && second.scale > first.scale, "escalates");
    let felling = p.resolve(3, true, true);
    assert!((felling.scale - 1.4 * 1.5 * 1.25).abs() < EPS);
    assert!((semitones_to_rate(12.0) - 2.0).abs() < EPS);

    assert!(p.roles.near.shake_at(0.5) == 0.1 && p.roles.near.shake_at(20.0) == 0.0);
    assert_eq!(p.roles.near.pulse_at(0.5).map(|p| p.amount), Some(0.8));
    assert!(p.roles.near.pulse_at(6.5).is_some_and(|p| p.amount < 0.8 && p.amount > 0.0), "fades");
    assert_eq!(p.roles.near.pulse_at(20.0), None, "none beyond its reach");

    // Unknown fields are refused.
    assert!(serde_json::from_str::<Profile>(r#"{ "roles": { "struck": { "shkae": 1 } } }"#).is_err());
    // Everything may be omitted.
    let empty: Profile = serde_json::from_str("{}").unwrap();
    assert_eq!(empty.resolve(4, true, true), Resolved { scale: 1.0, pitch: 0.0, sound: None, heavy: false });
    // It round-trips.
    let back: Profile = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(back, p);
}

#[test]
fn a_flash_runs_out_from_where_it_landed_and_further_the_harder_the_blow() {
    let light = Flash::default();
    let heavy = light.scaled(3.0);
    assert!(light.at(0.0) > light.at(light.hold + light.fade * 0.5), "brightest as it lands");
    assert_eq!(light.at(light.hold + light.fade), 0.0, "and gone");
    assert!(light.front(0.0) > 0.0 && light.front(0.0) < light.front(light.run), "it runs out");
    assert!((light.front(10.0) - light.reach).abs() < EPS, "no further than its reach");
    assert!((heavy.front(10.0) - 3.0 * light.reach).abs() < EPS);
    assert!(heavy.amount <= 1.0 && heavy.amount > light.amount && heavy.fade > light.fade);
}

#[test]
fn a_figure_keeps_its_last_few_flashes_and_no_storage_grows() {
    let flash = |amount: f32| Flash { amount, hold: 0.1, fade: 0.1, ..Flash::default() };
    let mut flashes: Flashes<u32, u8> = Flashes::new(4);
    for (at, amount) in [(0, 0.9), (1, 0.2), (2, 0.6)] {
        flashes.flash(7, at, flash(amount));
    }
    flashes.flash(7, 3, flash(0.5));
    let mut kept: Vec<u8> = flashes.on(7).map(|f| f.at).collect();
    kept.sort_unstable();
    assert_eq!(kept, [0, 2, 3], "the faintest gave its place");
    // Another figure's, then one past the capacity: the faintest of all makes room.
    flashes.flash(8, 4, flash(0.3));
    flashes.flash(9, 5, flash(0.8));
    assert_eq!((flashes.len(), flashes.on(8).count(), flashes.on(9).count()), (4, 0, 1));
    flashes.flash(9, 6, Flash { amount: 0.0, ..Flash::default() });
    assert_eq!(flashes.on(9).count(), 1, "a flash of nothing is none");
    flashes.forget(7);
    assert_eq!(flashes.len(), 1);
    flashes.update(0.3);
    assert!(flashes.is_empty());
}

#[test]
fn the_strongest_has_the_screen_and_the_rest_give_way() {
    let spec = ScreenSpec::default();
    let at = |at: [f32; 2], radius: f32, amount: f32| Spot { at, radius, amount };
    let aside = [0.05, 0.5];
    // Alone, each is shown as asked, up to the most of its kind.
    let lines = Claims { lines: 0.3, ..Claims::default() };
    assert!((spec.grant(&lines, None, 1.8).lines - 0.3).abs() < EPS);
    let wash = Claims { wash: 1.0, ..Claims::default() };
    assert!((spec.grant(&wash, None, 1.8).wash - spec.wash.most).abs() < EPS);
    // A blow while running: the blow, the lines all but gone.
    let both = Claims { pulses: [at(aside, 0.1, 0.5), Spot::default()], lines: 0.4, wash: 0.6, ..Claims::default() };
    let shown = spec.grant(&both, None, 1.8);
    assert!(shown.pulses[0].amount > 0.4 && shown.lines < 0.03 && shown.wash < 0.01, "{shown:?}");
    // Never more in all than the strongest asked.
    let all = Claims { pulses: [at(aside, 0.1, 0.5), at(aside, 0.1, 0.5)], edge: 0.5, lines: 0.4, wash: 0.2, rush: 0.5 };
    let shown = spec.grant(&all, None, 1.8);
    let sum = shown.pulses[0].amount + shown.pulses[1].amount + shown.edge + shown.lines + shown.wash + shown.rush;
    assert!(sum <= 0.5 + EPS, "{sum}");
    assert_eq!(spec.grant(&Claims::default(), None, 1.8), Claims::default());
}

#[test]
fn nothing_wide_is_laid_over_the_middle_or_the_foe() {
    let spec = ScreenSpec::default();
    let pulse = |at: [f32; 2], radius: f32| Claims {
        pulses: [Spot { at, radius, amount: 0.6 }, Spot::default()],
        ..Claims::default()
    };
    let amount = |at, radius, foe| spec.grant(&pulse(at, radius), foe, 1.8).pulses[0].amount;
    let (middle, corner) = ([0.5, 0.5], [0.02, 0.02]);
    assert!((amount(middle, 0.05, None) - 0.6).abs() < EPS, "a small one is shown whole");
    assert!(amount(middle, 0.3, None) < 0.1, "a wide one thinned");
    assert!((amount(corner, 0.3, None) - 0.6).abs() < EPS, "out of the way, whole");
    assert!(amount(corner, 0.3, Some([0.1, 0.1])) < 0.1, "but not over the foe");
}
