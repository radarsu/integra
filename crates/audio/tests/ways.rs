//! The way a sound takes (`integra_audio::ways`), heard by the director in a world of boxes: a
//! room with a doorway, the corridor behind it, a second room past that (dasengine's flat), a
//! closed box, a wall blasted through, a corner passed at a run, two doorways about equal, the
//! open air, and what each costs a frame.

use integra_audio::command::{self, Params};
use integra_audio::spatial::{self, Listener};
use integra_audio::ways::{Bounds, Opening};
use integra_audio::{Audio, Bank, Emit, Hearing, Library, Settings, SoundId, Surroundings, Way};
use integra_math::vec;

const RATE: f32 = 48_000.0;
const DT: f32 = 1.0 / 60.0;

/// A world of boxes: what stands, the openings a plan would know, and what was asked of it.
#[derive(Default)]
struct Blocks {
    boxes: Vec<Bounds>,
    openings: Vec<Opening>,
    lines: usize,
    rays: usize,
}

/// The box centred on `at`, `size` across.
fn block(at: [f32; 3], size: [f32; 3]) -> Bounds {
    [std::array::from_fn(|k| at[k] - size[k] * 0.5), std::array::from_fn(|k| at[k] + size[k] * 0.5)]
}

/// Where along `o + t·d` (`t` in `near..far`) the ray first enters `b`.
fn enters(b: &Bounds, o: [f32; 3], d: [f32; 3], near: f32, far: f32) -> Option<f32> {
    let (mut lo, mut hi) = (near, far);
    for k in 0..3 {
        if d[k].abs() < 1e-9 {
            if o[k] < b[0][k] || o[k] > b[1][k] {
                return None;
            }
            continue;
        }
        let (a, c) = ((b[0][k] - o[k]) / d[k], (b[1][k] - o[k]) / d[k]);
        lo = lo.max(a.min(c));
        hi = hi.min(a.max(c));
        if lo > hi {
            return None;
        }
    }
    Some(lo)
}

impl Surroundings for Blocks {
    fn line(&mut self, from: [f32; 3], to: [f32; 3]) -> f32 {
        self.lines += 1;
        let d = vec::sub(to, from);
        let m = 1e-3 / vec::length(d).max(1e-3);
        if self.boxes.iter().any(|b| enters(b, from, d, m, 1.0 - m).is_some()) { 1.0 } else { 0.0 }
    }

    fn ray(&mut self, from: [f32; 3], direction: [f32; 3], reach: f32) -> Option<f32> {
        self.rays += 1;
        self.boxes.iter().filter_map(|b| enters(b, from, direction, 0.0, reach)).reduce(f32::min)
    }

    fn openings(&mut self, _around: [f32; 3], _reach: f32, each: &mut dyn FnMut(Opening)) {
        self.openings.iter().for_each(|&o| each(o));
    }
}

/// A wall `wide` along x and `deep` along z, 4 m tall, centred on `(x, 0, z)`.
fn wall(x: f32, z: f32, wide: f32, deep: f32) -> Bounds {
    block([x, 0.0, z], [wide, 4.0, deep])
}

/// dasengine's flat: a room 8 by 8 m round the ear with a doorway on the right of the wall ahead
/// (x 2.0..3.4 at z = -4.2), a corridor behind it going left, and a second room behind the
/// corridor through a gap (x -3.5..-2.2 at z = -6.6); floor and roof over all of it.
fn flat() -> Blocks {
    let boxes = vec![
        wall(-4.2, 0.0, 0.4, 8.8),
        wall(4.2, 0.0, 0.4, 8.8),
        wall(0.0, 4.2, 8.8, 0.4),
        wall(-1.2, -4.2, 6.4, 0.4),
        wall(3.8, -4.2, 0.8, 0.4),
        wall(4.2, -5.4, 0.4, 2.8),
        wall(1.1, -6.6, 6.6, 0.4),
        wall(-10.0, -6.6, 13.0, 0.4),
        wall(-10.0, -4.2, 12.0, 0.4),
        wall(-8.0, -10.0, 0.4, 7.0),
        wall(3.0, -10.0, 0.4, 7.0),
        wall(-2.5, -13.4, 11.4, 0.4),
        block([0.0, 2.2, -5.0], [40.0, 0.4, 40.0]),
        block([0.0, -2.2, -5.0], [40.0, 0.4, 40.0]),
    ];
    Blocks { boxes, ..Blocks::default() }
}

