//! The photographs surfaces are laid with: read once, kept as light with every size down to a texel, and
//! looked up as finely as what is baked can hold.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::expr::{Value, lightness};

/// What the photographs of a recipe are and where they lie: `ph:ASSET/KIND` a Poly Haven texture's,
/// `acg:ASSET/KIND` an ambientCG material's (kinds `diff`, `nor`, `rough`, `ao`, `disp`; at 1k, or `@2k`),
/// both in the asset cache; else a file beside the recipe, `!` before it one of plain numbers, not colour.
pub struct Library {
    beside: PathBuf,
    cache: PathBuf,
    maps: Vec<Map>,
    named: HashMap<String, usize>,
}

struct Map {
    /// Each half the one before, linear: colour as light, else as stored.
    sizes: Vec<Size>,
    /// How light its darkest fiftieth and its lightest are.
    range: [f32; 2],
}

struct Size {
    width: usize,
    height: usize,
    texels: Vec<Value>,
}

/// A photograph laid on a surface.
#[derive(Clone, Debug)]
pub struct Placed {
    map: usize,
    scale: [f32; 2],
    turn: [f32; 2],
    offset: [f32; 2],
    toned: bool,
}

impl Placed {
    /// Where on the photograph `at` (metres along the surface) is: across it, and up it.
    fn on(&self, at: [f32; 2]) -> [f32; 2] {
        let (x, y) = (at[0] * self.scale[0], at[1] * self.scale[1]);
        let [sin, cos] = self.turn;
        [x * cos - y * sin + self.offset[0], x * sin + y * cos + self.offset[1]]
    }

    /// A direction on the photograph (across, up) as one along the surface.
    pub fn along(&self, d: [f32; 2]) -> [f32; 2] {
        let [sin, cos] = self.turn;
        [(d[0] * cos + d[1] * sin) * self.scale[0].signum(), (d[1] * cos - d[0] * sin) * self.scale[1].signum()]
    }
}

