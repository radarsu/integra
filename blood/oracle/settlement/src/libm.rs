//! The platform's functions, answered with the engine's own: what is drawn then has the bits it has on every target of
//! the port.
use integra_kernel::math;

#[unsafe(no_mangle)]
extern "C" fn sinf(x: f32) -> f32 { math::sin(x) }
#[unsafe(no_mangle)]
extern "C" fn cosf(x: f32) -> f32 { math::cos(x) }
#[unsafe(no_mangle)]
unsafe extern "C" fn sincosf(x: f32, s: *mut f32, c: *mut f32) { unsafe { (*s, *c) = math::sin_cos(x) } }
#[unsafe(no_mangle)]
extern "C" fn atan2f(y: f32, x: f32) -> f32 { math::atan2(y, x) }
#[unsafe(no_mangle)]
extern "C" fn powf(x: f32, y: f32) -> f32 { math::powf(x, y) }