/// The flat's doorway and gap as a plan knows them: each hole and the room it opens into.
fn flat_plan() -> Vec<Opening> {
    let room = [[-4.0, -2.0, -4.0], [4.0, 2.0, 4.0]];
    let corridor = [[-16.0, -2.0, -6.4], [4.0, 2.0, -4.4]];
    let second = [[-7.8, -2.0, -13.2], [2.8, 2.0, -6.8]];
    vec![
        Opening { hole: [[2.0, -2.0, -4.4], [3.4, 2.0, -4.0]], room: Some(room) },
        Opening { hole: [[2.0, -2.0, -4.4], [3.4, 2.0, -4.0]], room: Some(corridor) },
        Opening { hole: [[-3.5, -2.0, -6.8], [-2.2, 2.0, -6.4]], room: Some(second) },
        Opening { hole: [[-3.5, -2.0, -6.8], [-2.2, 2.0, -6.4]], room: Some(corridor) },
    ]
}

/// A room 8 by 8 by 4 m round the ear, walled, floored and roofed all round; its wall ahead (at
/// z = -4.5) in `pieces` pieces across.
fn closed(pieces: usize) -> Blocks {
    let mut boxes = vec![
        block([-4.5, 0.0, 0.0], [1.0, 6.0, 10.0]),
        block([4.5, 0.0, 0.0], [1.0, 6.0, 10.0]),
        block([0.0, 0.0, 4.5], [10.0, 6.0, 1.0]),
        block([0.0, 2.5, 0.0], [10.0, 1.0, 10.0]),
        block([0.0, -2.5, 0.0], [10.0, 1.0, 10.0]),
    ];
    let wide = 10.0 / pieces as f32;
    for k in 0..pieces {
        boxes.push(block([-5.0 + wide * (k as f32 + 0.5), 0.0, -4.5], [wide, 6.0, 1.0]));
    }
    Blocks { boxes, ..Blocks::default() }
}

fn director(settings: Settings, hearing: Option<Hearing>) -> (Audio, SoundId) {
    let mut library: Library = serde_json::from_value(serde_json::json!({
        "buses": {"effects": {}},
        "sounds": {
            "fight": {"recipe": "noise", "bus": "effects", "loop": true, "travels": false, "near": 2.0, "far": 60.0},
            "blast": {"recipe": "noise", "bus": "effects", "travels": true, "near": 2.0, "far": 120.0}
        },
        "recipes": {"noise": {"length": 1, "loop": 0.2, "layers": [{"source": {"noise": "white"}}]}}
    }))
    .unwrap();
    library.hearing = hearing;
    let mut audio = Audio::new(Bank::new(library).unwrap(), RATE, settings);
    for sample in 0..audio.bank().samples().len() as u32 {
        audio.loaded(sample, 48_000, RATE);
    }
    let fight = audio.bank().sound("fight").unwrap();
    (audio, fight)
}

/// `frames` frames of a fight held at `at`, heard from `ear` in `world`; its way as heard after.
fn hold(audio: &mut Audio, fight: SoundId, world: &mut Blocks, ear: [f32; 3], at: [f32; 3], frames: usize) -> Way {
    for _ in 0..frames {
        audio.listen(Listener { position: ear, ..Listener::default() });
        audio.hold(1, fight, Emit::at(at));
        audio.update(DT, world);
        audio.take_commands();
    }
    audio.way(1).expect("held")
}

/// The unit direction the way seems to come from, from `ear`.
fn direction(way: &Way, ear: [f32; 3], at: [f32; 3]) -> [f32; 3] {
    vec::normalize_or_zero(vec::sub(way.from(at), ear))
}

/// How long the way is, metres.
fn metres(way: &Way, ear: [f32; 3], at: [f32; 3]) -> f32 {
    vec::distance(ear, at) + way.longer
}

