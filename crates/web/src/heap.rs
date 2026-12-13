//! The client's own heap, counted: the bytes allocated and not yet freed (`live`), and the most
//! there ever were at once (`peak`).
//!
//! In a browser the heap lives in the WebAssembly memory, which grows to the heap's peak and
//! never shrinks: `peak` is what the page keeps, `live` what it still uses. Their difference is a
//! transient (a decode, a map generated, a batch of uploads) that grew the memory once. A client's
//! flight log writes both with the page's memory. A headless client counts its own heap the same
//! way.
//!
//! The counting is an allocator, [`Counting`], and which allocator a program runs on is the
//! program's to choose: a client installs it as its own,
//! `#[global_allocator] static ALLOCATOR: integra_web::heap::Counting = integra_web::heap::Counting;`,
//! and without it [`live`] and [`peak`] stay at nothing.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

/// The system allocator, counting what it hands out.
pub struct Counting;

// This crate's own tests count their heap too.
#[cfg(test)]
#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn grew(bytes: usize) {
    let live = LIVE.fetch_add(bytes, Ordering::Relaxed) + bytes;
    PEAK.fetch_max(live, Ordering::Relaxed);
}

fn shrank(bytes: usize) {
    LIVE.fetch_sub(bytes, Ordering::Relaxed);
}

// SAFETY: every call goes to `System` unchanged; only the counters are added.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            grew(layout.size());
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            grew(layout.size());
        }
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        unsafe { System.dealloc(p, layout) };
        shrank(layout.size());
    }

    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let moved = unsafe { System.realloc(p, layout, size) };
        if !moved.is_null() {
            if size > layout.size() {
                grew(size - layout.size());
            } else {
                shrank(layout.size() - size);
            }
        }
        moved
    }
}

/// Bytes allocated and not yet freed.
pub fn live() -> usize {
    LIVE.load(Ordering::Relaxed)
}

/// The most bytes there ever were allocated at once.
pub fn peak() -> usize {
    PEAK.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_freed_allocation_leaves_the_peak_behind() {
        // Other tests allocate on other threads meanwhile: only lower bounds hold.
        let block = std::hint::black_box(vec![1u8; 1 << 26]);
        assert!(super::live() >= block.len());
        drop(block);
        assert!(super::peak() >= 1 << 26, "the peak stays");
    }
}
