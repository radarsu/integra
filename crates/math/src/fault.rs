//! Planted faults: deliberate bugs, one line each, that some test must catch
//! (docs/architecture/faults.md).
//!
//! ```ignore
//! let end = if integra_kernel::fault!("spatial.cell_span_drops_last") { last } else { last + 1 };
//! ```
//!
//! `fault!("name")` is the literal `false` in every build but the faults build, so the optimiser
//! removes the branch and what ships is the code without it. Built with `--cfg integra_faults`
//! (`scripts/faults.py`), it is true where the environment variable `INTEGRA_FAULT` names it, read
//! once per process. It lives here, the lowest crate with code, so every engine crate reaches it
//! (`integra_kernel::fault!` above the kernel, `integra_math::fault!` below it).

#[cfg(not(integra_faults))]
#[macro_export]
macro_rules! fault {
    ($name:literal) => {
        false
    };
}

#[cfg(integra_faults)]
#[macro_export]
macro_rules! fault {
    ($name:literal) => {
        $crate::fault::planted($name)
    };
}

/// Whether `INTEGRA_FAULT` names this fault (the faults build only).
#[cfg(integra_faults)]
pub fn planted(name: &str) -> bool {
    static PLANTED: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    PLANTED.get_or_init(|| std::env::var("INTEGRA_FAULT").ok()).as_deref() == Some(name)
}
