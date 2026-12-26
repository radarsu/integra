//! What gives a course its pace (`shape.course.stretches`, `mouths`): stretches a traveller goes
//! through one after another, each as wide, as walled and as watered as its kind, and the valley's
//! two mouths, by which the course goes on beyond the map (see [`crate::course`]).

use serde::{Deserialize, Serialize};

use super::CourseSpec;

/// One kind of stretch of a course. They are laid as a ring: a map starts at any of them and goes
/// round it either way, as far as its course is long, so the order they are written in is the pace
/// every road keeps (a narrows, and the view it opens on) and no two roads begin alike.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stretch {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// How long it is, metres along the map (a range; all of a road's are stretched or shortened
    /// alike so a whole number of them fills it).
    pub length: [f32; 2],
    /// How wide its floor is, from the course's narrowest (0) to its widest (1): a range.
    pub open: [f32; 2],
    /// How far the line sways to its side here, 0..1 of the room it has (the course's `sway` without
    /// it): a range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sway: Option<[f32; 2]>,
    /// What the width the walls rise over (`shape.edges.width`) is multiplied by here: under 1 they
    /// stand close and steep, over 1 they lie back.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub walls: f32,
    /// How often it is there at all, 0..1.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub chance: f32,
    /// What the river does here (`shape.river`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub river: Option<StretchRiver>,
    /// It is looked along from end to end: what grows may stand back from every line of sight along its
    /// path (needs `shape.path`; [`crate::view`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<StretchView>,
}

/// The view a stretch is ([`crate::view`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StretchView {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// How far its ground goes out beside the lines of sight along the path, metres.
    pub beside: f32,
    /// How far short of the stretch's two ends its ground ends, metres (negative: over into its
    /// neighbours).
    #[serde(default, skip_serializing_if = "zero")]
    pub short: f32,
    /// How much of its share of the course's heights (`profile`, `steps`) it takes, 0..1: at 0 it is level
    /// from end to end, seen along both up the course and down it, and what lies between climbs for it.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub level: f32,
}

/// The river through a stretch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StretchRiver {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// What its width is multiplied by.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub width: f32,
    /// What its distance from the course's line (`shape.river.offset`) is multiplied by: 2 or 3 and
    /// it leaves the road behind a rise of ground and comes back, the floor going round with it.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub away: f32,
    /// It parts round an island this wide at its widest, metres (a range), its two arms sharing
    /// its width.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub island: Option<[f32; 2]>,
    /// The river and the path change sides here, the path wading it at a ford ([`crate::river`]).
    #[serde(default, skip_serializing_if = "is_false")]
    pub crosses: bool,
}

/// The two ends of a course where its valley goes on beyond the map rather than running up against
/// its border: over the last `length` of the way (a share of it, 0..0.3) the floor draws in to
/// `width` metres and the line swings `swing` metres aside (a range), behind the shoulder of its
/// own wall, so whoever looks along the course from within sees the shoulder and not the border.
/// Give the map's two ends no border (`shape.edges.sides`) with it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mouths {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub length: f32,
    pub width: f32,
    pub swing: [f32; 2],
    /// What the width the walls rise over is multiplied by there ([`Stretch::walls`]).
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub walls: f32,
}

fn one() -> f32 {
    1.0
}

fn is_one(x: &f32) -> bool {
    *x == 1.0
}

fn zero(x: &f32) -> bool {
    *x == 0.0
}

fn is_false(x: &bool) -> bool {
    !*x
}

/// The most stretches a ring may hold.
const MOST: usize = 24;

/// Whether `course`'s stretches and mouths make sense; why not if they do not. `river`, `path`:
/// whether the recipe has them.
pub(super) fn check(course: &CourseSpec, river: bool, path: bool) -> Result<(), String> {
    let range = |what: String, r: [f32; 2], low: f32, high: f32| {
        if r[0].is_finite() && r[1].is_finite() && low <= r[0] && r[0] <= r[1] && r[1] <= high {
            Ok(())
        } else {
            Err(format!("{what} must be [low, high] within {low}..{high}, is {r:?}"))
        }
    };
    if course.stretches.len() > MOST {
        return Err(format!("shape.course.stretches: at most {MOST}"));
    }
    if !course.stretches.is_empty() && course.stretches.iter().all(|s| s.chance < 1.0) {
        return Err("shape.course.stretches: one of them at least is always there (`chance` 1)".into());
    }
    for (i, s) in course.stretches.iter().enumerate() {
        let what = |field: &str| format!("shape.course.stretches[{i}] (`{}`).{field}", s.name);
        range(what("length"), s.length, 10.0, 1000.0)?;
        range(what("open"), s.open, 0.0, 1.0)?;
        range(what("chance"), [s.chance; 2], 0.0, 1.0)?;
        range(what("walls"), [s.walls; 2], 0.1, 8.0)?;
        if let Some(sway) = s.sway {
            range(what("sway"), sway, 0.0, 1.0)?;
        }
        if let Some(r) = &s.river {
            if !river {
                return Err(format!("{} says what the river does: it needs `shape.river`", what("river")));
            }
            range(what("river.width"), [r.width; 2], 0.2, 8.0)?;
            range(what("river.away"), [r.away; 2], 0.0, 8.0)?;
            if let Some(island) = r.island {
                range(what("river.island"), island, 1.0, 60.0)?;
            }
            if r.crosses && !path {
                return Err(format!("{} is where the path fords it: it needs `shape.path`", what("river.crosses")));
            }
        }
        if let Some(v) = &s.view {
            if !path {
                return Err(format!("{} is what is seen along the path: it needs `shape.path`", what("view")));
            }
            range(what("view.beside"), [v.beside; 2], 0.0, 200.0)?;
            range(what("view.short"), [v.short; 2], -100.0, 100.0)?;
            range(what("view.level"), [v.level; 2], 0.0, 1.0)?;
        }
        if course.stretches[..i].iter().any(|o| o.name == s.name) {
            return Err(format!("two of shape.course.stretches are named `{}`", s.name));
        }
    }
    if let Some(m) = &course.mouths {
        range("shape.course.mouths.length".into(), [m.length; 2], 0.01, 0.3)?;
        range("shape.course.mouths.swing".into(), m.swing, 0.0, 400.0)?;
        range("shape.course.mouths.walls".into(), [m.walls; 2], 0.1, 8.0)?;
        range("shape.course.mouths.width".into(), [m.width; 2], 1.0, course.width[1].max(1.0))?;
    }
    Ok(())
}
