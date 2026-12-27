//! **What an author who cannot see the result gets wrong**, found from the data alone
//! ([`lint`]): the mistakes the authoring guide lists under "what looks wrong, and why" and
//! "roles and quality", each with what to change. It reads the effect as it is played (its params
//! put in, the effects it uses laid into it), so a finding in a used part is named by its layer
//! (`<use>/<layer>`).
//!
//! Every rule is narrow on purpose: it fires where the data all but proves the fault and is
//! silent where it merely might be there, since a lint that cries wolf is switched off. A warning
//! ([`Severity::Warn`]) is a fault to mend; a note ([`Severity::Note`]) is right for some effects
//! and wrong for most, to be looked at once.

use integra_render::{EffectSprite, Sprite, VfxMaterial, VfxShape};

use crate::cost::Budget;
use crate::eval::{Quality, flaring};
use crate::format::{Role, Without};
use crate::library::{Effect, EffectId, Emitter, Frames, Layer, Library, Look, MESH_SHAPES, Ribbon, RibbonSource, ShapeKind, What};

/// How little broken a blast's front may be before it is a circle drawn with a compass.
const WHOLE: f32 = 0.15;
/// The longest one stroke of a bolt stands (seconds), and the longest a bolt strikes again and again:
/// real ones flicker for a few tenths of a second, each stroke gone in a few frames.
const STROKE: f32 = 0.2;
const STRUCK: f32 = 0.6;
/// An arc this wide with its glow and this long (metres) is a bolt; a finer or a shorter one crackles
/// over a blade, a body or a shot for as long as that does.
const BOLT: f32 = 0.25;
const BOLT_LONG: f32 = 4.0;
/// Light this bright (a multiple of the unit the scene's own is in) turns the ground its colour.
const FLOODED: f32 = 0.5;

/// How sure a [`Finding`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// A fault: mend it.
    Warn,
    /// Right for some effects, wrong for most: look once.
    Note,
}

/// One thing [`lint`] found.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Finding {
    pub severity: Severity,
    /// Which rule (stable: what a tool filters by and the guide explains).
    pub code: &'static str,
    /// The layer it is about (none: the effect as a whole).
    pub layer: Option<String>,
    /// What is wrong and what to change.
    pub message: String,
}

/// The speed a flight is judged at, metres a second (a projectile's: what the game's cost test
/// and the preview fly one at).
const FLIGHT_SPEED: f32 = 30.0;

/// How many of an emitter's particles are alive at once at its fullest, before any thinning: its
/// burst and what its rate lays down in its longest life (or its window, if that is shorter),
/// no more than its cap.
pub(crate) fn alive_of(effect: &Effect, layer: &Layer, e: &Emitter) -> f32 {
    alive(effect, layer, e)
}

fn alive(effect: &Effect, layer: &Layer, e: &Emitter) -> f32 {
    let window = layer.end.min(effect.duration) - layer.start;
    let rate = e.rate + e.per_metre * FLIGHT_SPEED;
    let count = e.burst as f32 + rate * e.life.most.min(window);
    if e.most > 0 { count.min(e.most as f32) } else { count }
}

/// Whether two layers are ever drawn at the same moment.
fn overlap(a: &Layer, b: &Layer) -> bool {
    a.start < b.end && b.start < a.end
}

/// A ramp's brightest light (its top stop's brightest channel).
fn ramp_peak(library: &Library, ramp: u32) -> f32 {
    library.ramps.get(ramp as usize).map_or(1.0, |(_, row)| row.iter().flat_map(|c| [c[0], c[1], c[2]]).fold(0.0, f32::max))
}

/// Whether a flipbook emitter's `glow` draws anything through `ramp`: its book's frames carry the
/// light of hot gas, or (one baked without: smoke alone, read at the ramp's foot everywhere) the
/// ramp's foot is not black.
fn glows(library: &Library, book: u32, ramp: u32) -> bool {
    let dark = |row: &[[f32; 4]]| row[0][..3].iter().all(|c| *c <= 0.0);
    library.book(book).is_none_or(|texture| texture.emissive) || !library.ramps.get(ramp as usize).is_none_or(|(_, row)| dark(row))
}

/// How bright an emitter's sprites get: a flipbook's glow through its ramp, a procedural
/// sprite's colour times its glow.
fn brightness(library: &Library, e: &Emitter) -> f32 {
    let glow = e.glow.most().max(0.0);
    match e.look {
        Look::Book { book, ramp, .. } if !glows(library, book, ramp) => 0.0,
        Look::Book { ramp, .. } if e.distort.is_none() => glow * ramp_peak(library, ramp),
        Look::Particle(_) | Look::Effect(_) => glow * e.color.brightest(),
        _ => 0.0,
    }
}

/// How bright a material's light gets through its ramp (0 for a distortion's).
fn material_brightness(library: &Library, m: &VfxMaterial) -> f32 {
    match m.flags() {
        f if f & VfxMaterial::DISTORT != 0 => 0.0,
        f if f & VfxMaterial::PLAIN != 0 => m.look[1],
        _ => m.look[1] * ramp_peak(library, m.look[0] as u32),
    }
}

