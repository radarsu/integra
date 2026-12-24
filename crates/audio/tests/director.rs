use integra_audio::command::{self, Params};
use integra_audio::{Audio, Bank, Chain, Clear, Emit, Library, Lines, Listener, Mixer, Pcm, Resolved, Settings};

const RATE: f32 = 48_000.0;

fn audio(settings: Settings, length: usize) -> Audio {
    let library: Library = serde_json::from_value(serde_json::json!({
        "buses": {"effects": {}, "interface": {"world": false}},
        "sounds": {
            "loop": {"recipe": "r", "bus": "effects", "loop": true, "travels": false},
            "quiet": {"recipe": "r", "bus": "effects", "loop": true, "travels": false, "priority": 1},
            "shot": {"recipe": "r", "bus": "interface", "priority": 255, "travels": false},
            "varied": {"recipe": "r", "bus": "effects", "loop": true, "travels": false,
                "pitch": [0.8, 1.2], "vary": 0.5},
            "travel": {"recipe": "r", "bus": "effects"},
            "merge": {"recipe": "r", "bus": "effects", "cooldown": 1.0, "travels": false},
            "capped": {"recipe": "r", "bus": "effects", "max": 1, "travels": false}
        },
        "recipes": {"r": {"length": 1.0, "loop": 0.2,
            "layers": [{"source": {"noise": "white"}}]}}
    }))
    .unwrap();
    let bank = Bank::new(library).unwrap();
    let mut audio = Audio::new(bank, RATE, settings);
    for sample in 0..audio.bank().samples().len() as u32 {
        audio.loaded(sample, length, RATE);
    }
    audio
}

#[derive(Debug)]
struct Play {
    slot: u32,
    offset: f32,
    params: Params,
}

fn plays(words: &[u32]) -> Vec<Play> {
    let mut plays = Vec::new();
    let mut at = 0;
    while at < words.len() {
        at += match words[at] {
            command::PLAY => {
                plays.push(Play {
                    slot: words[at + 1],
                    offset: f32::from_bits(words[at + 5]),
                    params: Params::read(&words[at + 7..]).unwrap(),
                });
                15
            }
            command::SET => 10,
            command::STOP | command::WORLD | command::UNLOAD => 3,
            command::BUS | command::REVERB => 4,
            command::MASTER | command::HUSH => 2,
            op => panic!("unexpected command {op}"),
        };
    }
    plays
}

fn frame(audio: &mut Audio, dt: f32) -> Vec<u32> {
    audio.update(dt, &mut Clear);
    audio.take_commands().to_vec()
}

#[test]
fn a_new_short_sound_keeps_its_attack_at_every_frame_rate() {
    for dt in [1.0 / 120.0, 1.0 / 60.0, 1.0 / 30.0, 0.25] {
        let mut audio = audio(Settings::default(), 480);
        let shot = audio.bank().sound("shot").unwrap();
        assert!(audio.play(shot, Emit::flat()));
        let commands = frame(&mut audio, dt);
        let started = plays(&commands);
        assert_eq!(started.len(), 1, "dt={dt}");
        assert_eq!(started[0].offset, 0.0);
        let mut mixer = Mixer::new(RATE);
        let mut data = vec![0.0; 480];
        data[0] = 0.5;
        mixer.load(audio.bank().get(shot).samples[0], Pcm { channels: 1, rate: RATE, data });
        mixer.apply(&commands);
        let (mut left, mut right) = ([0.0; 512], [0.0; 512]);
        mixer.render(&mut left, &mut right);
        // The mix comes out as late as the limiter looks ahead.
        let late = integra_audio::mixer::Limiter::new(RATE, integra_audio::mixer::CEILING).delay();
        assert!(left[late] > 0.0, "the attack was lost at dt={dt}");
        assert!(plays(&frame(&mut audio, 0.02)).is_empty());
        assert_eq!(audio.stats().mixed, 0);
    }
}

#[test]
fn existing_virtual_voices_advance_and_resume_at_their_current_position() {
    let mut audio = audio(Settings::default(), 48_000);
    let shot = audio.bank().sound("shot").unwrap();
    audio.play(shot, Emit::at([1000.0, 0.0, 0.0]));
    assert!(plays(&frame(&mut audio, 0.02)).is_empty());
    audio.listen(Listener { position: [1000.0, 0.0, 0.0], ..Listener::default() });
    let started = plays(&frame(&mut audio, 0.02));
    assert_eq!(started.len(), 1);
    assert!((started[0].offset - 960.0).abs() < 0.01);
}

