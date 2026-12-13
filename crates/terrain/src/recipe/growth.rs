//! How a scatter layer grows (`ScatterLayer::fall`, `niche`, `groves`, `edge`): where the land
//! would put it rather than wherever its zones allow (see [`crate::habitat`], [`crate::scatter`]).

use serde::{Deserialize, Serialize};

use super::{Band, ScatterLayer};

/// Where a layer's blocks come from (talus and stream beds, see [`crate::habitat`]): blocks fall
/// off ground at least `from` steep, roll on over ground steeper than `repose` and come to rest
/// beyond the foot, about two in three within `runout` metres over flat ground. A spot holds the
/// layer's full density where `full` metres of face shed onto it (fewer, fewer), or where a stream
/// bed draining `beds` m² lies within a few metres; `stray` of it anywhere else. `sort`: how far a
/// block ran picks its size (0: not at all; 1: the smallest at the foot, the largest farthest out).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fall {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    #[serde(default = "fall_from")]
    pub from: f32,
    #[serde(default = "fall_repose")]
    pub repose: f32,
    #[serde(default = "fall_runout")]
    pub runout: f32,
    #[serde(default = "fall_full")]
    pub full: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beds: Option<[f32; 2]>,
    #[serde(default)]
    pub stray: f32,
    #[serde(default)]
    pub sort: f32,
}

fn fall_from() -> f32 {
    1.0
}

fn fall_repose() -> f32 {
    0.7
}

fn fall_runout() -> f32 {
    20.0
}

fn fall_full() -> f32 {
    8.0
}

/// The niche a scatter layer grows in: each a [`Band`] of a value the land offers, the density
/// multiplied by how well each is met (bands not given ask nothing). `moisture` (0..1), `slope`
/// (rise/run), `height` (a share of the land's range: 0 its lowest ground, 1 its highest),
/// `above` (metres above the floor: the lowest ground within [`crate::habitat::FLOOR_REACH`]),
/// `shore` (signed distance to the waterline, metres), `drained` (m² drained by the stream bed
/// nearest within a few metres: washes, gullies, rivers).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Niche {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moisture: Option<Band>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slope: Option<Band>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<Band>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above: Option<Band>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shore: Option<Band>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drained: Option<Band>,
}

impl Niche {
    pub(crate) fn bands(&self) -> [(&'static str, Option<Band>); 6] {
        [
            ("moisture", self.moisture),
            ("slope", self.slope),
            ("height", self.height),
            ("above", self.above),
            ("shore", self.shore),
            ("drained", self.drained),
        ]
    }
}

/// Stands (a cluster process: seed parents and the young round them): parents on a grid
/// `spacing` metres square, jittered, one in a cell with the chance `chance`, each a stand of
/// lobes `radius` metres across (a range) whose density falls from full near its parent to none
/// at its edge; outside every stand, `open` of the density (lone trees). Layers naming the same
/// `group` share their stands (a look's layer and its far twin), given the same numbers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Groves {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub spacing: f32,
    #[serde(default = "groves_chance")]
    pub chance: f32,
    pub radius: [f32; 2],
    #[serde(default)]
    pub open: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

fn groves_chance() -> f32 {
    0.7
}

/// Thicker along the edges of earlier layers at least `tall` metres high (trees): `trees` is a
/// [`Band`] of the distance to the nearest such trunk; under `trees[0]` (beneath the crowns) the
/// layer is kept off, where the band holds it is up to `boost` times as thick, beyond it as
/// elsewhere.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub trees: Band,
    #[serde(default = "edge_boost")]
    pub boost: f32,
    #[serde(default = "edge_tall")]
    pub tall: f32,
}

fn edge_boost() -> f32 {
    3.0
}

fn edge_tall() -> f32 {
    4.0
}

/// Whether `layer`'s growth options make sense; why not if they do not.
pub(super) fn check(layer: &ScatterLayer) -> Result<(), String> {
    let what = |field: &str| format!("scatter `{}`.{field}", layer.name);
    let positive = |field: &str, x: f32| {
        if x.is_finite() && x > 0.0 { Ok(()) } else { Err(format!("{} must be positive, is {x}", what(field))) }
    };
    let fraction = |field: &str, x: f32| {
        if (0.0..=1.0).contains(&x) { Ok(()) } else { Err(format!("{} must be within 0..1, is {x}", what(field))) }
    };
    let ordered = |field: &str, r: [f32; 2]| {
        if r[0].is_finite() && r[1].is_finite() && r[0] <= r[1] {
            Ok(())
        } else {
            Err(format!("{} must be [low, high] with low <= high, is {r:?}", what(field)))
        }
    };
    let band = |field: &str, b: Band| {
        if b.iter().all(|v| v.is_finite()) && b[0] <= b[1] && b[1] <= b[2] && b[2] <= b[3] {
            Ok(())
        } else {
            Err(format!("{} must be [from, full, until, to] in order, is {b:?}", what(field)))
        }
    };
    if let Some(f) = &layer.fall {
        positive("fall.from", f.from)?;
        positive("fall.repose", f.repose)?;
        positive("fall.runout", f.runout)?;
        positive("fall.full", f.full)?;
        if let Some(b) = f.beds {
            ordered("fall.beds", b)?;
            positive("fall.beds[0]", b[0])?;
        }
        fraction("fall.stray", f.stray)?;
        fraction("fall.sort", f.sort)?;
    }
    if let Some(niche) = &layer.niche {
        for (name, b) in niche.bands() {
            if let Some(b) = b {
                band(&format!("niche.{name}"), b)?;
            }
        }
    }
    if let Some(g) = &layer.groves {
        positive("groves.spacing", g.spacing)?;
        ordered("groves.radius", g.radius)?;
        positive("groves.radius[0]", g.radius[0])?;
        fraction("groves.chance", g.chance)?;
        fraction("groves.open", g.open)?;
        if g.radius[1] > 4.0 * g.spacing {
            return Err(format!("{} must be at most 4 × groves.spacing", what("groves.radius")));
        }
    }
    if let Some(e) = &layer.edge {
        band("edge.trees", e.trees)?;
        if !(e.boost.is_finite() && e.boost >= 1.0) {
            return Err(format!("{} must be at least 1, is {}", what("edge.boost"), e.boost));
        }
        positive("edge.tall", e.tall)?;
        if e.trees[3] > 64.0 {
            return Err(format!("{} reaches at most 64 m", what("edge.trees")));
        }
    }
    if !(layer.settled.is_finite() && layer.settled >= 0.0) {
        return Err(format!("{} must be metres >= 0, is {}", what("settled"), layer.settled));
    }
    Ok(())
}
