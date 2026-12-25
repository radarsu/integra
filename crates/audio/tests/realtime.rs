use integra_audio::command::{Commands, LOOP, Params, SPATIAL};
use integra_audio::{Audio, Bank, Clear, Emit, Library, Listener, Mixer, Opening, Pcm, Settings, Surroundings};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

struct Allocator;
thread_local! {
    static ALLOCATIONS: Cell<Option<usize>> = const { Cell::new(None) };
    static FREES: Cell<usize> = const { Cell::new(0) };
}
fn allocated() {
    let _ = ALLOCATIONS.try_with(|count| {
        if let Some(n) = count.get() {
            count.set(Some(n + 1));
        }
    });
}
unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        allocated();
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let _ = FREES.try_with(|count| count.set(count.get() + 1));
        unsafe {
            System.dealloc(ptr, layout);
        }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        allocated();
        unsafe { System.realloc(ptr, layout, size) }
    }
}
#[global_allocator]
static ALLOCATOR: Allocator = Allocator;
fn allocations(f: impl FnOnce()) -> usize {
    ALLOCATIONS.with(|count| count.set(Some(0)));
    f();
    ALLOCATIONS.with(|count| count.replace(None).unwrap())
}
fn frees(f: impl FnOnce()) -> usize {
    let before = FREES.get();
    f();
    FREES.get() - before
}

#[test]
fn a_warm_director_reuses_all_frame_and_command_storage() {
    let library: Library = serde_json::from_str(
        r#"{
        "buses": {"effects": {}},
        "sounds": {"a": {"recipe": "r", "bus": "effects", "loop": true, "travels": false}},
        "recipes": {"r": {"length": 1, "loop": 0.2, "layers": [{"source": {"noise": "white"}}]}}
    }"#,
    )
    .unwrap();
    let mut audio =
        Audio::new(Bank::new(library).unwrap(), 48_000.0, Settings { most: 300, voices: 48, ..Settings::default() });
    let sound = audio.bank().sound("a").unwrap();
    audio.loaded(0, 48_000, 48_000.0);
    let mut frame = || {
        for key in 0..300 {
            audio.hold(key, sound, Emit::at([key as f32 * 0.01, 0.0, -2.0]));
        }
        audio.update(0.02, &mut Clear);
        std::hint::black_box(audio.take_commands());
    };
    for _ in 0..100 {
        frame();
    }
    assert_eq!(
        allocations(|| {
            for _ in 0..100 {
                frame();
            }
        }),
        0
    );
}

#[test]
fn mixing_spatial_voices_and_effects_never_allocates() {
    let mut mixer = Mixer::new(48_000.0);
    mixer.load(0, Pcm { channels: 1, rate: 48_000.0, data: vec![0.01; 4800] });
    let mut commands = Commands::default();
    commands.reverb(1.6, 0.4, 0.3);
    commands.world(6000.0, 1.0);
    let params =
        Params { rate: 1.1, gain: [0.2, 0.3], delay: [0.0003, 0.0], cutoff: 3000.0, highs: [0.5, 1.5], send: 0.3 };
    for slot in 0..64 {
        commands.play(slot, 0, 0, LOOP | SPATIAL, 0.0, 0.0, &params);
    }
    mixer.apply(&commands.words);
    let (mut left, mut right) = ([0.0; 128], [0.0; 128]);
    assert_eq!(
        allocations(|| {
            for _ in 0..100 {
                mixer.render(&mut left, &mut right);
            }
        }),
        0
    );
    assert!(left.iter().any(|sample| sample.abs() > 0.0));
}

#[test]
fn letting_samples_go_neither_allocates_nor_frees_on_the_audio_thread() {
    let mut mixer = Mixer::new(48_000.0);
    let mut commands = Commands::default();
    let params = Params { rate: 1.0, gain: [0.2, 0.3], ..Params::default() };
    for sample in 0..8 {
        mixer.load(sample, Pcm { channels: 1, rate: 48_000.0, data: vec![0.01; 4800] });
        commands.play(sample, sample, 0, LOOP, 0.0, 0.0, &params);
    }
    mixer.apply(&commands.words);
    // Some at once, some once their voices have faded out.
    let mut gone = Commands::default();
    (0..8).for_each(|sample| gone.unload(sample, if sample < 4 { 0.0 } else { 0.01 }));
    let (mut left, mut right) = ([0.0; 128], [0.0; 128]);
    let mut run = || {
        mixer.apply(&gone.words);
        for _ in 0..10 {
            mixer.render(&mut left, &mut right);
        }
    };
    let mut allocated = 0;
    assert_eq!(frees(|| allocated = allocations(&mut run)), 0, "frees");
    assert_eq!(allocated, 0, "allocations");
    assert_eq!(mixer.take_stats().voices, 0, "they have faded out");
    let next = Pcm { channels: 1, rate: 48_000.0, data: vec![0.01; 4800] };
    assert_eq!(frees(|| mixer.load(8, next)), 8, "freed as the next is loaded");
}