/// The fields layer `index` of `effect` writes that do nothing as it is, each with why: read off
/// the file as it is played (`Effect::flat`), so only what is written is named, never a default.
/// A field is here only where the player ([`crate::eval`]) provably never reads it for what the
/// layer shows.
fn ignored(library: &Library, effect: &Effect, index: usize, layer: &Layer) -> Vec<(&'static str, &'static str)> {
    let written = &effect.flat["layers"][index];
    // A field by its path (`shape.radius`), if the file writes it.
    let has = |path: &str| path.split('.').try_fold(written, |at, key| at.get(key)).is_some();
    let mut found: Vec<(&'static str, &'static str)> = Vec::new();
    let mut all = |fields: &[&'static str], why: &'static str| found.extend(fields.iter().filter(|f| has(f)).map(|f| (*f, why)));
    // A distortion's material: nothing of its own is drawn.
    const BENT: &str = "a distortion shows nothing of its own: only how much of it there is bends the light behind it";
    // A material not lit: nothing is shaded by its normal.
    const UNLIT: &str = "it tilts the normal a `lit` material is shaded by: with no `lit`, nothing is shaded";
    match &layer.what {
        What::Sprites(e) => {
            match e.look {
                Look::Book { liquid: false, .. } if e.distort.is_some() => all(&["ramp", "glow", "color", "lit", "param"], BENT),
                Look::Book { book, ramp, liquid, .. } => {
                    if !glows(library, book, ramp) {
                        all(
                            &["ramp", "glow"],
                            "its flipbook gives off no light (smoke baked alone, or water): it has no hot gas for a ramp to colour or `glow` to brighten",
                        );
                    }
                    if !liquid {
                        all(&["param"], "it is a soft particle's own number (a `glow`'s core, how ragged a `puff`), or how dense a liquid book's liquid is: another flipbook has none");
                    }
                    if e.flat {
                        all(&["stretch"], "a `flat` sprite lies on the ground: it is not drawn out along its flight");
                    }
                }
                Look::Particle(_) | Look::Effect(_) | Look::Trail => {
                    all(&["ramp"], "a ramp colours a flipbook's fire: a procedural sprite's light is its `color` times its `glow`");
                    all(&["erosion", "frames"], "only a flipbook (`book`) has frames to play and to eat away");
                    all(&["lit"], "it says how lit a flipbook's smoke is: a procedural sprite is lit, or glows, as its kind is");
                    all(&["soft"], "it says how far in front of the scene a flipbook fades in: a procedural sprite softens by its size");
                }
            }
            match e.look {
                Look::Particle(Sprite::Spark | Sprite::Drop) | Look::Book { .. } => {}
                Look::Particle(_) => all(&["stretch"], "of the soft particles only a `spark` and a `drop` are drawn out along their flight"),
                Look::Effect(integra_render::EffectSprite::Flame) => {
                    all(&["stretch"], "a `flame` stands up from its root by its size: it is not drawn out along its flight")
                }
                Look::Effect(_) => {}
                Look::Trail => all(
                    &["color", "glow", "spin", "spin_rate", "stretch", "flat"],
                    "`\"sprite\": \"none\"` draws only its `trail`, whose colour and light are the trail's own `color` and `material`",
                ),
            }
            if matches!(e.look, Look::Effect(_) | Look::Trail) {
                all(&["param"], "it is a soft particle's own number (`glow`, `puff`, `ring`, `ripple`): this sprite has none");
            }
            if !matches!(e.shape, ShapeKind::Sphere | ShapeKind::Disc | ShapeKind::Ring | ShapeKind::Body) {
                all(
                    &["shape.radius"],
                    "only a `sphere`, a `disc`, a `ring` and a `body` (how far off its skin) have a radius: a `point` and a `cone` spawn at the layer's place, a `line` along its `length`, a `box` through its `size`, a `path` along where the origin was",
                );
            }
            if e.shape != ShapeKind::Cone {
                all(&["shape.angle"], "it is a `cone`'s half angle");
            }
            if !matches!(e.shape, ShapeKind::Line | ShapeKind::Path) {
                all(&["shape.length"], "it is a `line`'s length (metres) or a `path`'s (seconds)");
            }
            if !matches!(e.shape, ShapeKind::Sphere | ShapeKind::Disc | ShapeKind::Box) {
                all(&["shape.surface"], "only a `sphere` (its skin), a `disc` (its rim) and a `box` (its faces) have a surface to spawn on");
            }
            if e.wind > 0.0 && e.drag <= 1e-4 {
                all(&["wind"], "the wind carries a particle by its `drag` towards the moving air: with no `drag` it flies through the air untouched");
            }
            if e.speed.most == 0.0 && e.speed.least == 0.0 {
                all(&["velocity.direction", "velocity.spread"], "its `speed` is 0: it sets off no way at all");
            }
        }
        What::Ribbon(r) => {
            if matches!(r.source, RibbonSource::Path | RibbonSource::Line) {
                all(
                    &["amplitude", "wavelength", "speed", "phase"],
                    "only a `wave`, a `helix` and an `arc` sway, coil or stray: a `path` and a `line` run straight",
                );
            }
            if r.source == RibbonSource::Arc {
                all(&["segments", "u_scale"], "an arc is drawn in as many pieces as its kinks ask, and shows no material to lay along it");
            }
            if r.to.is_some() {
                all(&["length"], "it runs to its `to`: `length` is how far a line or an arc reaches only with no `to` and no target");
            }
            if r.material.flags() & VfxMaterial::DISTORT != 0 {
                all(&["color", "material.ramp", "material.intensity", "material.opacity", "material.lit", "material.relief"], BENT);
            } else if r.material.light[0] <= 0.0 {
                all(&["material.relief"], UNLIT);
            }
        }
        What::Mesh(m) => {
            if matches!(m.shape, integra_render::VfxShape::Sphere | integra_render::VfxShape::Dome | integra_render::VfxShape::Disc) {
                all(&["params"], "a `sphere`, a `dome` and a `disc` have no numbers of their own");
            }
            if m.material.flags() & VfxMaterial::DISTORT != 0 {
                all(&["color", "material.ramp", "material.intensity", "material.opacity", "material.lit", "material.relief"], BENT);
            } else if m.material.light[0] <= 0.0 {
                all(&["material.relief"], UNLIT);
            }
        }
        What::Volume(v) => {
            if v.glow.most() <= 0.0 {
                all(&["ramp", "heat"], "it never glows (its `glow` is 0): it has no hot gas to colour or to spread");
            }
            if v.density.most() <= 0.0 {
                all(&["albedo"], "it has no smoke (its `density` is 0): fire only");
            }
        }
        What::Debris(d) => {
            if !matches!(d.shape, crate::debris::From::Sphere | crate::debris::From::Disc | crate::debris::From::Ring) {
                all(
                    &["shape.radius"],
                    "only a `sphere`, a `disc` and a `ring` have a radius: a `point` and a `cone` throw from the layer's place",
                );
            }
            if d.shape != crate::debris::From::Cone {
                all(&["shape.angle"], "it is a `cone`'s half angle");
            }
            if d.bounces == 0 {
                all(&["bounce"], "it has no `bounces`: it slides to rest where it first lands");
            }
        }
        What::Decal(d) => {
            if !matches!(d.kind, integra_render::DecalKind::Scorch | integra_render::DecalKind::Fissures) {
                all(&["glow", "glow_color"], "only a `scorch` and `fissures` glow from within: frost, a wet patch and a splatter give off no light");
            } else if d.glow.most() <= 0.0 {
                all(&["glow_color"], "it never glows (its `glow` is 0)");
            }
        }
        What::Light(_) | What::Fog(_) => {}
    }
    found
}

/// The curves `layer` runs over its window that are not the same all along, by their fields'
/// names (none for an emitter: its curves run over each particle's life).
fn moving(layer: &Layer) -> Vec<&'static str> {
    let curves: Vec<(&'static str, &crate::Curve)> = match &layer.what {
        What::Sprites(_) | What::Debris(_) => Vec::new(),
        What::Ribbon(r) => vec![("fade", &r.fade)],
        What::Mesh(m) => vec![("scale", &m.scale), ("alpha", &m.alpha), ("reveal", &m.reveal[0]), ("reveal", &m.reveal[1])],
        What::Light(l) => vec![("intensity", &l.intensity), ("radius", &l.radius)],
        What::Fog(f) => vec![("radius", &f.radius), ("density", &f.density), ("glow", &f.glow)],
        What::Decal(d) => vec![("radius", &d.radius), ("opacity", &d.opacity), ("glow", &d.glow)],
        What::Volume(v) => vec![
            ("scale", &v.scale),
            ("density", &v.density),
            ("glow", &v.glow),
            ("heat", &v.heat),
            ("erosion", &v.erosion),
            ("hollow", &v.hollow),
            ("cool", &v.form[0]),
            ("thin", &v.form[1]),
            ("ragged", &v.form[2]),
            ("core", &v.form[3]),
        ],
    };
    let mut names: Vec<&'static str> = curves.into_iter().filter(|(_, curve)| curve.varies()).map(|(name, _)| name).collect();
    names.dedup();
    names
}