#[test]
fn a_sound_comes_from_the_doorway_it_comes_through() {
    let ear = [0.0; 3];
    let door = vec::normalize_or_zero([2.7, 0.0, -4.2]);
    // Only rays: the ring finds the doorway, the rings round its edges what lies beyond.
    let mut world = flat();
    let (mut audio, fight) = director(Settings::default(), None);
    // In the corridor, straight behind the wall: round one corner.
    let corridor = [-1.5, 0.0, -5.4];
    let way = hold(&mut audio, fight, &mut world, ear, corridor, 120);
    let straight = vec::distance(ear, corridor);
    let (from, long) = (direction(&way, ear, corridor), metres(&way, ear, corridor));
    println!("corridor: {way:?}, {long:.2} m round, {straight:.2} m straight");
    assert!(vec::dot(from, door) > 0.93, "it comes from {from:?}, not the doorway");
    assert!(long > straight + 1.0 && long < 12.0, "its way is {long} m");
    assert!(way.muffle > 0.1 && way.muffle < 0.4, "{way:?}");
    // In the second room: round two.
    let second = [-2.6, 0.0, -10.0];
    let far = hold(&mut audio, fight, &mut world, ear, second, 240);
    let (from, long) = (direction(&far, ear, second), metres(&far, ear, second));
    println!("second room: {far:?}, {long:.2} m round, {:.2} m straight", vec::distance(ear, second));
    assert!(vec::dot(from, door) > 0.93, "it comes from {from:?}, not the doorway");
    assert!(far.muffle > way.muffle && long > vec::distance(ear, second) + 1.0, "{far:?}");
    // In a closed box nothing leads to it: heard through the wall, where it is.
    let mut boxed = closed(1);
    let (mut audio, fight) = director(Settings::default(), None);
    let outside = [0.0, 0.0, -9.0];
    let walled = hold(&mut audio, fight, &mut boxed, ear, outside, 120);
    println!("closed box: {walled:?}");
    assert!(walled.muffle > 0.5 && walled.via.is_none() && walled.longer == 0.0, "{walled:?}");
}

#[test]
fn a_plans_doorways_cost_no_ray() {
    // The same flat with its doorway and gap known (a planned building's): the same ways, and not
    // one ray cast for them, only the space's probe.
    let ear = [0.0; 3];
    let door = vec::normalize_or_zero([2.7, 0.0, -4.2]);
    let mut world = Blocks { openings: flat_plan(), ..flat() };
    let (mut audio, fight) = director(Settings::default(), None);
    let mut rays = 0;
    for (at, corners) in [([-1.5, 0.0, -5.4], 1), ([-2.6, 0.0, -10.0], 2)] {
        let way = hold(&mut audio, fight, &mut world, ear, at, 30);
        rays = rays.max(audio.stats().rays);
        let from = direction(&way, ear, at);
        println!("{corners} corner(s): {way:?}");
        assert!(vec::dot(from, door) > 0.97, "it comes from {from:?}, not the doorway");
        assert!(metres(&way, ear, at) > vec::distance(ear, at) + 1.0, "{way:?}");
    }
    assert_eq!(rays, Settings::default().probe_rays, "a known doorway costs no ray");
    assert_eq!(audio.ways().edges().len(), 0, "the ring was never cast");
}

#[test]
fn a_blasted_wall_lets_the_sound_straight_through_at_once() {
    let ear = [0.0; 3];
    let outside = [0.0, 0.0, -9.0];
    let mut world = closed(5);
    let (mut audio, fight) = director(Settings::default(), None);
    let walled = hold(&mut audio, fight, &mut world, ear, outside, 60);
    assert!(walled.muffle > 0.5, "{walled:?}");
    // The piece straight ahead is gone: within a fraction of a second it is heard straight.
    world.boxes.remove(5 + 2);
    let mut seconds = 0.0;
    while audio.way(1).unwrap().muffle > 0.05 {
        hold(&mut audio, fight, &mut world, ear, outside, 1);
        seconds += DT;
        assert!(seconds < 0.5, "still muffled after {seconds} s: {:?}", audio.way(1));
    }
    println!("straight through {seconds:.2} s after the wall went");

    // A hole off to the side (a plan knows the piece is gone): the sound comes through it.
    let mut world = closed(5);
    let (mut audio, fight) = director(Settings::default(), None);
    let beside = [-2.0, 0.0, -9.0];
    hold(&mut audio, fight, &mut world, ear, beside, 60);
    let hole = world.boxes.remove(5 + 4);
    world.openings.push(Opening { hole, room: Some([[-4.0, -2.0, -4.0], [4.0, 2.0, 4.0]]) });
    let mut seconds = 0.0;
    loop {
        let way = hold(&mut audio, fight, &mut world, ear, beside, 1);
        seconds += DT;
        if way.via.is_some_and(|v| v[0] > 2.0) && way.muffle < 0.4 {
            break;
        }
        assert!(seconds < 1.0, "not through the hole after {seconds} s: {way:?}");
    }
    println!("through the known hole {seconds:.2} s after the wall went");
    // The same hole no plan knows: the ring finds it.
    let mut world = closed(5);
    let (mut audio, fight) = director(Settings::default(), None);
    hold(&mut audio, fight, &mut world, ear, beside, 60);
    world.boxes.remove(5 + 4);
    let mut seconds = 0.0;
    loop {
        let way = hold(&mut audio, fight, &mut world, ear, beside, 1);
        seconds += DT;
        if way.via.is_some_and(|v| v[0] > 2.0) && way.muffle < 0.4 {
            break;
        }
        assert!(seconds < 2.5, "not through the hole after {seconds} s: {way:?}");
    }
    println!("through the hole the ring found {seconds:.2} s after the wall went");
}