/// Walls with a doorway in each, as boxes: lines, rays and the doorways a plan would know.
struct Rooms {
    boxes: Vec<[[f32; 3]; 2]>,
    doors: Vec<Opening>,
}

fn crosses(b: &[[f32; 3]; 2], o: [f32; 3], d: [f32; 3], near: f32, far: f32) -> Option<f32> {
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

impl Surroundings for Rooms {
    fn line(&mut self, from: [f32; 3], to: [f32; 3]) -> f32 {
        let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        if self.boxes.iter().any(|b| crosses(b, from, d, 1e-3, 1.0 - 1e-3).is_some()) { 1.0 } else { 0.0 }
    }

    fn ray(&mut self, from: [f32; 3], direction: [f32; 3], reach: f32) -> Option<f32> {
        self.boxes.iter().filter_map(|b| crosses(b, from, direction, 0.0, reach)).reduce(f32::min)
    }

    fn openings(&mut self, _: [f32; 3], _: f32, each: &mut dyn FnMut(Opening)) {
        self.doors.iter().for_each(|&o| each(o));
    }
}

#[test]
fn a_warm_director_finding_ways_round_allocates_nothing() {
    // A roofed street of walls, each with a doorway, 300 fights on both sides of them: lines,
    // edges past them, ways round through the doorways, the ring cast round the listener.
    let mut boxes = vec![[[-40.0, 2.0, -40.0], [40.0, 3.0, 40.0]]];
    let mut doors = Vec::new();
    for k in 0..8 {
        let z = -20.0 + k as f32 * 5.0;
        boxes.push([[-40.0, -2.0, z], [-1.0, 2.0, z + 0.4]]);
        boxes.push([[1.0, -2.0, z], [40.0, 2.0, z + 0.4]]);
        doors.push(Opening { hole: [[-1.0, -2.0, z], [1.0, 2.0, z + 0.4]], room: None });
    }
    let mut world = Rooms { boxes, doors };
    let library: Library = serde_json::from_str(
        r#"{
        "buses": {"effects": {}},
        "sounds": {"a": {"recipe": "r", "bus": "effects", "loop": true, "travels": false}},
        "recipes": {"r": {"length": 1, "loop": 0.2, "layers": [{"source": {"noise": "white"}}]}}
    }"#,
    )
    .unwrap();
    let mut audio =
        Audio::new(Bank::new(library).unwrap(), 48_000.0, Settings { most: 300, voices: 48, ..Settings::default() });
    let sound = audio.bank().sound("a").unwrap();
    audio.loaded(0, 48_000, 48_000.0);
    let mut t = 0.0f32;
    let mut busiest = (0, 0, 0);
    let mut frame = || {
        t += 0.02;
        audio.listen(Listener { position: [(t * 0.3).sin() * 8.0, 0.0, 1.0], ..Listener::default() });
        for key in 0..300u64 {
            let a = key as f32 * 0.618;
            audio.hold(key, sound, Emit::at([a.cos() * 15.0, 0.0, -18.0 + (key % 40) as f32]));
        }
        audio.update(0.02, &mut world);
        std::hint::black_box(audio.take_commands());
        let s = audio.stats();
        busiest = (busiest.0.max(s.lines.saturating_sub(s.asked)), busiest.1.max(s.rays), busiest.2 + s.gathers);
    };
    for _ in 0..200 {
        frame();
    }
    assert_eq!(
        allocations(|| {
            for _ in 0..100 {
                frame();
            }
        }),
        0
    );
    let (searched, rays, gathers) = busiest;
    assert!(searched > 0 && rays > Settings::default().probe_rays && gathers > 0, "{busiest:?}");
}