#[test]
fn holding_updates_pitch_and_preserves_the_original_variation() {
    let mut audio = audio(Settings::default(), 48_000);
    let sound = audio.bank().sound("varied").unwrap();
    audio.hold(1, sound, Emit::flat());
    let first = plays(&frame(&mut audio, 0.02)).remove(0);
    for _ in 0..3 {
        audio.hold(1, sound, Emit::flat());
        assert!(frame(&mut audio, 0.02).is_empty(), "holding must not reroll variation");
    }
    audio.hold(1, sound, Emit::flat().pitch(1.5).volume(0.5));
    let commands = frame(&mut audio, 0.02);
    assert_eq!(commands[0], command::SET);
    assert_eq!(commands[1], first.slot);
    let updated = Params::read(&commands[2..]).unwrap();
    assert!((updated.rate / first.params.rate - 1.5).abs() < 1e-5);
    assert!((updated.gain[0] / first.params.gain[0] - 0.5).abs() < 1e-5);
}

#[test]
fn admission_replaces_inaudible_loops_for_a_critical_sound() {
    let mut audio = audio(Settings { most: 4, ..Settings::default() }, 48_000);
    let sound = audio.bank().sound("loop").unwrap();
    for key in 0..4 {
        audio.hold(key, sound, Emit::at([1000.0, 0.0, 0.0]));
    }
    frame(&mut audio, 0.02);
    let shot = audio.bank().sound("shot").unwrap();
    assert!(audio.play(shot, Emit::flat()));
    assert_eq!(audio.stats().stolen, 1);
    assert_eq!(plays(&frame(&mut audio, 0.02)).len(), 1);
}

#[test]
fn admission_preserves_audible_priority_and_rejects_weaker_requests() {
    let mut audio = audio(Settings { most: 1, ..Settings::default() }, 48_000);
    let shot = audio.bank().sound("shot").unwrap();
    let quiet = audio.bank().sound("quiet").unwrap();
    assert!(audio.play(shot, Emit::flat().volume(0.1)));
    assert!(!audio.play(quiet, Emit::flat().volume(10.0)));
    assert_eq!(audio.stats().refused, 1);
    assert_eq!(audio.stats().stolen, 0);
}

#[test]
fn admission_uses_current_listener_positions() {
    let mut audio = audio(Settings { most: 1, ..Settings::default() }, 48_000);
    let shot = audio.bank().sound("shot").unwrap();
    let quiet = audio.bank().sound("quiet").unwrap();
    assert!(audio.play(shot, Emit::at([0.0, 0.0, 0.0])));
    audio.listen(Listener { position: [1000.0, 0.0, 0.0], ..Listener::default() });
    assert!(audio.play(quiet, Emit::flat()));
}

#[test]
fn full_capacity_and_cooldown_do_not_prevent_same_frame_merges() {
    let mut audio = audio(Settings { most: 1, ..Settings::default() }, 48_000);
    let sound = audio.bank().sound("merge").unwrap();
    assert!(audio.play(sound, Emit::at([0.0, 0.0, -2.0])));
    assert!(audio.play(sound, Emit::at([0.0, 0.0, -2.0])));
    assert_eq!(audio.stats().merged, 1);
    assert_eq!(plays(&frame(&mut audio, 0.02)).len(), 1);
    assert!(!audio.play(sound, Emit::at([0.0, 0.0, -2.0])));
}

#[test]
fn per_sound_limits_still_choose_the_louder_voice() {
    let mut audio = audio(Settings { most: 1, ..Settings::default() }, 48_000);
    let sound = audio.bank().sound("capped").unwrap();
    assert!(audio.play(sound, Emit::flat()));
    assert!(!audio.play(sound, Emit::flat().volume(0.5)));
    assert!(audio.play(sound, Emit::flat().volume(2.0)));
    assert_eq!(plays(&frame(&mut audio, 0.02)).len(), 1);
}

