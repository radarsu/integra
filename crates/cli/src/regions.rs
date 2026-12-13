//! Where things are in a rendered sheet: each view's cell, and inside it the body's regions (head,
//! face, torso, hands, feet, arms, legs, each side on its own) projected from the posed model
//! through that view's camera. A render writes them next to its PNG as `<name>.regions.json`, so
//! `integra image crop --region side/3/feet` cuts out what an author wants to look at without
//! guessing pixel coordinates, and `model turnaround --focus feet` frames a camera on them.
//!
//! Regions come from the rig, not from one game's names: every skinned vertex belongs to the body
//! part of its heaviest bone, and a bone's part is that of the canonical humanoid bone it binds to
//! ([`Rig::bind`]), else a guess from its name (`LeftHand`, `foot_r`, `Head`), else its parent's
//! (a jaw or a hair bone follows the head). Rects are the projected vertices' bounds, so they hug
//! the posed surface, hair and cloth included; they do not know about occlusion (a hand behind the
//! body still has its rect, where the hand would be).
//!
//! Framing lives here too: [`fit`] places a camera so a set of points fills the view, which is
//! how airborne and extended poses stay in frame.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use integra_model::anim::humanoid;
use integra_model::{Baked, Pose, Quat, Rig, Rigid, V3, Vertex};
use integra_render::Camera;
use serde::{Deserialize, Serialize};

/// A rectangle in pixels: left, top, width, height.
pub type Rect = [u32; 4];

/// The regions every sheet names, in this order (bit `i` of a vertex's mask is region `i`).
pub const REGIONS: [&str; 14] = [
    "body", "head", "face", "torso", "hands", "hand.l", "hand.r", "feet", "foot.l", "foot.r", "arm.l", "arm.r",
    "leg.l", "leg.r",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Head,
    Torso,
    Arm(Side),
    Hand(Side),
    Leg(Side),
    Foot(Side),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    L,
    R,
}

/// The part a canonical humanoid bone ([`humanoid::BONES`]) belongs to.
fn canonical_part(bone: usize) -> Part {
    use Side::*;
    match humanoid::BONES[bone] {
        "head" => Part::Head,
        "upper_arm.l" | "forearm.l" => Part::Arm(L),
        "upper_arm.r" | "forearm.r" => Part::Arm(R),
        "hand.l" | "thumb.l" | "fingers.l" => Part::Hand(L),
        "hand.r" | "thumb.r" | "fingers.r" => Part::Hand(R),
        "thigh.l" | "shin.l" => Part::Leg(L),
        "thigh.r" | "shin.r" => Part::Leg(R),
        "foot.l" | "toe.l" => Part::Foot(L),
        "foot.r" | "toe.r" => Part::Foot(R),
        _ => Part::Torso,
    }
}

/// A guess at a bone's part from common naming (`LeftHand`, `hand_r`, `mixamorig:LeftFoot`,
/// `Head`); `None` for names that say nothing (a jaw, hair, a prop).
fn named_part(name: &str) -> Option<Part> {
    let n = name.to_ascii_lowercase();
    let side = if n.contains("left") || [".l", "_l", "-l", " l"].iter().any(|s| n.ends_with(s)) || n.starts_with("l_") {
        Some(Side::L)
    } else if n.contains("right") || [".r", "_r", "-r", " r"].iter().any(|s| n.ends_with(s)) || n.starts_with("r_") {
        Some(Side::R)
    } else {
        None
    };
    let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
    if has(&["head", "skull"]) {
        return Some(Part::Head);
    }
    if has(&["spine", "chest", "hip", "pelvis", "neck", "torso", "clavicle", "shoulder"]) {
        return Some(Part::Torso);
    }
    let side = side?;
    if has(&["hand", "wrist", "finger", "thumb", "palm"]) {
        Some(Part::Hand(side))
    } else if has(&["foot", "toe", "ankle"]) {
        Some(Part::Foot(side))
    } else if has(&["arm", "elbow"]) {
        Some(Part::Arm(side))
    } else if has(&["thigh", "leg", "knee", "shin", "calf"]) {
        Some(Part::Leg(side))
    } else {
        None
    }
}

