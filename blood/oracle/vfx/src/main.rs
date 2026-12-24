//! The effects' results as text and hashes, which `ig.vfx`'s golden tests assert: one line each of `golden.txt`.
//! `cargo run > golden.txt` writes them all; `cargo run -- <kind>…` the named kinds only; `cargo run -- dump <effect>
//! <way> <quality> <frame>` what one frame of one effect hands over, to look at where the two differ; `cargo run --
//! options <file>` what the effects of another file than `options.txt` are, a line each.
mod catalog;
mod cost;
mod library;
mod lint;
mod made;
mod play;
mod textures;

/// The platform's functions, answered with the engine's own: the crates then have the bits they have on every target
/// of the port.
mod libm {
    use integra_kernel::math;
    #[unsafe(no_mangle)]
    extern "C" fn sinf(x: f32) -> f32 { math::sin(x) }
    #[unsafe(no_mangle)]
    extern "C" fn cosf(x: f32) -> f32 { math::cos(x) }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn sincosf(x: f32, s: *mut f32, c: *mut f32) { unsafe { (*s, *c) = math::sin_cos(x) } }
    #[unsafe(no_mangle)]
    extern "C" fn tanf(x: f32) -> f32 { math::tan(x) }
    #[unsafe(no_mangle)]
    extern "C" fn acosf(x: f32) -> f32 { math::acos(x) }
    #[unsafe(no_mangle)]
    extern "C" fn asinf(x: f32) -> f32 { math::asin(x) }
    #[unsafe(no_mangle)]
    extern "C" fn atan2f(y: f32, x: f32) -> f32 { math::atan2(y, x) }
    #[unsafe(no_mangle)]
    extern "C" fn expf(x: f32) -> f32 { math::exp(x) }
    #[unsafe(no_mangle)]
    extern "C" fn exp2f(x: f32) -> f32 { math::powf(2.0, x) }
    #[unsafe(no_mangle)]
    extern "C" fn logf(x: f32) -> f32 { math::ln(x) }
    #[unsafe(no_mangle)]
    extern "C" fn log10f(x: f32) -> f32 { math::ln(x) / std::f32::consts::LN_10 }
    #[unsafe(no_mangle)]
    extern "C" fn powf(x: f32, y: f32) -> f32 { math::powf(x, y) }
    #[unsafe(no_mangle)]
    extern "C" fn cbrtf(x: f32) -> f32 { math::powf(x, 1.0 / 3.0) }
    #[unsafe(no_mangle)]
    extern "C" fn hypotf(x: f32, y: f32) -> f32 { math::hypot(x, y) }
}

pub fn text_hash(text: &str) -> String {
    let mut h = integra_math::hash::Fnv64::default();
    h.write(text.as_bytes());
    format!("{:016x}", h.finish())
}

fn main() {
    let wanted: Vec<String> = std::env::args().skip(1).collect();
    let on = |kind: &str| wanted.is_empty() || wanted.iter().any(|w| w == kind);
    let files = library::Files::read();
    let library = files.library();
    if wanted.first().is_some_and(|w| w == "schema_text") {
        return library::schema_text();
    }
    if wanted.first().is_some_and(|w| w == "dump") {
        let made = wanted.get(1).is_some_and(|w| w.contains('/'));
        return if made { made::dump(&wanted[1..]) } else { play::dump(&library, &wanted[1..]) };
    }
    if on("schema") {
        library::schema();
    }
    if on("read") {
        library::read(&library);
    }
    if on("broken") {
        library::broken(&files);
    }
    if on("play") {
        play::all(&library);
    }
    if on("cost") {
        cost::all(&library);
    }
    if on("textures") {
        textures::all(&library);
    }
    if on("made") {
        made::all();
    }
    if on("options") {
        made::options(wanted.get(1).filter(|w| w.contains('/')));
    }
    if on("sources") {
        made::sources();
    }
    if on("catalog") {
        catalog::all();
    }
    if on("lint") {
        lint::all(&library);
    }
}