#[test]
fn first_occlusion_checks_obey_the_budget_and_preserve_pending_attacks() {
    let mut audio = audio(Settings { occlusion_per_frame: 2, ..Settings::default() }, 1920);
    let sound = audio.bank().sound("shot").unwrap();
    // Separate held keys prevent merging; these are short held one-shots.
    for key in 0..7 {
        audio.hold(key, sound, Emit::at([0.0, 0.0, -2.0]));
    }
    let mut starts = 0;
    for step in 0..4 {
        if step > 0 {
            for key in 0..7 {
                audio.hold(key, sound, Emit::at([0.0, 0.0, -2.0]));
            }
        }
        let mut lines = 0;
        audio.update(
            1.0 / 30.0,
            &mut Lines(|_, _| {
                lines += 1;
                1.0
            }),
        );
        let stats = audio.stats();
        assert!(stats.asked <= 2, "{stats:?}");
        assert_eq!(stats.lines, lines);
        assert!(lines <= Settings::default().occlusion_lines, "{stats:?}");
        let started = plays(audio.take_commands());
        for start in &started {
            assert_eq!(start.offset, 0.0);
            assert!(start.params.cutoff[0] < 5000.0, "a voice must not start clear through a wall");
        }
        starts += started.len();
    }
    assert_eq!(starts, 7);
}

#[test]
fn first_checks_protect_critical_sounds_before_less_important_voices() {
    let mut audio = audio(Settings { occlusion_per_frame: 1, ..Settings::default() }, 48_000);
    let quiet = audio.bank().sound("quiet").unwrap();
    let shot = audio.bank().sound("shot").unwrap();
    audio.hold(1, quiet, Emit::at([-2.0, 0.0, 0.0]));
    audio.play(shot, Emit::at([2.0, 0.0, 0.0]));
    let mut checked = Vec::new();
    audio.update(
        0.02,
        &mut Lines(|_, to| {
            checked.push(to);
            0.0
        }),
    );
    assert_eq!(checked, [[2.0, 0.0, 0.0]]);
    assert_eq!(audio.stats().mixed, 1);
    assert_eq!(audio.stats().waiting, 1);
}

#[test]
fn travel_time_starts_when_requested_and_arrival_keeps_the_attack() {
    let mut audio = audio(Settings::default(), 48_000);
    let sound = audio.bank().sound("travel").unwrap();
    audio.play(sound, Emit::at([0.0, 0.0, -34.3]));
    assert!(plays(&frame(&mut audio, 0.25)).is_empty());
    assert!(plays(&frame(&mut audio, 0.05)).is_empty());
    let started = plays(&frame(&mut audio, 0.06));
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].offset, 0.0);
}

#[test]
fn command_buffers_are_drained_without_replaying_old_commands() {
    let mut audio = audio(Settings::default(), 48_000);
    let shot = audio.bank().sound("shot").unwrap();
    audio.play(shot, Emit::flat());
    assert_eq!(plays(&frame(&mut audio, 0.02)).len(), 1);
    assert!(audio.take_commands().is_empty());
    assert!(frame(&mut audio, 0.02).is_empty());
    audio.hush(0.0);
    assert_eq!(audio.take_commands()[0], command::HUSH);
    assert!(audio.take_commands().is_empty());
}

/// The samples `words` let go (`UNLOAD`), in order.
fn unloads(words: &[u32]) -> Vec<u32> {
    let mut unloads = Vec::new();
    let mut at = 0;
    while at < words.len() {
        if words[at] == command::UNLOAD {
            unloads.push(words[at + 1]);
        }
        at += match words[at] {
            command::PLAY => 15,
            command::SET => 10,
            command::STOP | command::WORLD | command::UNLOAD => 3,
            command::BUS | command::REVERB => 4,
            command::MASTER | command::HUSH => 2,
            op => panic!("unexpected command {op}"),
        };
    }
    unloads
}

/// `frames` frames of the mixer's left channel.
fn heard(mixer: &mut Mixer, frames: usize) -> Vec<f32> {
    let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
    mixer.render(&mut left, &mut right);
    left
}

