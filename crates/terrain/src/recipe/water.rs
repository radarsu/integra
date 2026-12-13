//! A recipe's water and the ground's wetness (`Recipe::water`, `Recipe::moisture`).

use serde::{Deserialize, Serialize};

use super::{NoiseAmount, Ramp, Reach};

/// Where water stands: every hollow fills up to where it spills, then hollows too small to keep
/// water dry out, and a hollow covering more than `max_fraction` of the map settles lower, the
/// way a closed basin evaporates below its rim.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Water {
    #[serde(skip_serializing)]
    pub note: Option<String>,
    /// Smallest lake surface, m².
    pub min_area: f32,
    /// Smallest lake depth, metres.
    pub min_depth: f32,
    /// Largest share of the map one lake may cover, 0..1.
    pub max_fraction: f32,
    /// A sea's level, metres: all ground below it that reaches the map's edge under it is one
    /// more lake at this level, the sea beyond the map (a backdrop's open water).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sea: Option<f32>,
    /// Shallow and deep water colours, `#rrggbb` (drawing only: not part of the fingerprint).
    #[serde(skip_serializing)]
    pub colors: [String; 2],
}

impl Default for Water {
    fn default() -> Self {
        Water {
            note: None,
            min_area: 40.0,
            min_depth: 0.5,
            max_fraction: 0.15,
            sea: None,
            colors: ["#5f9bb0".into(), "#1d4258".into()],
        }
    }
}

/// How wet the ground is, 0..1: from water flowing through, closeness to lakes, height, slope
/// and noise. Zones and scatter read it (forests where it is wet, meadows where it is dry).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Moisture {
    #[serde(skip_serializing)]
    pub note: Option<String>,
    pub base: f32,
    /// Catchment: `weight · min(1, √(area drained / reach))`, reach in m².
    pub flow: Reach,
    /// Lakes: `weight · (1 - distance / reach)` on land, reach in metres.
    pub water: Reach,
    pub noise: NoiseAmount,
    /// Drier higher up: `-amount · smoothstep(from, to, height)`.
    pub altitude: Ramp,
    /// Drier on steep ground: `-amount · smoothstep(from, to, slope)`.
    pub slope: Ramp,
    /// Box-blur passes over the result.
    pub smooth: u32,
}

impl Default for Moisture {
    fn default() -> Self {
        Moisture {
            note: None,
            base: 0.35,
            flow: Reach { weight: 0.3, reach: 3000.0 },
            water: Reach { weight: 0.4, reach: 25.0 },
            noise: NoiseAmount { scale: 80.0, amount: 0.3 },
            altitude: Ramp { from: 0.0, to: 0.0, amount: 0.0 },
            slope: Ramp { from: 0.5, to: 1.2, amount: 0.2 },
            smooth: 2,
        }
    }
}