/// A frame's mix of a voice: its gain (both ears' power), each ear's cutoff, its pan (-1 left, 1 right)
/// and the bearing it seems to come from (degrees, clockwise from ahead).
#[derive(Clone, Copy, Debug)]
struct Sample {
    gain: f32,
    cutoff: [f32; 2],
    pan: f32,
    bearing: f32,
}

/// The largest change from one frame to the next: in gain (dB), either ear's cutoff (octaves),
/// pan, and bearing (degrees).
fn steepest(samples: &[Sample]) -> [f32; 4] {
    samples.windows(2).fold([0.0f32; 4], |[g, c, p, b], w| {
        let db = 20.0 * (w[1].gain.max(1e-6) / w[0].gain.max(1e-6)).log10();
        let oct = (0..2).map(|e| (w[1].cutoff[e] / w[0].cutoff[e]).log2().abs()).fold(0.0, f32::max);
        let mut turn = (w[1].bearing - w[0].bearing).abs();
        if turn > 180.0 {
            turn = 360.0 - turn;
        }
        [g.max(db.abs()), c.max(oct), p.max((w[1].pan - w[0].pan).abs()), b.max(turn)]
    })
}

/// A run at `speed` m/s along x from `from` to `to` (z = 0) past a sound at `at` in `world`, its
/// mix frame by frame.
fn run(
    world: &mut Blocks,
    settings: Settings,
    hearing: Option<Hearing>,
    at: [f32; 3],
    from: f32,
    to: f32,
    speed: f32,
) -> Vec<Sample> {
    let (mut audio, fight) = director(settings, hearing);
    let mut out = Vec::new();
    let frames = ((to - from).abs() / speed / DT) as usize;
    // Settled where it starts.
    let mut params: Option<Params> = None;
    for _ in 0..120 {
        audio.listen(Listener { position: [from, 0.0, 0.0], ..Listener::default() });
        audio.hold(1, fight, Emit::at(at));
        audio.update(DT, world);
        if let Some(p) = last_params(audio.take_commands()) {
            params = Some(p);
        }
    }
    for f in 0..frames {
        let x = from + (to - from) * f as f32 / frames as f32;
        let ear = [x, 0.0, 0.0];
        audio.listen(Listener { position: ear, velocity: [speed, 0.0, 0.0], ..Listener::default() });
        audio.hold(1, fight, Emit::at(at));
        audio.update(DT, world);
        if let Some(p) = last_params(audio.take_commands()) {
            params = Some(p);
        }
        let p = params.expect("mixed");
        let from = audio.way(1).unwrap().from(at);
        out.push(Sample {
            gain: (p.gain[0] * p.gain[0] + p.gain[1] * p.gain[1]).sqrt(),
            cutoff: p.cutoff,
            pan: (p.gain[1] - p.gain[0]) / (p.gain[0] + p.gain[1]).max(1e-6),
            bearing: (from[0] - ear[0]).atan2(-(from[2] - ear[2])).to_degrees(),
        });
    }
    out
}

/// The parameters the last play or set in `words` gave.
fn last_params(words: &[u32]) -> Option<Params> {
    let mut at = 0;
    let mut last = None;
    while at < words.len() {
        at += match words[at] {
            command::PLAY => {
                last = Params::read(&words[at + 7..]);
                15
            }
            command::SET => {
                last = Params::read(&words[at + 2..]);
                10
            }
            command::STOP | command::WORLD | command::UNLOAD => 3,
            command::BUS | command::REVERB => 4,
            command::MASTER | command::HUSH => 2,
            op => panic!("unexpected command {op}"),
        };
    }
    last
}

