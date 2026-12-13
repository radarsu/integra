//! An outdoor air read from JSON (`--air`): the times of day it names, its atmosphere, haze,
//! mist, clouds and grade, as `integra_render::Lighting::outdoors` takes them. A game's own air
//! data has this shape (any other keys, such as notes or sounds, are left to it).
//!
//! ```json
//! { "hero": { "sun": { "elevation": 40, "azimuth": 130 } },
//!   "dusk": { "sun": { "elevation": -4, "azimuth": 250 }, "moon": { "elevation": 25, "azimuth": 90 }, "moon_light": 0.8 },
//!   "atmosphere": { "rayleigh": 1, "turbidity": 3, "aerosol": [0.95, 0.85, 0.7], "anisotropy": 0.75, "ozone": 1, "ground": [0.3, 0.25, 0.2] },
//!   "haze": 0.0015,
//!   "mist": { "density": 0.002, "height": 0, "falloff": 0.07, "glow": 0.25 },
//!   "clouds": { "coverage": 0.4, "altitude": 1000, "size": 1100, "shadows": 0.4 },
//!   "grade": { "exposure": -0.45, "temperature": 0.05, "tint": 0, "contrast": 1.14, "saturation": 1.05 } }
//! ```
//!
//! Whatever is left out is the fair day's (`Outdoors::fair`).

use std::path::Path;

use integra_render::{Atmosphere, Bearing, Daytime, Outdoors};
use serde_json::Value;

/// The air at `spec` (`FILE` or `FILE#/json/pointer`) at its time `moment`.
pub(crate) fn outdoors(spec: &str, moment: &str) -> Result<Outdoors, String> {
    let (file, pointer) = spec.split_once('#').unwrap_or((spec, ""));
    let text = std::fs::read_to_string(Path::new(file)).map_err(|e| format!("--air {file}: {e}"))?;
    let root: Value = serde_json::from_str(&text).map_err(|e| format!("--air {file}: {e}"))?;
    let air = root.pointer(pointer).ok_or_else(|| format!("--air: no `{pointer}` in {file}"))?;
    let time = air.get(moment).ok_or_else(|| format!("--air: no time `{moment}` in {spec}"))?;
    let sun = bearing(time.get("sun")).ok_or_else(|| format!("--air: `{moment}` has no sun"))?;
    let mut out = Outdoors::fair(Daytime::sun_at(sun));
    if let Some(moon) = bearing(time.get("moon")) {
        out.time.moon = moon;
    }
    number(time, "moon_light", &mut out.time.moon_light);
    if let Some(a) = air.get("atmosphere") {
        let at: &mut Atmosphere = &mut out.atmosphere;
        number(a, "rayleigh", &mut at.rayleigh);
        number(a, "turbidity", &mut at.turbidity);
        color(a, "aerosol", &mut at.aerosol);
        number(a, "anisotropy", &mut at.anisotropy);
        number(a, "ozone", &mut at.ozone);
        color(a, "ground", &mut at.ground);
    }
    number(air, "haze", &mut out.fog.haze);
    if let Some(m) = air.get("mist") {
        number(m, "density", &mut out.fog.density);
        number(m, "height", &mut out.fog.height);
        number(m, "falloff", &mut out.fog.falloff);
        number(m, "glow", &mut out.fog.sun_glow);
    }
    if let Some(c) = air.get("clouds") {
        number(c, "coverage", &mut out.clouds.coverage);
        number(c, "altitude", &mut out.clouds.altitude);
        number(c, "size", &mut out.clouds.size);
        number(c, "shadows", &mut out.clouds.shadows);
    }
    if let Some(g) = air.get("grade") {
        number(g, "exposure", &mut out.grade.exposure);
        number(g, "temperature", &mut out.grade.temperature);
        number(g, "tint", &mut out.grade.tint);
        number(g, "contrast", &mut out.grade.contrast);
        number(g, "saturation", &mut out.grade.saturation);
    }
    Ok(out)
}

fn bearing(v: Option<&Value>) -> Option<Bearing> {
    let v = v?;
    Some(Bearing { elevation: v.get("elevation")?.as_f64()? as f32, azimuth: v.get("azimuth")?.as_f64()? as f32 })
}

fn number(v: &Value, key: &str, to: &mut f32) {
    if let Some(n) = v.get(key).and_then(Value::as_f64) {
        *to = n as f32;
    }
}

fn color(v: &Value, key: &str, to: &mut [f32; 3]) {
    if let Some([r, g, b]) =
        v.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).collect::<Vec<_>>()).as_deref()
    {
        *to = [*r as f32, *g as f32, *b as f32];
    }
}
