//! Colours as an author says them: linear RGB (`[1, 0.5, 0.2]`), an sRGB hex (`"#ff8a3c"`), or
//! the colour of a body glowing at a temperature (`"2200K"`: a flame's soot, an ember, a
//! filament), each with a gain (`"2200K*4"`) for light brighter than white. And colours over a
//! life ([`Gradient`]).

use serde::Deserialize;

/// Linear RGB light (HDR: above 1 is brighter than white). Written `[r, g, b]`, `"#rrggbb"` or
/// `"#rgb"` (sRGB, as a colour picker shows it), or `"<kelvin>K"` (a black body's colour at that
/// temperature, its brightest channel 1); a string may end in `*<gain>` (`"1800K*3"`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color(pub [f32; 3]);

impl Color {
    pub const WHITE: Color = Color([1.0; 3]);

    /// `text` read as a colour (see [`Color`]).
    pub fn parse(text: &str) -> Result<Color, String> {
        let (base, gain) = match text.split_once('*') {
            Some((base, gain)) => {
                let gain: f32 = gain.trim().parse().map_err(|_| format!("colour `{text}`: its gain `{}` is not a number", gain.trim()))?;
                (base.trim(), gain)
            }
            None => (text.trim(), 1.0),
        };
        let rgb = if let Some(hex) = base.strip_prefix('#') {
            let digits: Vec<u32> = hex.chars().map(|c| c.to_digit(16)).collect::<Option<_>>().ok_or_else(|| bad(text))?;
            let bytes: [u32; 3] = match digits.len() {
                3 => [digits[0] * 17, digits[1] * 17, digits[2] * 17],
                6 => [digits[0] * 16 + digits[1], digits[2] * 16 + digits[3], digits[4] * 16 + digits[5]],
                _ => return Err(bad(text)),
            };
            bytes.map(|b| srgb_to_linear(b as f32 / 255.0))
        } else if let Some(kelvin) = base.strip_suffix(['K', 'k']) {
            let kelvin: f32 = kelvin.trim().parse().map_err(|_| bad(text))?;
            if !(kelvin > 0.0) {
                return Err(bad(text));
            }
            blackbody(kelvin)
        } else {
            return Err(bad(text));
        };
        Ok(Color(rgb.map(|c| c * gain)))
    }
}

fn bad(text: &str) -> String {
    format!("colour `{text}`: write [r, g, b] (linear), \"#rrggbb\" (sRGB) or \"<kelvin>K\", a string optionally ending *<gain>")
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// The colour of a black body at `kelvin`, linear sRGB, its brightest channel 1 (what is outside
/// sRGB cut to it). The Planckian locus by Kim et al.'s fit (1667 K to 25000 K; held past its
/// ends: a cooler body only glows dimmer, which is the author's gain).
pub fn blackbody(kelvin: f32) -> [f32; 3] {
    let t = kelvin.clamp(1667.0, 25000.0) as f64;
    let x = if t <= 4000.0 {
        -0.2661239e9 / (t * t * t) - 0.2343589e6 / (t * t) + 0.8776956e3 / t + 0.179910
    } else {
        -3.0258469e9 / (t * t * t) + 2.1070379e6 / (t * t) + 0.2226347e3 / t + 0.240390
    };
    let y = if t <= 2222.0 {
        -1.1063814 * x * x * x - 1.34811020 * x * x + 2.18555832 * x - 0.20219683
    } else if t <= 4000.0 {
        -0.9549476 * x * x * x - 1.37418593 * x * x + 2.09137015 * x - 0.16748867
    } else {
        3.0817580 * x * x * x - 5.87338670 * x * x + 3.75112997 * x - 0.37001483
    };
    // xyY at Y = 1 to XYZ to linear sRGB.
    let (cx, cy, cz) = (x / y, 1.0, (1.0 - x - y) / y);
    let rgb = [
        3.2404542 * cx - 1.5371385 * cy - 0.4985314 * cz,
        -0.9692660 * cx + 1.8760108 * cy + 0.0415560 * cz,
        0.0556434 * cx - 0.2040259 * cy + 1.0572252 * cz,
    ]
    .map(|c| c.max(0.0));
    let most = rgb[0].max(rgb[1]).max(rgb[2]).max(1e-9);
    rgb.map(|c| (c / most) as f32)
}

impl Color {
    /// A colour as a file writes it (see [`Color`]).
    pub fn from_json(value: &serde_json::Value) -> Result<Color, String> {
        match value {
            serde_json::Value::String(text) => Color::parse(text),
            serde_json::Value::Array(channels) if channels.len() == 3 && channels.iter().all(serde_json::Value::is_number) => {
                Ok(Color(std::array::from_fn(|i| channels[i].as_f64().unwrap_or(0.0) as f32)))
            }
            other => Err(bad(&other.to_string())),
        }
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Color, D::Error> {
        let value = serde_json::Value::deserialize(d)?;
        Color::from_json(&value).map_err(serde::de::Error::custom)
    }
}

/// A colour a file writes where an instance may hand its own over (an input, `crate::Inputs`):
/// a [`Color`], or `"$name"` (the input `name`'s colour) with a gain (`"$tint*2"`): its light is
/// `rgb` times the input's colour, `rgb` alone where it names none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paint {
    pub rgb: [f32; 3],
    /// The input it is times, by its place among the effect's inputs (resolved by the library).
    pub slot: Option<u8>,
}

impl Paint {
    pub const WHITE: Paint = Paint { rgb: [1.0; 3], slot: None };

    pub const fn fixed(rgb: [f32; 3]) -> Paint {
        Paint { rgb, slot: None }
    }

    /// Its light with the inputs' colours `colors` (by slot; one not there is white).
    pub fn of(&self, colors: &[[f32; 3]]) -> [f32; 3] {
        match self.slot.and_then(|s| colors.get(s as usize)) {
            Some(c) => [self.rgb[0] * c[0], self.rgb[1] * c[1], self.rgb[2] * c[2]],
            None => self.rgb,
        }
    }

    /// A colour as a file writes it, and the input it names (see [`Paint`]).
    pub fn from_json(value: &serde_json::Value) -> Result<(Paint, Option<String>), String> {
        if let Some(named) = value.as_str().and_then(|text| text.trim().strip_prefix('$')) {
            let (name, gain) = match named.split_once('*') {
                Some((name, gain)) => {
                    let g: f32 = gain.trim().parse().map_err(|_| format!("colour `${named}`: its gain `{}` is not a number", gain.trim()))?;
                    (name.trim(), g)
                }
                None => (named.trim(), 1.0),
            };
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err(format!("colour `${named}`: `$` names an input (`\"$tint\"`, `\"$tint*2\"`)"));
            }
            return Ok((Paint { rgb: [gain; 3], slot: None }, Some(name.to_string())));
        }
        Ok((Paint::fixed(Color::from_json(value)?.0), None))
    }
}