#[test]
fn a_sample_let_go_fades_out_its_voices_and_is_missing_until_it_is_made_again() {
    let mut audio = audio(Settings::default(), 48_000);
    let shot = audio.bank().sound("shot").unwrap();
    let sample = audio.bank().get(shot).samples[0];
    let pcm = Pcm { channels: 1, rate: RATE, data: vec![0.5; 48_000] };
    let mut mixer = Mixer::new(RATE);
    mixer.load(sample, pcm.clone());
    assert!(audio.play(shot, Emit::flat()));
    mixer.apply(&frame(&mut audio, 1.0 / 60.0));
    let before = heard(&mut mixer, 2048);
    assert!(before[2047] > 0.1, "it plays");

    audio.unload(sample);
    assert!(!audio.has(sample) && !audio.ready());
    let commands = frame(&mut audio, 1.0 / 60.0);
    assert_eq!(unloads(&commands), [sample], "the mixer told, last");
    assert!(frame(&mut audio, 1.0 / 60.0).is_empty(), "once");
    mixer.apply(&commands);
    assert!(!mixer.has(sample), "nothing starts on it from now on");
    let after = heard(&mut mixer, 9600);
    let step = std::iter::once(before[2047]).chain(after.iter().copied()).collect::<Vec<_>>();
    let jump = step.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0f32, f32::max);
    assert!(jump < 0.01, "faded out, no click: a step of {jump}");
    assert!(after[..9600 - 480].iter().any(|&s| s > 0.05), "not cut at once");
    assert!(after[9600 - 480..].iter().all(|&s| s.abs() < 1e-6), "silent once faded");
    assert_eq!(mixer.take_stats().voices, 0);

    // A sound that needs it is silent and says so; made again, it plays again.
    assert!(!audio.play(shot, Emit::flat()));
    assert_eq!(audio.take_missing(), [sample]);
    audio.loaded(sample, 48_000, RATE);
    mixer.load(sample, pcm);
    assert!(audio.has(sample) && mixer.has(sample));
    assert!(audio.play(shot, Emit::flat()));
    let commands = frame(&mut audio, 1.0 / 60.0);
    assert_eq!(plays(&commands).len(), 1);
    mixer.apply(&commands);
    assert!(heard(&mut mixer, 2048)[2047] > 0.1, "it plays again");
}

#[test]
fn a_sample_given_since_is_not_missing_any_more() {
    let mut audio = audio(Settings::default(), 48_000);
    let shot = audio.bank().sound("shot").unwrap();
    let sample = audio.bank().get(shot).samples[0];
    audio.unload(sample);
    assert!(!audio.play(shot, Emit::flat()));
    audio.loaded(sample, 48_000, RATE);
    assert!(audio.take_missing().is_empty());
}

#[test]
fn a_sample_made_again_before_the_mixer_was_told_is_not_let_go() {
    let mut audio = audio(Settings::default(), 48_000);
    let sample = audio.bank().get(audio.bank().sound("shot").unwrap()).samples[0];
    audio.unload(sample);
    audio.loaded(sample, 48_000, RATE);
    assert!(unloads(&frame(&mut audio, 1.0 / 60.0)).is_empty(), "the new one is the mixer's");
    assert!(audio.has(sample));
    audio.unload(sample);
    audio.unload(sample);
    assert_eq!(unloads(audio.take_commands()), [sample], "a sample not loaded is let go once");
}

#[test]
fn the_mixer_drops_a_sample_let_go_once_its_last_voice_has_faded() {
    let mut mixer = Mixer::new(RATE);
    let pcm = Pcm { channels: 1, rate: RATE, data: vec![0.5; 4_800] };
    mixer.load(3, pcm.clone());
    let mut start = command::Commands::default();
    let params = Params { rate: 1.0, gain: [1.0, 1.0], cutoff: [20_000.0; 2], ..Params::default() };
    start.play(0, 3, 0, command::LOOP, 0.0, 0.0, &params);
    mixer.apply(&start.words);
    assert!(heard(&mut mixer, 1024)[1023] > 0.1);
    let mut unload = command::Commands::default();
    unload.unload(3, 0.0);
    mixer.apply(&unload.words);
    assert!(!mixer.has(3));
    assert!(heard(&mut mixer, 1024)[1023].abs() < 1e-6, "a fade of 0 stops it at once");
    mixer.apply(&start.words);
    assert!(heard(&mut mixer, 1024).iter().all(|s| s.abs() < 1e-6), "nothing plays a sample let go");
    // Loaded again (even while its voices fade out), it is the new one's.
    mixer.load(3, pcm.clone());
    mixer.apply(&start.words);
    let mut fade = command::Commands::default();
    fade.unload(3, 0.5);
    mixer.apply(&fade.words);
    mixer.load(3, pcm);
    mixer.apply(&start.words);
    assert!(heard(&mut mixer, 48_000)[47_999] > 0.1, "playing still, a second on");
}