/// A corridor along x (z -1.5..1.5, roofed) with a side passage off it at x 4..6 going to -z,
/// where the fight is, round the corner.
fn corner() -> Blocks {
    let boxes = vec![
        block([10.0, 0.0, 2.0], [40.0, 4.0, 1.0]),
        block([-5.0, 0.0, -2.0], [18.0, 4.0, 1.0]),
        block([18.0, 0.0, -2.0], [24.0, 4.0, 1.0]),
        block([3.5, 0.0, -8.0], [1.0, 4.0, 12.0]),
        block([6.5, 0.0, -8.0], [1.0, 4.0, 12.0]),
        block([10.0, 2.5, -5.0], [40.0, 1.0, 20.0]),
        block([10.0, -2.5, -5.0], [40.0, 1.0, 20.0]),
    ];
    Blocks { boxes, ..Blocks::default() }
}

#[test]
fn passing_a_corner_at_a_run_nothing_jumps() {
    // Running at 7 m/s past the mouth of a side passage, a fight 8 m down it: heard round the
    // corner, then straight down the passage, then round the corner again, never jumping from
    // one frame to the next.
    let at = [5.0, 0.0, -9.0];
    let [gain, cutoff, pan, bearing] = steepest(&run(&mut corner(), Settings::default(), None, at, -6.0, 16.0, 7.0));
    // As walls were heard before (no ways round, no edges): muffled behind the passage's walls,
    // clear in its mouth.
    let old = Hearing { edge: 0.0, keep: 0.0, ..Hearing::default() };
    let walls = Settings { ring_rays: 0, ..Settings::default() };
    let before = steepest(&run(&mut corner(), walls, Some(old), at, -6.0, 16.0, 7.0));
    println!(
        "a frame at most: {gain:.2} dB, {cutoff:.2} octaves, {pan:.3} of pan, {bearing:.1}° turned; \
         walls alone {:.2} dB, {:.2} octaves, {:.3} of pan",
        before[0], before[1], before[2]
    );
    assert!(gain < 0.6, "the gain jumps {gain} dB in a frame");
    assert!(cutoff < 0.3, "the cutoff jumps {cutoff} octaves in a frame");
    assert!(bearing < 8.0, "where it comes from jumps {bearing}° in a frame");
}

#[test]
fn two_ways_about_equal_do_not_flutter() {
    // A room with two doorways in its far wall, 3 m either side of the middle, and a fight behind
    // that wall in the middle: whichever way it is heard by, it stays.
    let room = [[-4.0, -2.0, -4.0], [4.0, 2.0, 4.0]];
    let holes = [[[-3.6, -2.0, -4.5], [-2.4, 2.0, -4.0]], [[2.4, -2.0, -4.5], [3.6, 2.0, -4.0]]];
    let world = || Blocks {
        boxes: vec![
            block([-4.5, 0.0, 0.0], [1.0, 6.0, 10.0]),
            block([4.5, 0.0, 0.0], [1.0, 6.0, 10.0]),
            block([0.0, 0.0, 4.5], [10.0, 6.0, 1.0]),
            block([0.0, 2.5, 0.0], [10.0, 1.0, 10.0]),
            block([0.0, -2.5, -6.0], [10.0, 1.0, 22.0]),
            wall(-4.3, -4.25, 1.4, 0.5),
            wall(0.0, -4.25, 4.8, 0.5),
            wall(4.3, -4.25, 1.4, 0.5),
        ],
        openings: holes.iter().map(|&hole| Opening { hole, room: Some(room) }).collect(),
        ..Blocks::default()
    };
    let at = [0.0, 0.0, -7.0];
    // Which side of the straight line to it the way comes from (-1 the left doorway's, 1 the right's).
    let side = |way: &Way, ear: [f32; 3]| way.via.map(|v| -vec::cross(vec::sub(at, ear), vec::sub(v, ear))[1].signum());
    // Standing in the middle for three seconds.
    let mut w = world();
    let (mut audio, fight) = director(Settings::default(), None);
    let mut sides = Vec::new();
    for _ in 0..180 {
        sides.push(side(&hold(&mut audio, fight, &mut w, [0.0, 0.0, 0.0], at, 1), [0.0; 3]));
    }
    let flips = sides.windows(2).filter(|s| s[0] != s[1]).count();
    println!("standing in the middle: {:?} then {flips} changes", sides[0]);
    assert!(sides[0].is_some() && flips == 0, "{sides:?}");
    // Walking slowly across the middle and back: it changes doorway at most once each way.
    let mut changes = 0;
    let mut last = sides[0];
    for f in 0..240 {
        let x = (f as f32 / 240.0 * std::f32::consts::TAU).sin() * 0.8;
        let s = side(&hold(&mut audio, fight, &mut w, [x, 0.0, 0.0], at, 1), [x, 0.0, 0.0]);
        if s != last {
            changes += 1;
            last = s;
        }
    }
    println!("walking across the middle and back: {changes} changes of doorway");
    assert!(changes <= 2, "{changes} changes of doorway");
    // Close to one doorway, that one: the way kept gives way to one clearly better.
    let near = side(&hold(&mut audio, fight, &mut w, [3.0, 0.0, 0.0], at, 30), [3.0, 0.0, 0.0]);
    assert_eq!(near, Some(1.0), "by the right doorway it is heard through the right one");
}

