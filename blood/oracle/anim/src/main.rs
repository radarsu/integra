//! The animation system's results as hashes, which `ig.model.anim`'s golden tests assert: one line each
//! of `golden.txt`, for every motion of the game's data and for sweeps over the rest.
//! `cargo run > golden.txt` writes them all; `cargo run -- <kind>…` prints the named kinds only,
//! `cargo run -- skeletons > skeletons.txt` the creatures' skeletons the sweeps stand on.
mod dressed;
mod figures;
mod motions;
mod moving;
mod parts;
mod postures;
mod struck;

use integra_math::hash::Fnv64;
use integra_math::random::Rng;
use integra_model::math::{Quat, V3};
pub use integra_model::{math, pose, recipe};

/// The platform's functions, answered with the engine's own: the crates then have the bits they have on
/// every target of the port.
#[cfg(not(feature = "platform"))]
mod libm {
    use integra_kernel::math;
    #[unsafe(no_mangle)]
    extern "C" fn sinf(x: f32) -> f32 { math::sin(x) }
    #[unsafe(no_mangle)]
    extern "C" fn cosf(x: f32) -> f32 { math::cos(x) }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn sincosf(x: f32, s: *mut f32, c: *mut f32) { unsafe { (*s, *c) = math::sin_cos(x) } }
    #[unsafe(no_mangle)]
    extern "C" fn acosf(x: f32) -> f32 { math::acos(x) }
    #[unsafe(no_mangle)]
    extern "C" fn asinf(x: f32) -> f32 { math::asin(x) }
    #[unsafe(no_mangle)]
    extern "C" fn atanf(x: f32) -> f32 { math::atan(x) }
    #[unsafe(no_mangle)]
    extern "C" fn atan2f(y: f32, x: f32) -> f32 { math::atan2(y, x) }
    #[unsafe(no_mangle)]
    extern "C" fn expf(x: f32) -> f32 { math::exp(x) }
    #[unsafe(no_mangle)]
    extern "C" fn powf(x: f32, y: f32) -> f32 { math::powf(x, y) }
    #[unsafe(no_mangle)]
    extern "C" fn hypotf(x: f32, y: f32) -> f32 { math::hypot(x, y) }
    #[unsafe(no_mangle)]
    extern "C" fn tanhf(x: f32) -> f32 { (x as f64).tanh() as f32 }
}

pub const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../shinobi-society/data/");

/// Hashed as the golden tests hash them: every number's bits, either zero alike.
pub trait Hashed {
    fn f(&mut self, x: f32);
    fn v(&mut self, v: V3);
    fn q(&mut self, q: Quat);
}
impl Hashed for Fnv64 {
    fn f(&mut self, x: f32) { self.write_u64((x + 0.0).to_bits() as u64) }
    fn v(&mut self, v: V3) { v.to_array().into_iter().for_each(|x| self.f(x)) }
    fn q(&mut self, q: Quat) { [q.x, q.y, q.z, q.w].into_iter().for_each(|x| self.f(x)) }
}

pub fn vector(r: &mut Rng) -> V3 {
    let x = r.range(-1.0, 1.0);
    let y = r.range(-1.0, 1.0);
    V3::new(x, y, r.range(-1.0, 1.0))
}
pub fn quat(r: &mut Rng) -> Quat {
    let p = vector(r);
    Quat { x: p.x, y: p.y, z: p.z, w: r.range(-1.0, 1.0) }.normalize()
}

fn main() {
    let wanted: Vec<String> = std::env::args().skip(1).collect();
    if wanted.iter().any(|w| w == "bench") {
        figures::bench();
        return dressed::bench();
    }
    if wanted.iter().any(|w| w == "skeletons") {
        return struck::skeletons();
    }
    let kinds: [(&str, fn(&str)); 20] = [
        ("key", motions::keyed),
        ("clip", motions::captured),
        ("import", motions::imported),
        ("ik", parts::ik),
        ("legs", parts::legs),
        ("chain", parts::chain),
        ("inertia", parts::inertia),
        ("body", parts::body),
        ("posture", postures::postures),
        ("graph", postures::graph),
        ("gait", figures::gaits),
        ("heading", figures::heading),
        ("critique", struck::critiques),
        ("action", struck::actions),
        ("tumble", struck::tumbles),
        ("jolt", struck::jolts),
        ("touch", struck::touches),
        ("struck", struck::blows),
        ("ragdoll", struck::ragdolls),
        ("dressed", dressed::dressed),
    ];
    for (kind, print) in kinds {
        if wanted.is_empty() || wanted.iter().any(|w| w == kind) {
            print(kind);
        }
    }
}

pub fn line(kind: &str, name: &str, h: Fnv64) { println!("{kind} {name} {}", h.finish()) }