#[test]
fn what_rang_when_the_space_closed_is_not_heard_when_it_opens_again() {
    let mut mixer = Mixer::new(RATE);
    mixer.load(0, Pcm { channels: 1, rate: RATE, data: vec![0.5; 4_800] });
    let space = |mixer: &mut Mixer, wet: f32| {
        let mut words = command::Commands::default();
        words.reverb(2.0, 0.3, wet);
        mixer.apply(&words.words);
    };
    space(&mut mixer, 0.5);
    let mut words = command::Commands::default();
    words.play(0, 0, 0, 0, 0.0, 0.0, &Params { rate: 1.0, send: 1.0, cutoff: [20_000.0; 2], ..Params::default() });
    mixer.apply(&words.words);
    let rings = |heard: &[f32]| heard.iter().any(|s| s.abs() > 1e-4);
    assert!(rings(&heard(&mut mixer, 9_600)[4_800 + 600..]), "it rings on after the sound");
    space(&mut mixer, 0.0);
    heard(&mut mixer, 24_000);
    space(&mut mixer, 0.5);
    assert!(!rings(&heard(&mut mixer, 24_000)), "nothing sounded since");
}

/// A file of a game's libraries added as it comes: what the bank had keeps its ids (a mixer holds
/// samples by them), what it adds plays once loaded and may name what the bank had; taken out,
/// nothing finds it, and added again each sound comes back to its own id.
#[test]
fn a_file_added_as_it_comes_keeps_what_was_there_and_comes_back_to_its_own() {
    let mut audio = audio(Settings::default(), 4800);
    let (sounds, samples) = (audio.bank().sounds().len(), audio.bank().samples().len());
    let shot = audio.bank().sound("shot").unwrap();
    let file = || -> Library {
        serde_json::from_value(serde_json::json!({
            "sounds": { "owl": {"recipe": "hoot", "bus": "effects", "variants": 2, "travels": false} },
            "recipes": { "hoot": {"length": 0.5, "layers": [{"source": {"noise": "pink"}}]} },
            "events": { "owl.call": "owl", "owl.both": ["owl", "shot"] }
        }))
        .unwrap()
    };
    assert!(audio.bank().event("owl.call").is_empty());
    audio.add(file()).unwrap();
    assert_eq!(audio.bank().sound("shot"), Some(shot), "what was there keeps its id");
    assert_eq!((audio.bank().sounds().len(), audio.bank().samples().len()), (sounds + 1, samples + 2));
    let owl = audio.bank().sound("owl").unwrap();
    assert_eq!(audio.bank().event("owl.both"), [owl, shot], "an event of the file names a sound the bank had");
    assert!(!audio.play_event("owl.call", Emit::flat()), "not loaded yet: silent");
    assert!(!audio.take_missing().is_empty(), "and its samples asked for");
    for sample in samples as u32..audio.bank().samples().len() as u32 {
        audio.loaded(sample, 4800, RATE);
    }
    assert!(audio.play_event("owl.call", Emit::flat()), "loaded: heard");
    let again = audio.add(file()).unwrap_err();
    assert!(again.contains("`hoot` is defined twice"), "a file added twice: {again}");
    let broken: Library = serde_json::from_value(serde_json::json!({ "events": { "bat.call": "bat", "bat.ok": "shot" } })).unwrap();
    assert!(audio.add(broken).unwrap_err().contains("no sound `bat`"));
    assert!(audio.bank().event("bat.ok").is_empty(), "nothing added unless all of it is");

    audio.remove(&file());
    assert!(audio.bank().event("owl.call").is_empty() && audio.bank().sound("owl").is_none());
    audio.add(file()).unwrap();
    assert_eq!(audio.bank().sound("owl"), Some(owl), "back in its own place");
    assert_eq!(audio.bank().samples().len(), samples + 2, "its samples known already");
}

