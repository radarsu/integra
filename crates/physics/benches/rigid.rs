//! What rigid bodies cost a tick: a heap of boxes thrown into a pit, all awake and touching, and
//! how many of its ticks allocate once the scratch has grown.
//!
//! `cargo bench -p integra-physics --bench rigid`

use integra_kernel::math::{Aabb, Vec3};
use integra_physics::Hull;
use integra_physics::rigid::{Around, Body, Form, Rigid, Rigids, Settings, Turn};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

struct Counting;

static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

struct Pit(Vec<Hull>);

impl Around for Pit {
    fn solids(&self, region: &Aabb, out: &mut Vec<Hull>) {
        out.extend(self.0.iter().filter(|h| h.bounds.overlaps(region)));
    }
}

/// A draw between 0 and 1, the same every run.
fn draw(seed: &mut u64) -> f32 {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    (*seed >> 40) as f32 / (1u64 << 24) as f32
}

fn heap(count: usize) {
    let mut seed = 8;
    let forms: Vec<Form> = (0..count)
        .map(|_| {
            let half = [0; 3].map(|_| 0.15 + 0.35 * draw(&mut seed));
            Form::of(&Hull::boxed(Aabb::from_center(Vec3::ZERO, Vec3::from_array(half))), 400.0)
        })
        .collect();
    let mut bodies: Vec<Body> = forms
        .iter()
        .enumerate()
        .map(|(k, form)| {
            let at = Vec3::new(draw(&mut seed) * 9.0 - 4.5, 1.0 + k as f32 * 0.12, draw(&mut seed) * 9.0 - 4.5);
            let turn = Turn::small(Vec3::new(draw(&mut seed), draw(&mut seed), draw(&mut seed)) * 3.0);
            Body::new(Rigid { turn, ..Rigid::at(at) }, form)
        })
        .collect();
    let slab = |x: f32, y: f32, z: f32, half: [f32; 3]| {
        Hull::boxed(Aabb::from_center(Vec3::new(x, y, z), Vec3::from_array(half)))
    };
    let pit = Pit(vec![
        slab(0.0, -0.5, 0.0, [20.0, 0.5, 20.0]),
        slab(5.5, 5.0, 0.0, [0.5, 40.0, 6.0]),
        slab(-5.5, 5.0, 0.0, [0.5, 40.0, 6.0]),
        slab(0.0, 5.0, 5.5, [6.0, 40.0, 0.5]),
        slab(0.0, 5.0, -5.5, [6.0, 40.0, 0.5]),
    ]);
    let settings = Settings { dt: 1.0 / 60.0, gravity: Vec3::new(0.0, -9.81, 0.0), terminal_speed: 60.0 };
    let mut rigids = Rigids::default();
    for _ in 0..150 {
        rigids.step(&mut bodies, &pit, &settings);
    }
    let mut times = Vec::with_capacity(200);
    let mut allocating = 0;
    for _ in 0..200 {
        let (before, start) = (ALLOCATIONS.load(Ordering::Relaxed), Instant::now());
        rigids.step(&mut bodies, &pit, &settings);
        times.push(start.elapsed().as_secs_f64() * 1e3);
        allocating += usize::from(ALLOCATIONS.load(Ordering::Relaxed) > before);
    }
    times.sort_by(f64::total_cmp);
    let awake = bodies.iter().filter(|b| !b.state.asleep()).count();
    println!(
        "{count} bodies ({awake} awake at the end): {:.3} ms a tick, slowest {:.3}; {allocating} of 200 ticks allocated",
        times[100], times[199]
    );
}

fn main() {
    for count in [50, 200, 500] {
        heap(count);
    }
}