/// Region bits of a vertex in `part`.
fn part_mask(part: Option<Part>, face: bool) -> u16 {
    let bit = |name: &str| 1u16 << REGIONS.iter().position(|r| *r == name).expect("a region");
    let side = |s: Side, l: &str, r: &str| bit(if s == Side::L { l } else { r });
    bit("body")
        | match part {
            None => 0,
            Some(Part::Head) => bit("head") | if face { bit("face") } else { 0 },
            Some(Part::Torso) => bit("torso"),
            Some(Part::Arm(s)) => side(s, "arm.l", "arm.r"),
            Some(Part::Hand(s)) => bit("hands") | side(s, "hand.l", "hand.r") | side(s, "arm.l", "arm.r"),
            Some(Part::Leg(s)) => side(s, "leg.l", "leg.r"),
            Some(Part::Foot(s)) => bit("feet") | side(s, "foot.l", "foot.r") | side(s, "leg.l", "leg.r"),
        }
}

/// Which regions each of a model's vertices belongs to: a bit mask per vertex (bits as
/// [`REGIONS`]).
pub fn masks(baked: &Baked) -> Vec<u16> {
    let skeleton = &baked.skeleton;
    let rig = Rig::bind(skeleton);
    let mut parts: Vec<Option<Part>> = Vec::with_capacity(skeleton.bones.len());
    for (i, bone) in skeleton.bones.iter().enumerate() {
        let part = rig.canonical[i]
            .map(canonical_part)
            .or_else(|| named_part(&bone.name))
            .or_else(|| bone.parent.and_then(|p| parts[p]));
        parts.push(part);
    }
    // The face: the head's skin in front of the head joint (the model faces +Z), without hair.
    let head_joint = parts.iter().position(|p| *p == Some(Part::Head)).map(|i| skeleton.bones[i].at);
    baked
        .vertices
        .iter()
        .map(|v| {
            let part = dominant(v).and_then(|b| parts.get(b).copied().flatten());
            let face = part == Some(Part::Head)
                && v.material & integra_model::hair::HAIR == 0
                && head_joint.is_some_and(|h| v.position[2] > h.z);
            part_mask(part, face)
        })
        .collect()
}

fn dominant(v: &Vertex) -> Option<usize> {
    let (i, w) = v.weights.iter().enumerate().max_by_key(|(_, w)| **w)?;
    (*w > 0).then_some(v.joints[i] as usize)
}

/// Every vertex of `baked` posed in model space (linear blend skinning; cloth from its simulated
/// vertices where given, as the renderer draws it).
pub fn posed(baked: &Baked, pose: &Pose, cloth: Option<&[Vertex]>) -> Vec<V3> {
    let skin: Vec<Rigid> = pose
        .bone_transforms(&baked.skeleton)
        .iter()
        .zip(&baked.skeleton.bones)
        .map(|(t, bone)| t.then(&Rigid::new(Quat::IDENTITY, -bone.at)))
        .collect();
    let first = baked.cloth.as_ref().map_or(usize::MAX, |c| c.first_vertex as usize);
    baked
        .vertices
        .iter()
        .enumerate()
        .map(|(i, v)| {
            if let Some(c) = cloth.filter(|_| i >= first).and_then(|c| c.get(i - first)) {
                return V3::from(c.position);
            }
            let p = V3::from(v.position);
            let mut out = V3::ZERO;
            let mut total = 0.0;
            for (j, w) in v.joints.iter().zip(v.weights) {
                if let (w @ 1.., Some(t)) = (w, skin.get(*j as usize)) {
                    out += t.apply(p) * (w as f32 / 255.0);
                    total += w as f32 / 255.0;
                }
            }
            if total > 0.0 { out / total } else { p }
        })
        .collect()
}

/// A camera as the renderer sees it (same look-at and perspective), for projecting points to
/// pixels of a `width` × `height` image.
pub struct Lens {
    eye: V3,
    right: V3,
    up: V3,
    forward: V3,
    /// 1 / tan(fov_y / 2).
    focal: f32,
    aspect: f32,
    near: f32,
    width: f32,
    height: f32,
}