/// The mean of a curve over 0..1.
fn mean(curve: &crate::Curve) -> f32 {
    (0..=32).map(|i| curve.at(i as f32 / 32.0)).sum::<f32>() / 33.0
}

/// Everything about `effect` of `library` that is likely a mistake (see the module docs), the
/// effect's own first, then its layers' in order.
pub fn lint(library: &Library, effect: EffectId) -> Vec<Finding> {
    let effect = library.effect(effect);
    let mut found = Vec::new();
    let mut find = |severity: Severity, code: &'static str, layer: Option<&Layer>, message: String| {
        found.push(Finding { severity, code, layer: layer.map(|l| l.name.clone()), message });
    };
    let warn = Severity::Warn;

    // Roles: something must be for play, and not everything.
    let sprites: Vec<(&Layer, &Emitter)> = effect
        .layers
        .iter()
        .filter_map(|l| match &l.what {
            What::Sprites(e) => Some((l, &**e)),
            _ => None,
        })
        .collect();
    if !effect.part && !effect.layers.is_empty() && effect.layers.iter().all(|l| l.role.gameplay <= 0.0) {
        find(
            warn,
            "no-gameplay",
            None,
            "no layer has a `gameplay` role: at the lowest quality, or when a fight fills the screen, the whole effect may be \
             thinned to nothing. Give what tells the player something (its flash, its core, its light) `\"role\": \"gameplay\"`, \
             or a `gameplay` share."
                .into(),
        );
    }
    if effect.layers.len() >= 3 && effect.layers.iter().all(|l| l.role.single() == Some(Role::Gameplay)) {
        find(
            warn,
            "all-gameplay",
            None,
            "every layer is `gameplay`, which is never thinned: nothing of it can be left out at a low quality or in a full \
             fight. Keep `gameplay` for what a player must see; make the rest `identity` (the default) or `cosmetic`, or give \
             a layer shares (`{ \"gameplay\": 1, \"cosmetic\": 3 }`)."
                .into(),
        );
    }
    for (layer, e) in &sprites {
        let never_thinned = alive(effect, layer, e) * layer.role.gameplay;
        if never_thinned > 40.0 {
            find(
                warn,
                "gameplay-heavy",
                Some(layer),
                format!(
                    "about {never_thinned:.0} of its sprites are `gameplay`, drawn whatever the quality and however full the \
                     fight: keep what is for play small. Give most of it to `identity` or `cosmetic` by shares \
                     (`\"role\": {{ \"gameplay\": 1, \"identity\": 3 }}`)."
                ),
            );
        }
    }

    // Fire with no light of its own.
    let lit = effect.layers.iter().any(|l| match &l.what {
        What::Light(_) => true,
        What::Ribbon(r) => r.light.is_some(),
        _ => false,
    });
    let brightest = effect
        .layers
        .iter()
        .map(|l| match &l.what {
            What::Sprites(e) => brightness(library, e),
            What::Ribbon(r) => material_brightness(library, &r.material),
            What::Mesh(m) => material_brightness(library, &m.material),
            What::Volume(v) => v.glow.most().max(0.0) * ramp_peak(library, v.ramp),
            What::Debris(d) => d.glow.most().max(0.0),
            What::Decal(d) if d.glows() => d.glow.most().max(0.0) * d.glow_color.iter().copied().fold(0.0, f32::max),
            _ => 0.0,
        })
        .fold(0.0, f32::max);
    if !effect.part && !lit && brightest >= 4.0 {
        find(
            Severity::Note,
            "no-light",
            None,
            "it glows (fire, a flash, hot gas) and has no `light` layer: it will not light the ground or the faces round it, \
             and will look pasted on. Add one (`\"kind\": \"light\"`, its `intensity` following the glow), unless it only ever \
             plays with an effect that has one."
                .into(),
        );
    }

    for (layer, e) in &sprites {
        let size = e.size.most() * e.size_random.most.max(e.size_random.least) * layer.scale;
        let burst_only = e.burst > 0 && e.rate <= 0.0 && e.per_metre <= 0.0;

        // A flash: a bright glow sprite thrown once. Brief and no bigger than the fire, or it is haze.
        if matches!(e.look, Look::Particle(Sprite::Glow)) && burst_only && !e.attached && brightness(library, e) >= 2.5 {
            let bright_for = e.life.most * mean(&e.alpha).clamp(0.0, 1.0);
            if bright_for > 0.12 {
                find(
                    warn,
                    "haze-ball",
                    Some(layer),
                    format!(
                        "a flash that stays {bright_for:.2} s at full brightness (its `life` times its mean `alpha`): past \
                         about 0.12 s a flash reads as a ball of haze, not as light. Two or three frames: `\"life\": 0.08`, \
                         `\"alpha\": [1, 0]`; what lingers belongs to the `light` layer."
                    ),
                );
            } else if size > 1.5 * effect.size {
                find(
                    warn,
                    "haze-ball",
                    Some(layer),
                    format!(
                        "a flash {size:.2} m in radius in an effect {:.2} m big: past about 1.5 times the effect's `size` it \
                         hides the fire in a ball of haze. A little larger than the fire is enough (`\"size\"` near {:.2}).",
                        effect.size,
                        1.2 * effect.size
                    ),
                );
            }
        }

        // Many alike at once: the same size, the same turn, the same frame.
        let small = size < 0.05 * effect.size || matches!(e.look, Look::Particle(Sprite::Spark) | Look::Trail);
        let same_size = e.size_random.least == e.size_random.most;
        let same_turn = e.spin.least == e.spin.most && e.spin_rate.least == e.spin_rate.most;
        let same_frame = !matches!((e.look, e.frames), (Look::Book { looped: true, .. }, Frames::Rate(_)));
        if e.burst >= 8 && !small && same_size && same_turn && same_frame {
            find(
                warn,
                "picket-fence",
                Some(layer),
                format!(
                    "a burst of {} sprites all the same size, turn and frame: they read as a row of copies (a picket fence). \
                     Give them `\"size_random\": [0.75, 1.25]` and, unless they must stand upright, `\"spin\": [0, 360]`; \
                     fewer, larger and more varied is better than many alike.",
                    e.burst
                ),
            );
        }

        // Beads: dots alike, thrown abreast or strung along a line.
        let dot = matches!(e.look, Look::Particle(Sprite::Glow | Sprite::Spark | Sprite::Drop) | Look::Effect(EffectSprite::Ember | EffectSprite::Glow))
            && size < 0.15 * effect.size.max(1.0);
        let one = |least: f32, most: f32| least > 0.75 * most;
        let many = alive(effect, layer, e);
        let abreast = burst_only && e.burst >= 8 && e.speed.most > 1.0 && one(e.speed.least, e.speed.most) && one(e.life.least, e.life.most);
        let drawn_out = e.stretch > 0.0 && e.speed.most > 0.5;
        let strung = (e.per_metre > 0.0 || matches!(e.shape, ShapeKind::Line | ShapeKind::Path | ShapeKind::Ring)) && many >= 6.0 && same_size && !drawn_out;
        if dot && (abreast || strung) {
            find(
                warn,
                "beads",
                Some(layer),
                if abreast {
                    format!(
                        "{} sparks thrown at one speed that die at one age: they fly abreast, a hoop of beads. Many small and a \
                         few bright, none like the next: `speed` from a third of its most (`[2, 9]`), `life` as wide, \
                         `\"size_random\": [0.4, 1.4]`, a `stretch` near 0.03, and `drag` and `gravity` to slow and drop them.",
                        e.burst
                    )
                } else {
                    format!(
                        "about {many:.0} round dots of one size laid along a line: beads on a string. Draw them out along their \
                         flight (`sprite` `spark`, `stretch` near 0.03, some `speed`), vary them (`\"size_random\": [0.4, 1.4]`), or \
                         lay a `ribbon` there instead."
                    )
                },
            );
        }

        // Gone while still there: neither faded, eaten away, shrunk nor played out.
        let ends_visible = e.alpha.at(1.0) > 0.25 && e.size.at(1.0) > 0.25 * e.size.most();
        let plays_out = matches!((e.look, e.frames), (Look::Book { looped: false, .. }, Frames::Life(_)));
        let glows_out = !matches!(e.look, Look::Book { .. }) && e.glow.most() > 0.0 && e.glow.at(1.0) <= 0.0;
        let gathered = e.attract > 0.0;
        if ends_visible && e.erosion.at(1.0) < 0.5 && !plays_out && !glows_out && !gathered && !e.held {
            find(
                warn,
                "pop-out",
                Some(layer),
                format!(
                    "its sprites die at alpha {:.2} with nothing eating them away: they pop out of sight. End `alpha` at 0 \
                     (`[0, 1, 0.8, 0]`), or erode a flipbook away (`\"erosion\": [0, 0.2, 0.9]`), or shrink it to nothing.",
                    e.alpha.at(1.0)
                ),
            );
        }

        // Smoke as dirt: lit, nearly black, nearly opaque.
        if let Look::Book { book, ramp, .. } = e.look {
            let (birth, death) = e.color.ends();
            let albedo = birth.iter().chain(&death).copied().fold(0.0, f32::max);
            if e.distort.is_none() && e.lit >= 0.5 && albedo < 0.014 && e.alpha.most() >= 0.8 {
                find(
                    warn,
                    "dirt-clumps",
                    Some(layer),
                    format!(
                        "smoke with albedo {albedo:.3} at alpha {:.2}: nearly black and nearly opaque, it reads as clumps of \
                         dirt. Lighter (`\"color\"` near [0.03, 0.028, 0.026] or above), thinner (`alpha` peaking near 0.6), \
                         bigger, and eaten away late (`erosion` rising in its last third).",
                        e.alpha.most()
                    ),
                );
            }
            // Fire past what its ramp was baked for.
            if e.distort.is_none() && glows(library, book, ramp) && e.glow.most() > 4.0 {
                find(
                    warn,
                    "too-bright",
                    Some(layer),
                    format!(
                        "a flipbook glowing at {:.1} times its ramp: fire this bright washes out to salmon and pink (the \
                         ramp is HDR already; a `glow` near 1 is the baked look). Keep its peak under about 3.5, and put a \
                         burst's first-frame brightness in a flash and the `light`.",
                        e.glow.most()
                    ),
                );
            }
        }

        // A flight's heart left behind where it was spawned. An effect played on a figure (one that
        // spawns on a body) is no shot: what it leaves where the figure set off is meant to stay
        // there (a dash's afterimage, the dust its push-off kicked up).
        let rides = e.attached || e.inherit > 0.0;
        let on_figure = sprites.iter().any(|(_, s)| s.body.is_some());
        if effect.trails() && burst_only && !rides && !on_figure && effect.duration.is_finite() && e.life.most >= 0.5 * effect.duration {
            find(
                warn,
                "left-behind",
                Some(layer),
                "a burst that lives through a flight but stays where it was spawned: the shot flies on without it. What rides \
                 with the shot is `\"attached\": true` (and `\"held\": true`, so it goes as the shot strikes)."
                    .into(),
            );
        }

        // Its particles outliving the effect by far.
        if effect.duration.is_finite() && !e.held && e.life.most > 3.0 * effect.duration {
            find(
                warn,
                "past-duration",
                Some(layer),
                format!(
                    "its particles live up to {:.2} s in an effect of {:.2} s: the effect is kept alive, drawn and budgeted \
                     for all of it. Shorten `life`, or lengthen `duration` if the effect really lasts that long.",
                    e.life.most, effect.duration
                ),
            );
        }
        // Trails are ribbons: many of them are dear. Many coarse ones (a firework's tails, two or
        // three pieces each) are allowed while they leave a quarter of the ribbon budget to spare; many
        // fine ones are not.
        if let Some(trail) = &e.trail {
            let dearest = Quality::ALL
                .into_iter()
                .filter(|q| layer.at(*q))
                .map(|q| {
                    let (present, drawn) = layer.role.shares(q, 1.0);
                    let count = if drawn > 0.0 { alive(effect, layer, e) * present * (drawn / present) } else { 0.0 };
                    (q, count, count * (trail.segments + 1) as f32)
                })
                .find(|(q, count, points)| (*count > 40.0 && trail.segments > 4) || *points > Budget::of(*q).points as f32 * 0.75);
            if let Some((quality, count, points)) = dearest {
                find(
                    warn,
                    "trail-cost",
                    Some(layer),
                    format!(
                        "about {count:.0} particles each with a trail at `{}` ({points:.0} ribbon points; an effect may have \
                         {}): trails are for the few streamers that read, or many coarse ones (a firework's tails) that \
                         leave a quarter of that to spare, not for every spark. Split the emitter (a few \
                         with a `trail`, the rest without), lower `segments`, or draw the trailed ones only `at_least` a \
                         quality.",
                        quality.name(),
                        Budget::of(quality).points
                    ),
                );
            }
        }
    }

    // Additive ribbons over each other add up past their ramp.
    let ribbons: Vec<(&Layer, f32)> = effect
        .layers
        .iter()
        .filter_map(|l| match &l.what {
            What::Ribbon(r) if r.source != RibbonSource::Arc && r.material.look[2] < 0.25 && r.material.flags() & VfxMaterial::DISTORT == 0 => {
                Some((l, r.material.look[1] * r.color.rgb.iter().copied().fold(0.0, f32::max) * l.intensity))
            }
            _ => None,
        })
        .collect();
    for (i, (layer, _)) in ribbons.iter().enumerate() {
        let near = |other: &Layer| integra_math::vec::distance(layer.offset, other.offset) < 0.25 * effect.size.max(0.1);
        let stack: Vec<&(&Layer, f32)> = ribbons.iter().filter(|(other, _)| overlap(layer, other) && near(other)).collect();
        let summed: f32 = stack.iter().map(|(_, light)| light).sum();
        // Said once, at the first of the stack.
        let first = !ribbons[..i].iter().any(|(other, _)| overlap(layer, other) && near(other));
        if stack.len() >= 3 && summed > 2.5 && first {
            let names: Vec<&str> = stack.iter().map(|(l, _)| l.name.as_str()).collect();
            find(
                warn,
                "peach-ribbons",
                Some(layer),
                format!(
                    "{} additive ribbons over each other ({}), {summed:.1} times their ramps' light together: they add up \
                     past orange to peach and white. Tint them (`\"color\": [1, 0.6, 0.35]`), lower their materials' \
                     `intensity` (to about 2.5 together), and give the widest some `opacity` so it covers like a body of \
                     flame.",
                    stack.len(),
                    names.join(", ")
                ),
            );
        }
    }

    for (index, layer) in effect.layers.iter().enumerate() {
        // Fields that do nothing as the layer is.
        let ignored = ignored(library, effect, index, layer);
        if !ignored.is_empty() {
            let each: Vec<String> = ignored.iter().map(|(field, why)| format!("`{field}` ({why})")).collect();
            find(
                warn,
                "ignored-field",
                Some(layer),
                format!(
                    "it writes {} that {} nothing here: {}. Remove {}, or change the layer so that it is read.",
                    if each.len() == 1 { "a field" } else { "fields" },
                    if each.len() == 1 { "does" } else { "do" },
                    each.join("; "),
                    if each.len() == 1 { "it" } else { "them" },
                ),
            );
        }
        // Curves over a window that never ends, and nothing to run them over.
        let moving = moving(layer);
        if !layer.end.min(effect.duration).is_finite() && layer.period.is_none() && !moving.is_empty() {
            let named: Vec<String> = moving.iter().map(|name| format!("`{name}`")).collect();
            find(
                warn,
                "frozen-curve",
                Some(layer),
                format!(
                    "its window never ends (it has no `end` and the effect no `duration`), so its curves over the window ({}) \
                     are read at their first value and never move. Give the layer a `\"period\"` (the seconds its curves run \
                     over, again and again: write them to end where they begin), or write the value that is meant.",
                    named.join(", ")
                ),
            );
        }
        // A window that the effect's end cuts well short.
        if effect.duration.is_finite() && layer.end.is_finite() && layer.end > 1.5 * effect.duration {
            find(
                warn,
                "past-duration",
                Some(layer),
                format!(
                    "its window runs to {:.2} s in an effect of {:.2} s: it is cut off at the effect's end. Lengthen \
                     `duration`, or end the layer (or the `use` that brings it: its `end`) within it.",
                    layer.end, effect.duration
                ),
            );
        }
        let window = layer.end.min(effect.duration) - layer.start;
        // How long one stroke of an arc stands, and all of them together (one that plays as long as it
        // is kept strikes as often as it likes).
        let strokes = |r: &Ribbon| {
            let stroke = if r.speed > 0.0 { 1.0 / r.speed } else { f32::INFINITY };
            let all = if r.strikes > 0 { r.strikes as f32 * stroke } else { f32::INFINITY };
            (stroke, all.min(window * mean(&r.fade).clamp(0.0, 1.0)))
        };
        // A bolt that stands there.
        if let What::Ribbon(r) = &layer.what
            && r.source == RibbonSource::Arc
            && r.width.most() * layer.scale >= BOLT
            && r.to.map_or(r.length, |to| integra_math::vec::distance(to, layer.offset)) >= BOLT_LONG
        {
            let (stroke, struck) = strokes(r);
            let fault = if stroke.min(window) > STROKE {
                Some(format!("one stroke of it stands for {:.2} s", stroke.min(window)))
            } else if struck.is_finite() && struck > STRUCK {
                Some(format!("it strikes again and again for {struck:.2} s"))
            } else {
                None
            };
            if let Some(fault) = fault {
                find(
                    warn,
                    "held-bolt",
                    Some(layer),
                    format!(
                        "{fault}: a pillar of light, not lightning. A bolt is two to four strokes in about a third of a second, \
                         each another channel and gone in a few frames (`\"speed\": 12, \"strikes\": 3`, a window near 0.4 s); what is \
                         left after the last is its afterimage. What lingers belongs to what it struck: a scorch, sparks, smoke."
                    ),
                );
            }
        }
        // A front drawn with a compass, or a ball of glass.
        if let What::Mesh(m) = &layer.what
            && window.is_finite()
            // One that swells and sinks again and again breathes; a front goes out once.
            && layer.period.is_none()
            && matches!(m.shape, VfxShape::Band | VfxShape::Tube | VfxShape::Sphere | VfxShape::Dome)
            && (m.shape != VfxShape::Band || m.params[0].abs() >= 0.9)
            && m.params[3] < WHOLE
            && m.scale.most() > 1.5 * m.scale.at(0.0)
            // One that has its size at once and keeps it is a body, not a front.
            && m.scale.at(0.15) < 0.9 * m.scale.most()
            && m.scale.most() * layer.scale * m.dimensions[0].max(m.dimensions[2]) >= 0.4
        {
            let drawn = if matches!(m.shape, VfxShape::Sphere | VfxShape::Dome) { "a ball of glass" } else { "a circle drawn with a compass" };
            find(
                warn,
                "perfect-circle",
                Some(layer),
                format!(
                    "a whole, even `{}` thrown outward: {drawn}, not a blast's front. Break it (`\"broken\": 0.6`), have it gone \
                     within about 0.25 s, and let what it throws show how far it went: dust along the ground and a `distort` rather \
                     than a bright line.",
                    MESH_SHAPES.iter().find(|(_, shape, _)| *shape == m.shape).map_or("mesh", |(named, ..)| named.0)
                ),
            );
        }
        // Light that turns everything round it one colour.
        let light = match &layer.what {
            What::Light(l) => Some((l.color.rgb, l.intensity.most() * layer.intensity, l.radius.most(), window * mean(&l.intensity) / l.intensity.most().max(1e-6))),
            What::Ribbon(r) => r.light.map(|[intensity, radius]| (r.color.rgb, intensity * layer.intensity, radius, strokes(r).1 * flaring(r.speed))),
            _ => None,
        };
        if let Some((rgb, intensity, radius, held)) = light {
            let (most, least) = (rgb.iter().copied().fold(0.0, f32::max), rgb.iter().copied().fold(f32::MAX, f32::min));
            // How far off it is still as bright as the scene is: by the square of the distance.
            let reach = (intensity * most / FLOODED).max(0.0).sqrt().min(radius);
            if most > 0.0 && (most - least) / most >= 0.5 && reach > 4.0 * effect.size.max(1.0) && held > 0.25 {
                find(
                    warn,
                    "flood",
                    Some(layer),
                    format!(
                        "a strongly coloured light that turns the ground its colour {reach:.0} m out from an effect {:.1} m big, for \
                         {held:.2} s: a flood in which nothing else can be read. Its reach goes with the square root of its \
                         `intensity`: lower it to a quarter for half the reach, take its `color` towards white, or let it die in a few \
                         frames.",
                        effect.size
                    ),
                );
            }
        }
        // Debris that pops out of being, never lands, or is too small to be seen as a mesh.
        if let What::Debris(d) = &layer.what {
            if d.fade <= 0.0 {
                find(
                    warn,
                    "debris-pop",
                    Some(layer),
                    "its pieces vanish at once at the end of their lives: a rock popping out of the ground reads as a toy. Give \
                     them a `fade` (half a second or so) to `sink`, `shrink` or `dissolve` over."
                        .into(),
                );
            }
            if d.gravity[1] >= 0.0 {
                find(
                    warn,
                    "debris-floats",
                    Some(layer),
                    "its `gravity` never pulls it down: its pieces never land, bounce or come to rest. Leave `gravity` out (the \
                     Earth's) for anything thrown."
                        .into(),
                );
            }
            if d.size.most < 0.03 {
                find(
                    Severity::Note,
                    "debris-unseen",
                    Some(layer),
                    format!(
                        "its largest piece is {:.0} mm across: a mesh that small is a few pixels, all the cost of a shadowed \
                         mesh for what a `sprites` layer of `shard` or `spark` draws as well.",
                        d.size.most * 1000.0
                    ),
                );
            }
        }
        // A volume is drawn only at the finest qualities: something must stand in for it elsewhere.
        if matches!(layer.what, What::Volume(_)) && layer.role.highest() != Role::Cosmetic {
            let stood_in = effect.layers.iter().any(|other| other.without == Some(Without::Volumes) && overlap(layer, other));
            if !stood_in {
                find(
                    warn,
                    "volume-no-stand-in",
                    Some(layer),
                    "a volume is drawn only where the renderer marches volumes (the finest qualities): at `low` and `medium` \
                     nothing is drawn in its place. Put a sprite layer beside it over the same window marked \
                     `\"without\": \"volumes\"` (a few flipbook billows the volume's size), or make the volume `cosmetic` if \
                     the effect reads without it."
                        .into(),
                );
            }
        }
        // Fog is drawn only where the renderer has volumetric light: the same.
        if matches!(layer.what, What::Fog(_)) && layer.role.highest() != Role::Cosmetic {
            let stood_in = effect.layers.iter().any(|other| other.without == Some(Without::Fog) && overlap(layer, other));
            if !stood_in {
                find(
                    warn,
                    "fog-no-stand-in",
                    Some(layer),
                    "fog is drawn only where the renderer has volumetric light (the finest qualities): at `low` and `medium` \
                     nothing is drawn in its place. Put a sprite layer beside it over the same window marked \
                     `\"without\": \"fog\"` (a few soft, thin flipbook puffs the fog's size), or make the fog `cosmetic` if the \
                     effect reads without it."
                        .into(),
                );
            }
        }
    }

    for layer in &effect.layers {
        // A decal is drawn only where the renderer draws decals: something must stand in for it.
        if matches!(layer.what, What::Decal(_)) && layer.role.highest() != Role::Cosmetic {
            let stood_in = effect.layers.iter().any(|other| other.without == Some(Without::Decals) && overlap(layer, other));
            if !stood_in {
                find(
                    warn,
                    "decal-no-stand-in",
                    Some(layer),
                    "a decal is drawn only where the renderer draws decals (WebGPU): on WebGL2 nothing is drawn in its place. \
                     Put a layer beside it over the same window marked `\"without\": \"decals\"` (a `disc` mesh lying on the \
                     ground, the mark's size), or make the decal `cosmetic` if the effect reads without it."
                        .into(),
                );
            }
        }
        // A lit surface added to what is behind it: the scene's light on it reads as a glow.
        let material = match &layer.what {
            What::Ribbon(r) => Some(&r.material),
            What::Mesh(m) => Some(&m.material),
            _ => None,
        };
        if let Some(m) = material.filter(|m| m.light[0] >= 0.5 && m.look[2] < 0.25 && m.flags() & VfxMaterial::DISTORT == 0) {
            find(
                Severity::Note,
                "lit-additive",
                Some(layer),
                format!(
                    "its material is `lit` {:.2} with `opacity` {:.2}: the light it reflects is added to what is behind it, so \
                     a body (rock, ice, water, mud) reads as a lit glow, see-through. Give it `opacity` (0.6 to 1) so it hides \
                     what is behind it, unless it is meant to be a sheen.",
                    m.light[0], m.look[2]
                ),
            );
        }
    }

    // Simulated layers: their stand-ins, their events, their spawns (`crate::sim::lint`).
    crate::sim::lint(effect, &mut find);

    for param in effect.params.iter().filter(|p| !p.used) {
        find(
            warn,
            "unused-param",
            None,
            format!(
                "param `{}` is declared and never used: nothing in the file says `\"${}\"` or names it in an `\"=...\"`. A \
                 `use` setting it changes nothing. Use it or remove it.",
                param.name, param.name
            ),
        );
    }
    // An input no layer reads: a player handing it over changes nothing.
    let written = effect.flat["layers"].to_string();
    for input in &effect.inputs {
        let named = |text: &str| {
            text.match_indices(input.name.as_str()).any(|(at, _)| {
                let before = text[..at].chars().next_back();
                let after = text[at + input.name.len()..].chars().next();
                let apart = |c: Option<char>| !c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
                apart(after) && (before == Some('$') || apart(before))
            })
        };
        let read = match input.default {
            crate::inputs::Value::Color(_) => written.contains(&format!("${}", input.name)),
            // In a formula: an `"=..."` string naming it.
            crate::inputs::Value::Number(_) => written.split('"').filter(|s| s.starts_with('=')).any(named),
        };
        if !read {
            find(
                warn,
                "unused-input",
                None,
                format!(
                    "input `{}` is declared and no layer reads it: nothing says `\"${}\"` (a colour) or names it in an \
                     `\"=...\"` (a number). A player handing it over changes nothing. Use it or remove it.",
                    input.name, input.name
                ),
            );
        }
    }
    // Its visual target (`beats`, `low`): what `integra vfx preview` cannot measure, or proves
    // lost before drawing anything.
    let lights = |places: &[usize]| places.iter().all(|p| matches!(effect.layers[*p].what, What::Light(_)));
    let listed = |names: &[String]| names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
    for beat in &effect.beats {
        for (field, places, names) in [("lead", &beat.lead, &beat.lead_names), ("over", &beat.over, &beat.over_names)] {
            if !places.is_empty() && lights(places) && !names.is_empty() {
                find(
                    warn,
                    "target-lights",
                    None,
                    format!(
                        "beat `{}`: its `{field}` ({}) is lights alone. A light's glow on the ground is not the effect's body, and \
                         `preview` keeps every light on while it weighs a beat: name the glowing layers it lights (the flash, the \
                         fire) instead.",
                        beat.name,
                        listed(names)
                    ),
                );
            }
        }
        let (from, to) = effect.shows(&beat.lead);
        if to <= beat.start || from >= beat.end {
            find(
                warn,
                "beat-idle",
                None,
                format!(
                    "beat `{}`: nothing of its lead ({}) shows in its window ({:.2} to {:.2} s): it shows from {from:.2} to {to:.2} s \
                     (its layers' windows and what they throw living out its `life`), so it cannot dominate there. Move the \
                     beat's `start` and `end` to when the lead plays, or name what plays then.",
                    beat.name,
                    listed(&beat.lead_names),
                    beat.start,
                    beat.end.min(effect.duration)
                ),
            );
        }
    }
    for seen in &effect.low {
        if lights(&seen.layers) {
            find(
                warn,
                "target-lights",
                None,
                format!(
                    "`low` names `{}`, lights alone: a light's glow on the ground is not the effect's body, so `preview` cannot \
                     tell whether it is seen. Name the glowing layers it lights instead.",
                    seen.name
                ),
            );
            continue;
        }
        if !seen.layers.iter().any(|p| drawn_at_low(&effect.layers[*p])) {
            let why: Vec<String> = seen.layers.iter().map(|p| format!("`{}` {}", effect.layers[*p].name, left_out_at_low(&effect.layers[*p]))).collect();
            find(
                warn,
                "low-dropped",
                None,
                format!(
                    "`low` says `{}` must still be seen at `low`, and `low` draws nothing of it: {}. Give what must survive \
                     a `gameplay` or `identity` role, or a stand-in drawn at `low` (`\"without\": \"volumes\"`, `\"fog\"` or \
                     `\"decals\"`), and name that.",
                    seen.name,
                    why.join("; ")
                ),
            );
        }
    }
    found
}

