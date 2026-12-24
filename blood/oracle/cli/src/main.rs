//! The Rust engine's tools driving the toy: what `cli/golden_tests.blood` and the toy's own program are compared
//! with. `compare.sh` runs both. With `GAME=yard` in the environment, driving the yard
//! (`yard.rs`).
mod sheets;
mod yard;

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
    extern "C" fn tanf(x: f32) -> f32 { math::tan(x) }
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

struct Shown;
impl integra_kernel::Presenter for Shown {
    type Game = integra_toy::Toy;
}

fn main() -> std::process::ExitCode {
    if std::env::var("GAME").is_ok_and(|game| game == "sheets") {
        sheets::print(&std::env::args().nth(1).expect("the game's data"));
        return std::process::ExitCode::SUCCESS;
    }
    integra_host::set_commit(std::env::var("INTEGRA_COMMIT").ok().map(|c| &*c.leak()));
    integra_data::load(std::path::Path::new(integra_toy::ROOT)).expect("the toy's data");
    if std::env::var("GAME").is_ok_and(|game| game == "yard") {
        return integra_cli::main::<yard::Yard, yard::Shown>();
    }
    integra_cli::main::<integra_toy::Toy, Shown>()
}