impl Lens {
    pub fn new(camera: &Camera, width: u32, height: u32) -> Lens {
        let eye = V3::from(camera.eye);
        let forward = (V3::from(camera.target) - eye).normalize();
        let reference = if forward.cross(V3::Y).length() < 1e-3 { V3::new(0.0, 0.0, -1.0) } else { V3::Y };
        let right = forward.cross(reference).normalize();
        Lens {
            eye,
            right,
            up: right.cross(forward),
            forward,
            focal: 1.0 / (camera.fov_y * 0.5).tan(),
            aspect: width as f32 / height as f32,
            near: camera.near,
            width: width as f32,
            height: height as f32,
        }
    }

    /// Normalised device coordinates (-1..1, +y up) of `p`; `None` behind the near plane.
    pub fn ndc(&self, p: V3) -> Option<[f32; 2]> {
        let d = p - self.eye;
        let depth = d.dot(self.forward);
        (depth > self.near)
            .then(|| [d.dot(self.right) / depth * self.focal / self.aspect, d.dot(self.up) / depth * self.focal])
    }

    /// Pixel coordinates of `p` (from the top-left corner).
    pub fn pixel(&self, p: V3) -> Option<[f32; 2]> {
        self.ndc(p).map(|[x, y]| [(x + 1.0) * 0.5 * self.width, (1.0 - y) * 0.5 * self.height])
    }
}

/// The pixel rect of each region in a cell at `cell` (sheet pixels), from the model's posed
/// vertices `points` (model space), placed by `place` and seen through `lens` (the cell's own
/// size). Regions with nothing in view are left out.
pub fn project(points: &[V3], masks: &[u16], place: &Rigid, lens: &Lens, cell: Rect) -> BTreeMap<String, Rect> {
    let mut bounds = [[f32::MAX, f32::MAX, f32::MIN, f32::MIN]; REGIONS.len()];
    for (p, mask) in points.iter().zip(masks) {
        let Some([x, y]) = lens.pixel(place.apply(*p)) else { continue };
        for (i, b) in bounds.iter_mut().enumerate() {
            if mask >> i & 1 == 1 {
                *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            }
        }
    }
    let [cx, cy, cw, ch] = cell;
    let mut out = BTreeMap::new();
    for (name, [x0, y0, x1, y1]) in REGIONS.iter().zip(bounds) {
        // A couple of pixels of margin: vertices are the surface's corners, not its silhouette.
        let clamp = |v: f32, size: u32| (v.round() as i64).clamp(0, size as i64) as u32;
        let (l, t) = (clamp(x0 - 2.0, cw), clamp(y0 - 2.0, ch));
        let (r, b) = (clamp(x1 + 2.0, cw), clamp(y1 + 2.0, ch));
        if x0 <= x1 && r > l && b > t {
            out.insert(name.to_string(), [cx + l, cy + t, r - l, b - t]);
        }
    }
    out
}

/// Where a turnaround camera stands: it looks at `focus` from `distance` along +Z (a touch above).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Framing {
    pub focus: V3,
    pub distance: f32,
}

impl Framing {
    pub fn camera(&self, fov_y: f32) -> Camera {
        let f = self.focus;
        Camera {
            eye: [f.x, f.y + self.distance * 0.04, f.z + self.distance],
            target: f.to_array(),
            fov_y,
            near: 0.05,
            far: 50.0,
            up: Camera::UP,
        }
    }
}

/// A framing that shows every one of `points` (world space) with `margin` (a fraction of the
/// frame) to spare on each side, at `fov_y` and `aspect` (width / height): centred on their
/// bounds, and as close as the most demanding point allows. Perspective is accounted for (a point
/// nearer the camera needs more room); half extents below `min_half` are widened to it, so a tiny
/// region does not fill the frame with a few texels.
pub fn fit(points: impl Iterator<Item = V3> + Clone, fov_y: f32, aspect: f32, margin: f32, min_half: f32) -> Framing {
    let (lo, hi) =
        points.clone().fold((V3::splat(f32::MAX), V3::splat(f32::MIN)), |(lo, hi), p| (lo.min(p), hi.max(p)));
    if lo.x > hi.x {
        return Framing { focus: V3::ZERO, distance: 1.0 };
    }
    let focus = (lo + hi) * 0.5;
    let tan_v = (fov_y * 0.5).tan() / (1.0 + 2.0 * margin);
    let tan_h = tan_v * aspect;
    let floor = (min_half / tan_v).max(min_half / tan_h);
    let distance = points.fold(floor, |d, p| {
        let o = p - focus;
        d.max(o.y.abs() / tan_v + o.z).max(o.x.abs() / tan_h + o.z)
    });
    Framing { focus, distance }
}

