use integra_audio::bank::Preparation;
use integra_audio::{Bank, Library, Recipe, Recorded, synth};

#[test]
fn yielding_preserves_noise_oscillators_filters_repeats_and_stereo() {
    let recipe: Recipe = serde_json::from_str(
        r#"{
        "length": 0.04, "loop": 0.01, "stereo": true,
        "layers": [
            {"source": {"noise": "pink"}, "drive": 0.5, "pan": -0.3,
             "filter": {"lowpass": [4000, 300], "highpass": 50}},
            {"source": {"tone": {"wave": "saw", "freq": [200, 100],
                "fm": {"ratio": 2.7, "index": [0.4, 0.1]}}},
             "wobble": {"rate": 20, "depth": 0.3, "to": "pitch"}},
            {"source": {"crackle": {"rate": 400}}, "start": 0.002,
             "repeat": {"every": 0.01, "jitter": 0.2, "vary": 0.2, "fade": 0.8}},
            {"source": {"bubbles": {"rate": 800, "freq": [200, 800]}}, "pan": 0.4}
        ]}"#,
    )
    .unwrap();
    let expected = synth::render(&recipe, 123, 48_000.0);
    for budget in [1, 7, 128, 4096, usize::MAX] {
        let mut render = synth::Render::new(recipe.clone(), 123, 48_000.0);
        assert!(!render.step(0));
        let mut steps = 0;
        while !render.step(budget) {
            steps += 1;
            assert!(steps < 100_000);
        }
        assert_eq!(render.finish().unwrap(), expected, "budget={budget}");
    }
}

#[test]
fn an_unfinished_sample_cannot_be_loaded() {
    let recipe: Recipe = serde_json::from_str(
        r#"{"length": 0.04,
        "layers": [{"source": {"noise": "white"}}]}"#,
    )
    .unwrap();
    let mut render = synth::Render::new(recipe, 0, 48_000.0);
    assert!(!render.step(1));
    assert!(render.finish().is_none());
}

#[test]
fn a_recording_is_known_by_its_length_and_decoded_from_flac_in_steps() {
    let mut library: Library = serde_json::from_str(
        r#"{
        "buses": {"effects": {}},
        "sounds": {"a": {"recordings": ["take"], "bus": "effects"},
                   "b": {"recordings": ["take"], "bus": "effects"}}
    }"#,
    )
    .unwrap();
    let samples: Vec<i16> = (0..96_000).map(|i| ((i * 37) % 20_000 - 10_000) as i16).collect();
    let flac = integra_audio::flac::encode(&samples, 2, 48_000).unwrap();
    let recorded = Recorded { channels: 2, rate: 48_000.0, frames: 48_000 };
    library.recordings.insert("take".into(), recorded);
    let bank = Bank::new(library).unwrap();
    assert_eq!(bank.samples().len(), 1, "shared recordings have one mixer sample");
    assert!(bank.prepare(0, 48_000.0).is_none(), "a recording is the game's to fetch");
    assert_eq!(bank.recording(0), Some(("take", recorded)));
    let mut job = Preparation::recording(flac.clone(), recorded).unwrap();
    let mut steps = 0;
    while !job.step(1) {
        steps += 1;
    }
    assert!(steps > 0, "decoded in more than one step");
    let pcm = job.finish().unwrap().unwrap();
    let expected: Vec<f32> = samples.iter().map(|&s| s as f32 / 32768.0).collect();
    assert_eq!(pcm.data, expected, "lossless");
    let wrong = Recorded { frames: 47_999, ..recorded };
    assert!(Preparation::recording(flac, wrong).unwrap().finish().is_err(), "not what the bank knows");
}

#[test]
fn a_peak_must_fall_within_every_recording_not_only_the_longest() {
    let library = |peak: f32| {
        let mut library: Library = serde_json::from_value(serde_json::json!({
            "buses": {"effects": {}},
            "sounds": {"a": {"recordings": ["short", "long"], "bus": "effects", "peak": peak}}
        }))
        .unwrap();
        for (name, frames) in [("short", 4_800), ("long", 48_000)] {
            library.recordings.insert(name.into(), Recorded { channels: 1, rate: 48_000.0, frames });
        }
        library
    };
    assert!(Bank::new(library(0.05)).is_ok());
    let error = Bank::new(library(0.5)).expect_err("past the short take's end");
    assert!(error.contains("peak"), "{error}");
}
