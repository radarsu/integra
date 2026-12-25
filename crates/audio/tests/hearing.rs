//! What the ears get, measured in what the mixer renders: against a head as physics has it, and the
//! reverb's tail against noise.

use integra_audio::command::{Commands, Params, SPATIAL};
use integra_audio::{Listener, Mixer, Pcm, Shape, Way, spatial};

const RATE: f32 = 48_000.0;
/// The bands ears are compared in, Hz.
const BANDS: [f32; 7] = [125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0];
/// The sound pressure on a rigid sphere of 8.75 cm, far from the source, at ears 100 degrees off the
/// nose (Duda and Martens, "Range dependence of the response of a spherical head model", 1998), as
/// decibels over a source straight ahead: degrees to the right, the near ear, the far ear.
const SPHERE: [(f32, [f32; 7], [f32; 7]); 6] = [
    (0.0, [0.0; 7], [0.0; 7]),
    (15.0, [0.0, 0.0, 0.4, 1.4, 1.6, 1.5, 2.1], [0.0, 0.0, -0.1, -1.7, -0.8, -2.3, -2.8]),
    (30.0, [0.0, 0.1, 1.0, 2.4, 2.8, 2.8, 3.5], [0.0, 0.1, 0.2, -2.3, -2.5, -4.4, -6.1]),
    (60.0, [0.1, 0.4, 2.2, 3.3, 3.9, 4.1, 4.7], [0.1, 0.3, 0.9, 0.1, -2.6, -11.0, -10.3]),
    (90.0, [0.1, 0.6, 2.8, 3.7, 4.6, 4.5, 4.9], [0.1, 0.3, 1.0, 0.7, -0.1, -3.6, -16.7]),
    (120.0, [0.1, 0.6, 2.7, 3.7, 4.4, 4.4, 4.8], [0.1, 0.2, 0.4, -1.7, -5.1, -6.1, -7.4]),
];

/// `frames` of what the ears hear of a click played with `params`, and of the reverb it rings in.
fn click(params: &Params, wet: f32, frames: usize) -> [Vec<f32>; 2] {
    let mut mixer = Mixer::new(RATE);
    // Quiet enough that the limiter has nothing to do.
    mixer.load(0, Pcm { channels: 1, rate: RATE, data: [vec![0.0; 8], vec![0.5], vec![0.0; 500]].concat() });
    let mut words = Commands::default();
    words.reverb(1.2, 0.4, wet);
    mixer.apply(&words.words);
    // The space opens before the click.
    mixer.render(&mut vec![0.0; 9_600], &mut vec![0.0; 9_600]);
    words.clear();
    words.play(0, 0, 0, SPATIAL, 0.0, 0.0, params);
    mixer.apply(&words.words);
    let mut ears = [vec![0.0; frames], vec![0.0; frames]];
    let [left, right] = &mut ears;
    mixer.render(left, right);
    ears
}

/// How loud `signal` is at `hz`, decibels.
fn level(signal: &[f32], hz: f32) -> f32 {
    let (re, im) = signal.iter().enumerate().fold((0.0f64, 0.0f64), |(re, im), (i, &s)| {
        let turn = std::f64::consts::TAU * hz as f64 * i as f64 / RATE as f64;
        (re + s as f64 * turn.cos(), im + s as f64 * turn.sin())
    });
    20.0 * (re.hypot(im)).log10() as f32
}

/// The levels at both ears of a sound two metres off, `degrees` to the right of ahead.
fn ears(degrees: f32) -> [[f32; 7]; 2] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let shape = Shape { air: 0.0, ..Shape::default() };
    let heard = spatial::hear(&Listener::default(), [2.0 * sin, 0.0, -2.0 * cos], [0.0; 3], &shape, &Way::OPEN);
    let params =
        Params { gain: heard.gain, delay: heard.delay, cutoff: heard.cutoff, highs: heard.highs, ..Params::default() };
    click(&params, 0.0, 2048).map(|ear| BANDS.map(|hz| level(&ear, hz)))
}

#[test]
fn ears_get_what_they_do_on_a_head() {
    let [ahead, _] = ears(0.0);
    let (mut off, mut between, mut n) = (0.0, 0.0, 0.0);
    for (degrees, near, far) in SPHERE {
        let [left, right] = ears(degrees);
        for b in 0..BANDS.len() {
            let (l, r) = (left[b] - ahead[b], right[b] - ahead[b]);
            off += ((r - near[b]).abs() + (l - far[b]).abs()) * 0.5;
            between += ((r - l) - (near[b] - far[b])).abs();
            n += 1.0;
        }
        // The other side is its mirror image.
        let [mirror_left, mirror_right] = ears(-degrees);
        for b in 0..BANDS.len() {
            assert!((mirror_left[b] - right[b]).abs() < 0.01 && (mirror_right[b] - left[b]).abs() < 0.01);
        }
    }
    let (off, between) = (off / n, between / n);
    assert!(off < 1.5, "each ear is {off:.2} dB from a head's");
    assert!(between < 2.5, "the difference between the ears is {between:.2} dB from a head's");
}

/// How much `signal` around `seconds` is like noise (Abel and Huang, "A simple, robust measure of
/// reverberation echo density", 2006): the share of a 20 ms window further out than its deviation,
/// over the share of Gaussian noise that is. Single echoes give near 0, noise 1.
fn density(signal: &[f32], seconds: f32) -> f32 {
    let n = (0.02 * RATE) as usize;
    let window = &signal[(seconds * RATE) as usize - n / 2..][..n];
    let deviation = (window.iter().map(|s| s * s).sum::<f32>() / n as f32).sqrt();
    window.iter().filter(|s| s.abs() > deviation).count() as f32 / n as f32 / 0.3173
}

#[test]
fn the_reverbs_tail_is_as_dense_as_noise() {
    let [left, right] = click(&Params { gain: [0.0; 2], send: 1.0, ..Params::default() }, 1.0, RATE as usize);
    for ear in [&left, &right] {
        let early = density(ear, 0.09);
        assert!(early > 0.4, "single echoes at 0.09 s: {early:.2}");
        for seconds in [0.2, 0.25, 0.3, 0.4, 0.5] {
            let late = density(ear, seconds);
            assert!(late > 0.8, "single echoes at {seconds} s: {late:.2}");
        }
    }
}

/// A wall's muffle comes before the reverb: what is behind one echoes as dull as it is heard.
#[test]
fn what_is_behind_a_wall_echoes_dull() {
    let echo = |cutoff| {
        let [left, _] = click(&Params { gain: [0.0; 2], send: 1.0, cutoff, ..Params::default() }, 1.0, 9_600);
        [level(&left, 250.0), level(&left, 8_000.0)]
    };
    let (open, behind) = (echo(spatial::OPEN), echo(1_000.0));
    assert!((open[0] - behind[0]).abs() < 2.0, "the lows: {open:.1?} dB, behind a wall {behind:.1?}");
    assert!(open[1] - behind[1] > 20.0, "the highs: {open:.1?} dB, behind a wall {behind:.1?}");
}