impl Library {
    /// Files named by a recipe lie `beside` it.
    pub fn new(beside: &Path) -> Library {
        let cache = std::env::var_os("INTEGRA_ASSET_CACHE").map(PathBuf::from).unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache/integra-assets")
        });
        Library { beside: beside.to_path_buf(), cache, maps: Vec::new(), named: HashMap::new() }
    }

    /// The file a map's name means, and whether it holds colour.
    fn file(&self, name: &str) -> Result<(PathBuf, bool), String> {
        let (path, res) = name.split_once('@').unwrap_or((name, "1k"));
        let parts = |of: &str| -> Result<(String, String), String> {
            let (asset, kind) = of.split_once('/').ok_or_else(|| format!("'{name}': a map is ASSET/KIND"))?;
            Ok((asset.to_string(), kind.to_string()))
        };
        if let Some(of) = path.strip_prefix("ph:") {
            let (asset, kind) = parts(of)?;
            // It calls a colour map one of three things.
            let kinds: &[&str] = match kind.as_str() {
                "nor" => &["nor_gl"],
                "diff" => &["diff", "col", "albedo"],
                other => &[other],
            };
            let files = kinds.iter().map(|k| self.cache.join(format!("polyhaven/{asset}/{res}/{asset}_{k}_{res}.jpg")));
            let first = files.clone().find(|f| f.exists()).or_else(|| files.clone().next()).expect("one");
            Ok((first, kind == "diff"))
        } else if let Some(of) = path.strip_prefix("acg:") {
            let (asset, kind) = parts(of)?;
            let res = res.to_uppercase();
            let kinds = [("diff", "Color"), ("nor", "NormalGL"), ("rough", "Roughness"), ("ao", "AmbientOcclusion"), ("disp", "Displacement")];
            let file = kinds.iter().find(|(k, _)| *k == kind).ok_or_else(|| format!("'{name}': no kind `{kind}`"))?.1;
            Ok((self.cache.join(format!("ambientcg/{asset}/{res}-JPG/{asset}_{res}-JPG_{file}.jpg")), kind == "diff"))
        } else {
            let plain = name.strip_prefix('!');
            Ok((self.beside.join(plain.unwrap_or(name)), plain.is_none()))
        }
    }

    /// `name` laid at `scale` (how many times a metre holds it, each way), turned by `turn`.
    pub fn placed(&mut self, name: &str, scale: [f32; 2], turn: f32, offset: [f32; 2], toned: bool) -> Result<Placed, String> {
        let map = match self.named.get(name) {
            Some(at) => *at,
            None => {
                let (file, colour) = self.file(name)?;
                let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e} (fetch it first)", file.display()))?;
                let image = integra_model::gltf::decode_image(&bytes).map_err(|e| format!("{}: {e}", file.display()))?;
                self.maps.push(Map::of(&image.rgba, image.width as usize, image.height as usize, colour));
                self.named.insert(name.to_string(), self.maps.len() - 1);
                self.maps.len() - 1
            }
        };
        let (sin, cos) = turn.sin_cos();
        Ok(Placed { map, scale, turn: [sin, cos], offset, toned })
    }

    /// What `placed` shows at `at`, metres along the surface, to a texel `texel` metres wide.
    pub fn look(&self, placed: &Placed, at: [f32; 2], texel: f32) -> Value {
        let map = &self.maps[placed.map];
        let [x, y] = placed.on(at);
        let full = &map.sizes[0];
        // How many of its texels one baked covers: past one, a smaller size of it.
        let covers = texel * (placed.scale[0].abs() * full.width as f32).max(placed.scale[1].abs() * full.height as f32);
        let level = covers.max(1e-6).log2().clamp(0.0, (map.sizes.len() - 1) as f32);
        let (below, part) = (level.floor() as usize, level.fract());
        let mut value = if covers < 1.0 { full.eased(x, y) } else { map.sizes[below].straight(x, y) };
        if part > 0.0 && below + 1 < map.sizes.len() && covers >= 1.0 {
            let above = map.sizes[below + 1].straight(x, y);
            value = std::array::from_fn(|k| value[k] + (above[k] - value[k]) * part);
        }
        if placed.toned {
            let [least, most] = map.range;
            return [((lightness(value) - least) / (most - least)).clamp(0.0, 1.0); 3];
        }
        value
    }
}

impl Map {
    fn of(rgba: &[u8], width: usize, height: usize, colour: bool) -> Map {
        let light: Vec<f32> = (0..256)
            .map(|v| {
                let v = v as f32 / 255.0;
                if !colour {
                    v
                } else if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            })
            .collect();
        let texels: Vec<Value> = rgba.as_chunks::<4>().0.iter().map(|t| std::array::from_fn(|k| light[usize::from(t[k])])).collect();
        let mut tones: Vec<f32> = texels.iter().step_by(texels.len().div_ceil(65536)).map(|t| lightness(*t)).collect();
        tones.sort_by(f32::total_cmp);
        let at = |share: f32| tones[((tones.len() - 1) as f32 * share) as usize];
        let range = [at(0.02), at(0.98).max(at(0.02) + 1e-4)];
        let mut sizes = vec![Size { width, height, texels }];
        while sizes.last().is_some_and(|s| s.width > 1 || s.height > 1) {
            let next = sizes.last().expect("one").half();
            sizes.push(next);
        }
        Map { sizes, range }
    }
}

impl Size {
    fn half(&self) -> Size {
        let (width, height) = ((self.width / 2).max(1), (self.height / 2).max(1));
        let at = |x: usize, y: usize| self.texels[y.min(self.height - 1) * self.width + x.min(self.width - 1)];
        let texels = (0..width * height)
            .map(|i| {
                let (x, y) = (i % width * 2, i / width * 2);
                let four = [at(x, y), at(x + 1, y), at(x, y + 1), at(x + 1, y + 1)];
                std::array::from_fn(|k| four.iter().map(|t| t[k]).sum::<f32>() * 0.25)
            })
            .collect();
        Size { width, height, texels }
    }