/// Whether every one of `points` lands inside `lens`'s view, `margin` (NDC) clear of the edge.
pub fn all_in_view(points: impl Iterator<Item = V3>, lens: &Lens, margin: f32) -> bool {
    let limit = 1.0 - margin;
    points.into_iter().all(|p| lens.ndc(p).is_some_and(|[x, y]| x.abs() <= limit && y.abs() <= limit))
}

/// The regions file of a sheet (`<name>.regions.json`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sheet {
    /// Format version.
    pub regions: u32,
    /// The PNG it describes.
    pub image: String,
    pub size: [u32; 2],
    pub cells: Vec<Cell>,
}

/// One view of one frame: where it is in the sheet, and its regions (sheet pixels).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cell {
    /// `front`, `three-quarter`, ...; in a contact sheet `side/3` (frame 3, from 0).
    pub name: String,
    pub view: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<f32>,
    /// The action shown, in an action overview (also usable as `side/<action>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    pub rect: Rect,
    /// The camera: eye, target, vertical field of view (radians).
    pub camera: CameraInfo,
    pub regions: BTreeMap<String, Rect>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraInfo {
    pub eye: [f32; 3],
    pub target: [f32; 3],
    pub fov_y: f32,
}

impl From<&Camera> for CameraInfo {
    fn from(c: &Camera) -> CameraInfo {
        let round = |v: [f32; 3]| v.map(|x| (x * 1000.0).round() / 1000.0);
        CameraInfo { eye: round(c.eye), target: round(c.target), fov_y: (c.fov_y * 1e4).round() / 1e4 }
    }
}

/// Where the regions file of `png` is.
pub fn sidecar(png: &Path) -> PathBuf {
    png.with_extension("regions.json")
}

impl Sheet {
    pub fn write(&self, png: &Path) -> Result<PathBuf, String> {
        let path = sidecar(png);
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(path)
    }

    pub fn read(path: &Path) -> Result<Sheet, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn cell(&self, name: &str) -> Option<&Cell> {
        self.cells.iter().find(|c| c.name == name).or_else(|| {
            let (view, action) = name.rsplit_once('/')?;
            self.cells.iter().find(|c| c.view == view && c.action.as_deref() == Some(action))
        })
    }

    /// The rect named `name`: a cell (`front`, `side/3`), a region in a cell (`front/face`,
    /// `side/3/feet`, `side/kick/hands`), or, on a one-cell sheet, a region alone (`feet`).
    pub fn find(&self, name: &str) -> Result<Rect, String> {
        if let Some(cell) = self.cell(name) {
            return Ok(cell.rect);
        }
        let (cell, region) = match name.rsplit_once('/') {
            Some((cell, region)) => (self.cell(cell), region),
            None => (self.cells.first().filter(|_| self.cells.len() == 1), name),
        };
        if let Some(rect) = cell.and_then(|c| c.regions.get(region)) {
            return Ok(*rect);
        }
        let cells: Vec<&str> = self.cells.iter().map(|c| c.name.as_str()).collect();
        Err(match cell {
            Some(c) => format!(
                "no region `{region}` in `{}` (it has {}; a region is left out when it is out of view)",
                c.name,
                c.regions.keys().cloned().collect::<Vec<_>>().join(", ")
            ),
            None => format!(
                "no cell `{name}` in {} (cells: {}; regions: CELL/REGION, REGION one of {})",
                self.image,
                cells.join(", "),
                REGIONS.join(", ")
            ),
        })
    }
}
