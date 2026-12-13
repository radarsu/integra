//! The C ABI the browser's audio thread calls (a page's `AudioWorkletProcessor`): this
//! crate built alone as a small WebAssembly module with the `worklet` feature, no JavaScript glue
//! and no imports. One mixer per module instance:
//!
//! - `mixer_init(rate)` makes it, rendering at the context's rate;
//! - `mixer_sample(id, channels, frames, rate)` makes room for a sample and returns where to write
//!   its interleaved `f32`s;
//! - `mixer_commands(words)` returns where to write that many command words, `mixer_apply(words)`
//!   carries them out;
//! - `mixer_render(frames)` renders at most [`BLOCK`] frames and returns where they are (the left
//!   channel's `frames`, then the right's);
//! - `mixer_stats()` returns where [`MixStats`](crate::mixer::MixStats) is, as three `f32`s
//!   (voices, peak, the limiter's least gain), since last asked.
//!
//! The pointers are into the module's memory and good until the next call (memory may grow).

use std::cell::RefCell;

use crate::mixer::{BLOCK, Mixer};

struct State {
    mixer: Mixer,
    commands: Vec<u32>,
    left: [f32; BLOCK],
    out: [f32; BLOCK * 2],
    stats: [f32; 3],
}

thread_local! {
    static STATE: RefCell<Option<Box<State>>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.borrow_mut().as_mut().map(|s| f(s)))
}

#[unsafe(no_mangle)]
pub extern "C" fn mixer_init(rate: f32) {
    let state = State {
        mixer: Mixer::new(rate),
        commands: Vec::new(),
        left: [0.0; BLOCK],
        out: [0.0; BLOCK * 2],
        stats: [0.0; 3],
    };
    STATE.with(|s| *s.borrow_mut() = Some(Box::new(state)));
}

#[unsafe(no_mangle)]
pub extern "C" fn mixer_sample(id: u32, channels: u32, frames: u32, rate: f32) -> *mut f32 {
    with(|s| match s.mixer.reserve(id, channels.clamp(1, 2) as u8, frames as usize, rate) {
        Some(data) => data.as_mut_ptr(),
        None => std::ptr::null_mut(),
    })
    .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "C" fn mixer_commands(words: u32) -> *mut u32 {
    with(|s| {
        s.commands.clear();
        s.commands.resize(words as usize, 0);
        s.commands.as_mut_ptr()
    })
    .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "C" fn mixer_apply(words: u32) {
    with(|s| {
        let n = (words as usize).min(s.commands.len());
        s.mixer.apply(&s.commands[..n]);
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn mixer_render(frames: u32) -> *const f32 {
    with(|s| {
        let n = (frames as usize).min(BLOCK);
        let (left, right) = s.out.split_at_mut(n);
        s.mixer.render(&mut s.left[..n], &mut right[..n]);
        left.copy_from_slice(&s.left[..n]);
        s.out.as_ptr()
    })
    .unwrap_or(std::ptr::null())
}

#[unsafe(no_mangle)]
pub extern "C" fn mixer_stats() -> *const f32 {
    with(|s| {
        let stats = s.mixer.take_stats();
        s.stats = [stats.voices as f32, stats.peak, stats.limited];
        s.stats.as_ptr()
    })
    .unwrap_or(std::ptr::null())
}