/// A single [`Paint`] as a file writes it, the input it names kept until the library resolves it
/// ([`PaintFile::resolve`]).
#[derive(Clone, Debug, PartialEq)]
pub struct PaintFile {
    pub paint: Paint,
    pub input: Option<String>,
}

impl PaintFile {
    pub const WHITE: PaintFile = PaintFile { paint: Paint::WHITE, input: None };

    /// Its input named by its place among `inputs` (the effect's colour inputs).
    pub fn resolve(&self, inputs: &[&str]) -> Result<Paint, String> {
        Ok(Paint { slot: slot(self.input.as_deref(), inputs)?, ..self.paint })
    }
}

impl<'de> Deserialize<'de> for PaintFile {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<PaintFile, D::Error> {
        let value = serde_json::Value::deserialize(d)?;
        Paint::from_json(&value).map(|(paint, input)| PaintFile { paint, input }).map_err(serde::de::Error::custom)
    }
}

/// `name`'s place among `inputs` (none: none).
fn slot(name: Option<&str>, inputs: &[&str]) -> Result<Option<u8>, String> {
    name.map(|n| {
        inputs
            .iter()
            .position(|i| *i == n)
            .map(|s| s as u8)
            .ok_or_else(|| crate::expand::unknown("colour input", n, inputs.iter().copied()))
    })
    .transpose()
}

/// A colour over 0..1 (a particle's life): one colour; a list of colours evenly spaced from 0 to
/// 1 (`["#fff", "2200K", "#200"]`); or `{ "keys": [[t, colour], ...] }`. Linear between keys,
/// held past the ends. A colour among them may be an input's ([`Paint`]: `"$tint"`).
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    keys: Vec<(f32, Paint)>,
    /// The inputs its keys name, by key, until the library resolves them ([`Gradient::resolve`]).
    named: Vec<(usize, String)>,
}

impl Gradient {
    pub fn constant(color: [f32; 3]) -> Gradient {
        Gradient { keys: vec![(0.0, Paint::fixed(color))], named: Vec::new() }
    }

    /// Its colour at `t` with every input white (as [`Gradient::at_with`] with none).
    pub fn at(&self, t: f32) -> [f32; 3] {
        self.at_with(t, &[])
    }