/// A chain of event names comes to the first the data names, most particular first (an event of no
/// layers too: silent on purpose, it stops the chain), or waits where a name before it is one the
/// game waits for; an event taken out and added again is the same event, and what a chain came to
/// follows the bank's events as files come and go.
#[test]
fn a_chain_comes_to_the_most_particular_event_named_or_waits_on_its_file() {
    let mut audio = audio(Settings::default(), 4800);
    let base: Library = serde_json::from_value(serde_json::json!({
        "events": { "step.soil": "shot", "step.hush": {"layers": []} }
    }))
    .unwrap();
    audio.add(base).unwrap();
    let file = || -> Library {
        serde_json::from_value(serde_json::json!({ "events": { "shot.fireball.fly": "loop" } })).unwrap()
    };
    let soil = audio.bank().key("step.soil").unwrap();
    let pending = |name: &str| name.starts_with("shot.fireball.");
    let bank = audio.bank();
    let surface = String::from("grass");
    let step = Chain::of(&["step", &surface]).or(&["step", "soil"]);
    assert_eq!(bank.resolve(&step, pending), Resolved::Named(soil, 1), "no grass of its own: the plain step");
    assert_eq!(bank.resolve(&Chain::of(&["step", "hush"]).or(&["step", "soil"]), pending).event(), bank.key("step.hush"), "silent on purpose stops it");
    let fly = Chain::of(&["shot", "fireball", "fly"]).or(&["shot", "fire", "fly"]).or(&["step", "soil"]);
    assert_eq!(bank.resolve(&fly, pending), Resolved::Pending, "its file is on its way: nothing plainer");
    assert_eq!(bank.resolve(&Chain::of(&["nothing"]), pending), Resolved::Unnamed);
    assert!(!audio.play_event(Resolved::Pending, Emit::flat()), "waiting plays nothing");

    audio.add(file()).unwrap();
    let flies = audio.bank().key("shot.fireball.fly").unwrap();
    assert_eq!(audio.bank().resolve(&fly, pending), Resolved::Named(flies, 0), "its file came");
    assert!(audio.play_event(flies, Emit::flat()), "played by its number");
    audio.remove(&file());
    assert_eq!(audio.bank().resolve(&fly, pending), Resolved::Pending, "let go: waits again");
    assert!(!audio.bank().names(flies) && audio.bank().key("shot.fireball.fly").is_none());
    audio.add(file()).unwrap();
    assert_eq!(audio.bank().key("shot.fireball.fly"), Some(flies), "back as the same event");
    assert_eq!(audio.bank().events().filter(|k| k.starts_with("shot.")).count(), 1);
}

/// An event that cannot start yet (its samples not loaded) keeps trying each frame and starts
/// once it can; one that cannot start in time is dropped.
#[test]
fn an_event_played_within_a_while_starts_once_it_can_or_is_dropped() {
    let library: Library = serde_json::from_value(serde_json::json!({
        "buses": {"interface": {"world": false}},
        "sounds": { "tick": {"recipe": "r", "bus": "interface", "spatial": false} },
        "recipes": {"r": {"length": 0.5, "layers": [{"source": {"noise": "white"}}]}},
        "events": { "ui.tick": "tick" }
    }))
    .unwrap();
    let mut audio = Audio::new(Bank::new(library).unwrap(), RATE, Settings::default());
    assert!(!audio.play_event_within("ui.tick", Emit::flat(), 0.5), "not loaded yet");
    audio.update(0.1, &mut Clear);
    assert!(plays(audio.take_commands()).is_empty());
    audio.loaded(0, 4800, RATE);
    audio.update(0.1, &mut Clear);
    assert_eq!(plays(audio.take_commands()).len(), 1, "started once it could");
    audio.update(1.0, &mut Clear);
    audio.unload(0);
    audio.take_commands();
    assert!(!audio.play_event_within("ui.tick", Emit::flat(), 0.3));
    for _ in 0..5 {
        audio.update(0.1, &mut Clear);
    }
    audio.loaded(0, 4800, RATE);
    audio.update(0.1, &mut Clear);
    assert!(plays(audio.take_commands()).is_empty(), "too late by then: dropped");
}