    /// The texel `x` across and `y` down, round and round.
    fn texel(&self, x: isize, y: isize) -> &Value {
        &self.texels[y.rem_euclid(self.height as isize) as usize * self.width + x.rem_euclid(self.width as isize) as usize]
    }

    /// Where a point (across, up: 0..1 is the photograph) is among the texels' middles.
    fn among(&self, x: f32, y: f32) -> ([isize; 2], [f32; 2]) {
        let at = [(x - x.floor()) * self.width as f32 - 0.5, (1.0 - (y - y.floor())) * self.height as f32 - 0.5];
        (at.map(|v| v.floor() as isize), at.map(|v| v - v.floor()))
    }

    fn weighed(&self, [i, j]: [isize; 2], across: &[f32], down: &[f32], back: isize) -> Value {
        let mut sum = [0.0; 3];
        for (y, h) in down.iter().enumerate() {
            for (x, w) in across.iter().enumerate() {
                let t = self.texel(i + x as isize - back, j + y as isize - back);
                (0..3).for_each(|k| sum[k] += t[k] * w * h);
            }
        }
        sum
    }

    /// Straight between four texels.
    fn straight(&self, x: f32, y: f32) -> Value {
        let (cell, [a, b]) = self.among(x, y);
        self.weighed(cell, &[1.0 - a, a], &[1.0 - b, b], 0)
    }

    /// Drawn larger than it is: a cubic B-spline through sixteen, with no corner to see at a texel.
    fn eased(&self, x: f32, y: f32) -> Value {
        let (cell, at) = self.among(x, y);
        let [across, down] = at.map(|t| {
            let (t2, t3) = (t * t, t * t * t);
            [1.0 - 3.0 * t + 3.0 * t2 - t3, 4.0 - 6.0 * t2 + 3.0 * t3, 1.0 + 3.0 * t + 3.0 * t2 - 3.0 * t3, t3].map(|w| w / 6.0)
        });
        self.weighed(cell, &across, &down, 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A map of `size` texels a side, `of` each (across, down) stored.
    fn library(size: usize, of: impl Fn(usize, usize) -> u8) -> Library {
        let rgba: Vec<u8> = (0..size * size).flat_map(|i| [of(i % size, i / size); 4]).collect();
        let mut library = Library::new(Path::new("."));
        library.maps.push(Map::of(&rgba, size, size, false));
        library.named.insert("a".into(), 0);
        library
    }

    #[test]
    fn up_the_surface_is_up_the_photograph() {
        let mut library = library(8, |_, down| if down < 4 { 255 } else { 0 });
        let placed = library.placed("a", [1.0, 1.0], 0.0, [0.0, 0.0], false).unwrap();
        assert!(library.look(&placed, [0.5, 0.75], 1e-3)[0] > 0.95);
        assert!(library.look(&placed, [0.5, 0.25], 1e-3)[0] < 0.05);
    }

    #[test]
    fn what_a_texel_cannot_hold_is_averaged_and_not_picked() {
        // A checker as fine as its texels, seen from a texel that covers a sixteenth of it.
        let mut library = library(64, |x, y| if (x + y) % 2 == 0 { 255 } else { 0 });
        let placed = library.placed("a", [1.0, 1.0], 0.0, [0.0, 0.0], false).unwrap();
        for i in 0..40 {
            let v = library.look(&placed, [i as f32 * 0.0237, i as f32 * 0.0113], 1.0 / 16.0)[0];
            assert!((v - 0.5).abs() < 0.02, "{v}");
        }
    }

    #[test]
    fn a_turned_map_gives_its_directions_back_along_the_surface() {
        let mut library = library(8, |_, _| 0);
        let placed = library.placed("a", [2.0, 2.0], 0.7, [0.1, 0.2], false).unwrap();
        // A step along the surface, seen on the map, and back.
        let (a, b) = (placed.on([0.3, 0.4]), placed.on([0.3, 0.5]));
        let back = placed.along([(b[0] - a[0]) / 0.2, (b[1] - a[1]) / 0.2]);
        assert!(back[0].abs() < 1e-5 && (back[1] - 1.0).abs() < 1e-5, "{back:?}");
    }
}