    /// Its colour at `t`, its inputs' colours `colors` (by slot).
    pub fn at_with(&self, t: f32, colors: &[[f32; 3]]) -> [f32; 3] {
        let t = t.clamp(0.0, 1.0);
        match self.keys.iter().position(|(k, _)| *k >= t) {
            None => self.keys.last().map_or([0.0; 3], |k| k.1.of(colors)),
            Some(0) => self.keys[0].1.of(colors),
            Some(i) => {
                let (a, b) = (self.keys[i - 1], self.keys[i]);
                let f = ((t - a.0) / (b.0 - a.0).max(1e-6)).clamp(0.0, 1.0);
                integra_math::vec::lerp(a.1.of(colors), b.1.of(colors), f)
            }
        }
    }

    /// Its colour at 0 and at 1 (its inputs white).
    pub fn ends(&self) -> ([f32; 3], [f32; 3]) {
        (self.at(0.0), self.at(1.0))
    }

    /// Its two ends with its inputs' colours `colors`, when it is no more than a straight run from
    /// one to the other (one colour, or two at 0 and 1): what a flipbook emitter's record holds.
    pub fn linear(&self, colors: &[[f32; 3]]) -> Option<([f32; 3], [f32; 3])> {
        match self.keys.as_slice() {
            [one] => Some((one.1.of(colors), one.1.of(colors))),
            [first, last] if first.0 == 0.0 && last.0 == 1.0 => Some((first.1.of(colors), last.1.of(colors))),
            _ => None,
        }
    }

    /// Its brightest channel anywhere along it (an input's colour counted white).
    pub fn brightest(&self) -> f32 {
        self.keys.iter().flat_map(|k| k.1.rgb).fold(0.0, f32::max)
    }

    /// How many colours it runs through.
    pub fn stops(&self) -> usize {
        self.keys.len()
    }

    /// Whether any of its colours is an input's.
    pub fn takes_input(&self) -> bool {
        !self.named.is_empty() || self.keys.iter().any(|k| k.1.slot.is_some())
    }

    /// The inputs its colours name, each once.
    pub fn inputs(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for (_, name) in &self.named {
            if !out.contains(&name.as_str()) {
                out.push(name);
            }
        }
        out
    }

    /// Its inputs named by their place among `inputs` (the effect's colour inputs).
    pub fn resolve(mut self, inputs: &[&str]) -> Result<Gradient, String> {
        for (key, name) in std::mem::take(&mut self.named) {
            self.keys[key].1.slot = slot(Some(&name), inputs)?;
        }
        Ok(self)
    }
}

impl Gradient {
    /// A gradient as a file writes it (see [`Gradient`]).
    pub fn from_json(value: &serde_json::Value) -> Result<Gradient, String> {
        const FORMS: &str = "a colour, a list of colours over its life, or { \"keys\": [[t, colour], ...] }";
        let keyed = |keys: Vec<(f32, (Paint, Option<String>))>| {
            let named = keys.iter().enumerate().filter_map(|(i, (_, (_, n)))| Some((i, n.clone()?))).collect();
            Gradient { keys: keys.into_iter().map(|(t, (p, _))| (t, p)).collect(), named }
        };
        match value {
            // Three numbers are one colour, not three.
            serde_json::Value::Array(items) if items.len() == 3 && items.iter().all(serde_json::Value::is_number) => {
                Ok(Gradient::constant(Color::from_json(value)?.0))
            }
            serde_json::Value::String(_) => Ok(keyed(vec![(0.0, Paint::from_json(value)?)])),
            serde_json::Value::Array(items) if items.is_empty() => Err("a gradient needs at least one colour".into()),
            serde_json::Value::Array(items) => {
                let last = (items.len() - 1).max(1) as f32;
                let keys = items.iter().enumerate().map(|(i, c)| Ok((i as f32 / last, Paint::from_json(c)?)));
                Ok(keyed(keys.collect::<Result<_, String>>()?))
            }
            serde_json::Value::Object(fields) => {
                if let Some(extra) = fields.keys().find(|k| *k != "keys") {
                    return Err(crate::expand::unknown("field of a gradient", extra, ["keys"]));
                }
                let keys = fields.get("keys").and_then(serde_json::Value::as_array).ok_or(FORMS)?;
                let keys = keys
                    .iter()
                    .map(|key| match key.as_array().map(Vec::as_slice) {
                        Some([t, colour]) => Ok((t.as_f64().ok_or(FORMS)? as f32, Paint::from_json(colour)?)),
                        _ => Err(FORMS.to_string()),
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                if keys.is_empty() || keys.windows(2).any(|w| w[1].0 < w[0].0) {
                    return Err("a gradient's keys must be some, in order of time".into());
                }
                Ok(keyed(keys))
            }
            _ => Err(FORMS.into()),
        }
    }
}

impl<'de> Deserialize<'de> for Gradient {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Gradient, D::Error> {
        let value = serde_json::Value::deserialize(d)?;
        Gradient::from_json(&value).map_err(serde::de::Error::custom)
    }
}