/// Whether `low` draws anything of `layer`: its gates let it, its kind is drawn there (no volume,
/// fog or decal, no simulation; their stand-ins are), and its role keeps some of it.
fn drawn_at_low(layer: &Layer) -> bool {
    left_out_at_low(layer).is_empty()
}

/// Why `low` draws nothing of `layer` (empty: it draws some).
fn left_out_at_low(layer: &Layer) -> &'static str {
    if !layer.at(Quality::Low) {
        return "is gated above it (`at_least` or `below`)";
    }
    match &layer.what {
        What::Volume(_) => return "is a volume, which `low` never draws",
        What::Fog(_) => return "is fog, which `low` never draws",
        What::Decal(_) => return "is a decal, which `low` never draws",
        What::Sprites(e) if e.sim.is_some() && e.burst == 0 && e.rate <= 0.0 && e.per_metre <= 0.0 => {
            return "is spawned only by a simulation's events, and `low` simulates nothing";
        }
        _ => {}
    }
    let kept = match &layer.what {
        What::Sprites(_) | What::Debris(_) => layer.role.shares(Quality::Low, 1.0).1,
        _ => Quality::Low.keeps(layer.role.highest()),
    };
    if kept <= 0.0 { "is `cosmetic`, which `low` leaves out" } else { "" }
}
