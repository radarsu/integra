use integra_audio::command::{Commands, LOOP, Params, SPATIAL};
use integra_audio::{Audio, Bank, Emit, Library, Mixer, Pcm, Settings};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

struct Allocator;
thread_local! { static ALLOCATIONS: Cell<Option<usize>> = const { Cell::new(None) }; }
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
        audio.update(0.02, &mut |_, _| 0.0);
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
    let params = Params { rate: 1.1, gain: [0.2, 0.3], delay: [0.0003, 0.0], cutoff: [3000.0, 5000.0], send: 0.3 };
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