#[test]
fn out_in_the_open_it_costs_what_it_did() {
    // Thirty fights round you on a plain, clear: a line each asked, the probe's rays and no
    // other; behind a trunk, the lines past its edges too (a little muffled, not walled), and
    // still no ring.
    let mut plain = Blocks::default();
    let (mut audio, fight) = director(Settings::default(), None);
    let mut most = (0, 0, 0);
    for f in 0..120 {
        audio.listen(Listener::default());
        for k in 0..30u64 {
            let a = k as f32 * 0.7;
            audio.hold(k, fight, Emit::at([a.cos() * 12.0, 0.0, a.sin() * 12.0]));
        }
        audio.update(DT, &mut plain);
        audio.take_commands();
        let s = audio.stats();
        if f > 10 {
            assert_eq!(s.lines, s.asked, "{s:?}");
            assert_eq!(s.rays, Settings::default().probe_rays, "{s:?}");
            assert_eq!(s.gathers, 0, "{s:?}");
        }
        most = (most.0.max(s.asked), most.1.max(s.lines), most.2.max(s.rays));
    }
    println!("a plain, 30 fights: at most {} asked, {} lines, {} rays a frame", most.0, most.1, most.2);
    let mut trunk = Blocks { boxes: vec![block([0.0, 0.0, -3.0], [0.5, 8.0, 0.5])], ..Blocks::default() };
    let (mut audio, fight) = director(Settings::default(), None);
    let way = hold(&mut audio, fight, &mut trunk, [0.0; 3], [0.0, 0.0, -8.0], 60);
    println!("behind a trunk: {way:?}, {} lines and {} rays a frame", audio.stats().lines, audio.stats().rays);
    assert!(way.muffle > 0.0 && way.muffle < 0.31 && way.via.is_none(), "{way:?}");
    assert_eq!(audio.ways().edges().len(), 0, "no ring in the open");
}

#[test]
fn a_far_way_round_arrives_later() {
    // A blast in the corridor travels the way it takes: it is heard as much later as the way round
    // the doorway is longer than the straight line.
    let mut world = Blocks { openings: flat_plan(), ..flat() };
    let (mut audio, _) = director(Settings::default(), None);
    let blast = audio.bank().sound("blast").unwrap();
    let ear = [0.0; 3];
    audio.listen(Listener { position: ear, ..Listener::default() });
    audio.update(DT, &mut world);
    let at = [-1.5, 0.0, -5.4];
    audio.play(blast, Emit::at(at));
    let mut heard = None;
    for f in 1..60 {
        audio.update(DT, &mut world);
        if command_plays(audio.take_commands()) {
            heard = Some(f as f32 * DT);
            break;
        }
    }
    let heard = heard.expect("heard");
    let straight = vec::distance(ear, at) / spatial::SPEED_OF_SOUND;
    println!("heard {:.1} ms after, the straight line takes {:.1} ms", heard * 1000.0, straight * 1000.0);
    assert!(heard > straight + 0.006, "{heard} s");
}

#[test]
fn a_hole_narrower_than_the_way_keeps_clear_of_has_a_way_through_its_middle() {
    // Its edges are kept 0.3 m clear of, more than there is on either side of its middle.
    for cm in 1..=60 {
        let wide = cm as f32 * 0.01;
        let hole = Opening { hole: [[0.1, 0.0, -0.001], [0.1 + wide, 2.0, 0.001]], room: None };
        let through = hole.through([5.0, 1.0, -4.0], [9.0, 1.0, 4.0]);
        assert!((through[0] - 0.1 - wide * 0.5).abs() < 1e-5, "{wide} m wide: {through:?}");
    }
}

fn command_plays(words: &[u32]) -> bool {
    let mut at = 0;
    while at < words.len() {
        if words[at] == command::PLAY {
            return true;
        }
        at += match words[at] {
            command::SET => 10,
            command::STOP | command::WORLD | command::UNLOAD => 3,
            command::BUS | command::REVERB => 4,
            command::MASTER | command::HUSH => 2,
            op => panic!("unexpected command {op}"),
        };
    }
    false
}
