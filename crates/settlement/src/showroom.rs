//! A town's buildings each built alone: every archetype of a recipe on flat ground, on its
//! smallest footprint (its `width` and `depth` ranges' first), facing the viewer, the way the
//! town builds it, measured and drawn as floor plans. How a building's shape and size is judged
//! after an edit to its archetype without planning a town.
//!
//! The showroom's recipe is the town's own with only its buildings left in it: its archetypes,
//! materials, fittings, language, kinds of road, grading, painting and set dressing (each rule
//! kept to no district), and nothing it would plan round them (no routes, exits, structure,
//! growth, loops, districts, resources, furnishings or composition), every archetype a landmark
//! on a spot of its own in rows of [`ROW`], [`GAP`] metres apart. Every field of a recipe is
//! named here, so a recipe that gains one does not build until the showroom says what to do with
//! it. Archetypes built across a road (`FormTraits::spans_road`: a gate) are left out.
//!
//! Each is measured ([`Entry`]: its storeys inside their walls, its stairs, doors, windows and
//! height) and judged by the caller's `check` (a game's brief for a home); one that may be raised
//! is measured and judged again as its raised form ([`Form::Raised`]). [`Showroom::svg`] draws
//! every storey of each cut [`CUT`] over its floor, its largest garden behind its ground storey.

use integra_kernel::math::Aabb;
use integra_terrain::Land;
use serde_json::{Value, json};

use crate::recipe::{Archetype, Composition, Core, Landmark, Recipe};
use crate::{Dressed, Form, Planned, Purpose, Role, Settlement, Shape, Storey, Style, What};

/// Metres of open ground between the buildings laid out on the showroom's ground.
pub const GAP: f32 = 14.0;
/// How many buildings stand in a row.
pub const ROW: usize = 5;
/// How high over each storey's floor its plan is cut, metres.
pub const CUT: f32 = 1.5;
/// Pixels to a metre in a plan.
const PX: f32 = 12.0;

/// One storey of a building, measured inside its walls.
#[derive(Clone, Debug, PartialEq)]
pub struct Floor {
    /// Across (along the street) and deep, metres.
    pub inside: [f32; 2],
    pub area: f32,
    /// From its floor to the top of its walls, metres.
    pub ceiling: f32,
    /// The share of its floor kept open for whoever lives there (`Storey::open`).
    pub open: f32,
}

/// Storey `s` measured, its building facing `facing`.
pub fn floor(s: &Storey, facing: u8) -> Floor {
    let r = s.room;
    let (sx, sz) = (r.max.x - r.min.x, r.max.z - r.min.z);
    let inside = if facing & 1 == 0 { [sx, sz] } else { [sz, sx] };
    let open = s.open.map_or(0.0, |o| (o.max.x - o.min.x) * (o.max.z - o.min.z) / (sx * sz).max(1e-3));
    Floor { inside, area: sx * sz, ceiling: r.max.y - r.min.y, open }
}

/// One archetype of the showroom, as built, with what the caller's check says of it (`V`).
#[derive(Clone, Debug)]
pub struct Entry<V> {
    pub archetype: String,
    pub purpose: Purpose,
    /// Its form, in the style's words (`house` when the archetype names none).
    pub form: String,
    /// The footprint it was built on: across and deep, metres.
    pub size: [f32; 2],
    /// Its building in the showroom's town (none: nothing was built).
    pub building: Option<u32>,
    pub storeys: Vec<Floor>,
    pub stairs: usize,
    pub doors: usize,
    pub windows: usize,
    /// From its floor to its highest point, metres.
    pub height: f32,
    /// What the check says of it, if it judges it.
    pub verdict: Option<V>,
    /// Its raised form, measured and judged, if it may be raised.
    pub raised: Option<Box<Entry<V>>>,
}

impl<V> Entry<V> {
    /// Its measures as JSON, rounded to centimetres: its storeys (inside, area, ceiling, the
    /// share kept open), stairs, doors, windows and height.
    pub fn measures(&self) -> Value {
        json!({
            "storeys": self.storeys.iter().map(|f| json!({
                "inside": [round(f.inside[0]), round(f.inside[1])],
                "area": round(f.area),
                "ceiling": round(f.ceiling),
                "open": round(f.open),
            })).collect::<Vec<_>>(),
            "stairs": self.stairs,
            "doors": self.doors,
            "windows": self.windows,
            "height": round(self.height),
        })
    }
}

/// `v` to the centimetre.
fn round(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

/// A recipe's buildings, each built alone (see the module docs).
pub struct Showroom<V> {
    pub planned: Planned,
    pub entries: Vec<Entry<V>>,
}

impl<V> Showroom<V> {
    /// Every archetype of `recipe` (those `only` names, if any) but those built across a road,
    /// each built alone in `style` and measured; `check` judges each built one (and its raised
    /// form) in the showroom's town, or passes it over (`None`).
    pub fn build(
        recipe: &Recipe,
        style: &dyn Style,
        only: &[String],
        check: impl Fn(&Settlement, u32, &Archetype) -> Option<V>,
    ) -> Result<Showroom<V>, String> {
        style.check(recipe)?;
        for name in only {
            recipe.archetype(name).ok_or_else(|| format!("`{}` has no archetype `{name}`", recipe.name))?;
        }
        let chosen: Vec<&Archetype> = recipe
            .archetypes
            .iter()
            .filter(|a| only.is_empty() || only.contains(&a.name))
            .filter(|a| !style.form(a.form.as_deref()).spans_road)
            .collect();
        let cell = chosen.iter().map(|a| a.width[0].max(a.depth[0])).fold(0.0f32, f32::max) + GAP;
        let rows = chosen.len().div_ceil(ROW).max(1);
        let size = (ROW as f32 * cell).max(rows as f32 * cell) + 2.0 * cell;
        let at = |k: usize| {
            [
                ((k % ROW) as f32 - (ROW as f32 - 1.0) * 0.5) * cell,
                (k / ROW) as f32 * cell - (rows as f32 - 1.0) * 0.5 * cell,
            ]
        };
        let landmarks = chosen
            .iter()
            .enumerate()
            .map(|(k, a)| {
                let spot = json!({ "name": a.name, "archetype": a.name, "at": "spot",
                                   "spots": [{ "at": at(k), "facing": 0, "size": [a.width[0], a.depth[0]] }] });
                serde_json::from_value::<Landmark>(spot).map_err(|e| e.to_string())
            })
            .collect::<Result<Vec<_>, String>>()?;
        let alone = buildings_alone(recipe, landmarks, size).map_err(|e| format!("`{}`'s showroom: {e}", recipe.name))?;
        let land = Land::shape(&ground(recipe, size + 64.0)?, 1);
        let core = [0.0, -(rows as f32 * 0.5 + 0.5) * cell];
        let planned = Settlement::plan(&land, &alone, style, 1, Some(core))?;
        let entries = chosen
            .iter()
            .map(|a| {
                let town = &planned.town;
                let index = town.recipe.archetype(&a.name).expect("its own archetype") as u16;
                let building = town.buildings.iter().position(|b| b.what == What::Archetype(index)).map(|b| b as u32);
                let mut e = measure(town, building, a, &check);
                let raised = building.and_then(|b| town.form_of(b, Form::Raised));
                e.raised = raised.map(|r| Box::new(measure(town, Some(r), a, &check)));
                e
            })
            .collect();
        Ok(Showroom { planned, entries })
    }

    /// The showroom as floor plans (an SVG sheet), `heading` over them: each building in a row of
    /// its own (its raised form, if it has one, in the row under it), a plan of each of its
    /// storeys cut [`CUT`] over its floor, its door at the bottom, its largest garden behind its
    /// ground storey; `label` says what follows each building's numbers (its verdict). Walls dark,
    /// posts and beams brown, furniture tan (outlined where it is open, a table or a shelf), what
    /// lies on the floor pale, stairs grey, doors red, the floor kept open green.
    pub fn svg(&self, style: &dyn Style, heading: &str, label: impl Fn(&Entry<V>) -> String) -> String {
        let town = &self.planned.town;
        let dressed = {
            let built: Vec<u32> = self
                .entries
                .iter()
                .flat_map(|e| [e.building, e.raised.as_ref().and_then(|r| r.building)])
                .flatten()
                .collect();
            town.dress(style, &self.planned.land, &built)
        };
        let mut body = String::new();
        let mut y = 20.0f32;
        let mut width = 0.0f32;
        for e in &self.entries {
            let label = if e.building.is_none() { "not built".to_string() } else { label(e) };
            let title = format!("{} ({}, {})", e.archetype, format!("{:?}", e.purpose).to_lowercase(), e.form);
            plans(town, &dressed, e, &title, &label, &mut body, &mut y, &mut width);
            if let Some(r) = &e.raised {
                plans(town, &dressed, r, &format!("{} raised", e.archetype), "", &mut body, &mut y, &mut width);
            }
        }
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{:.0}\" height=\"{:.0}\" font-family=\"sans-serif\">\n\
             <style>.t{{font-size:14px;font-weight:bold}}.s{{font-size:12px}}.ground{{fill:#f4efe4}}\
             .room{{fill:#fffaf0;stroke:#5577aa;stroke-dasharray:4 3}}.open{{fill:#4caf50;fill-opacity:0.22;stroke:#2e7d32}}\
             .soft{{fill:#d9c7a0;fill-opacity:0.6}}.wall{{fill:#3b3530}}.post{{fill:#6b4e32}}.fixture{{fill:#a07850}}\
             .lattice{{fill:#c8a878;fill-opacity:0.4;stroke:#7a5a38}}.rail{{fill:#888}}.stair{{fill:#9e9e9e;stroke:#555}}\
             .door{{fill:#c0392b}}.deck{{fill:none;stroke:#8a6a40;stroke-dasharray:3 2}}</style>\n<text x=\"20\" y=\"14\" class=\"s\">{heading}</text>\n{body}</svg>\n",
            width.max(800.0),
            y + 10.0,
        )
    }
}

/// `recipe` with only its buildings left in it, `landmarks` standing them, on ground `extent`
/// across (see the module docs). Every field is named: one a recipe gains is decided here.
fn buildings_alone(recipe: &Recipe, landmarks: Vec<Landmark>, extent: f32) -> Result<Recipe, String> {
    let Recipe {
        name,
        note,
        core: _,
        extent: _,
        planning,
        roads,
        routes: _,
        exits: _,
        structure: _,
        growth: _,
        loops: _,
        prune,
        grading,
        paint,
        districts: _,
        archetypes,
        resources: _,
        landmarks: _,
        furnish: _,
        fittings,
        composition: _,
        language,
        kits,
        materials,
        weathering,
        mut dressing,
    } = recipe.clone();
    // Its set dressing as it is, but for what names the parts of town left out.
    for rule in &mut dressing.rules {
        rule.districts.clear();
    }
    let alone = Recipe {
        name,
        note,
        core: serde_json::from_value::<Core>(json!({ "plaza": 3.0, "keep": 3.0 })).map_err(|e| e.to_string())?,
        extent,
        planning,
        roads,
        routes: Vec::new(),
        exits: None,
        structure: None,
        growth: Vec::new(),
        loops: None,
        prune,
        grading,
        paint,
        districts: Vec::new(),
        archetypes,
        resources: Vec::new(),
        landmarks,
        furnish: Vec::new(),
        fittings,
        composition: Composition::default(),
        language,
        kits,
        materials,
        weathering,
        dressing,
    };
    alone.validate()?;
    Ok(alone)
}

/// Flat ground `size` metres square for `recipe`'s showroom: open ground, and each zone the
/// recipe paints (its roads, plaza and yards), painted.
fn ground(recipe: &Recipe, size: f32) -> Result<integra_terrain::Recipe, String> {
    let mut zones = vec![json!({ "name": "ground", "colors": ["#6a8f4a"] })];
    let mut painted: Vec<&str> = Vec::new();
    for zone in [&recipe.paint.road, &recipe.paint.plaza, &recipe.paint.yard].into_iter().flatten() {
        if !painted.contains(&zone.as_str()) {
            painted.push(zone);
            zones.push(json!({ "name": zone, "painted": true, "colors": ["#a08860"] }));
        }
    }
    integra_terrain::Recipe::from_value(json!({
        "name": "showroom ground",
        "size": [size, size],
        "shape": { "base": 3, "layers": [] },
        "zones": { "rules": zones }
    }))
}

/// Archetype `a`'s building in `town`, measured, and judged by `check` if it was built.
fn measure<V>(
    town: &Settlement,
    building: Option<u32>,
    a: &Archetype,
    check: &impl Fn(&Settlement, u32, &Archetype) -> Option<V>,
) -> Entry<V> {
    let mut e = Entry {
        archetype: a.name.clone(),
        purpose: a.purpose,
        form: a.form.clone().unwrap_or_else(|| "house".into()),
        size: [a.width[0], a.depth[0]],
        building,
        storeys: Vec::new(),
        stairs: 0,
        doors: 0,
        windows: 0,
        height: 0.0,
        verdict: None,
        raised: None,
    };
    let Some(b) = building else { return e };
    let bld = &town.buildings[b as usize];
    e.storeys = bld.storeys(town).iter().map(|s| floor(s, bld.facing)).collect();
    e.stairs = bld.stairs.len();
    e.doors = bld.doors.len();
    e.windows = bld.windows.len();
    e.height = bld.bounds.max.y - bld.origin[1];
    e.verdict = check(town, b, a);
    e
}

/// The row of plans of entry `e` of the showroom's `town` (titled `title`, `label` after its
/// numbers) into `body` at `y`, which it moves down past it; `width` grows to take it.
#[allow(clippy::too_many_arguments)]
fn plans<V>(
    town: &Settlement,
    dressed: &Dressed,
    e: &Entry<V>,
    title: &str,
    label: &str,
    body: &mut String,
    y: &mut f32,
    width: &mut f32,
) {
    *body += &format!(
        "<text x=\"20\" y=\"{:.0}\" class=\"t\">{title} {} x {} m, {} storey(s), {} stair(s), {} door(s), {:.1} m tall {label}</text>\n",
        *y + 14.0,
        e.size[0],
        e.size[1],
        e.storeys.len(),
        e.stairs,
        e.doors,
        e.height,
    );
    *y += 24.0;
    let Some(b) = e.building else { return };
    let bld = &town.buildings[b as usize];
    // Its largest garden (the base building's, for a raised form), drawn behind its ground storey.
    let base = bld.held.map_or(b, |h| h.of);
    let garden = town.forms_of(base).filter(|(f, _)| matches!(f, Form::Garden(_))).map(|(_, g)| g).last();
    let mut bb = bld.bounds;
    if let Some(g) = garden {
        let gb = town.buildings[g as usize].bounds;
        bb = Aabb { min: bb.min.min(gb.min), max: bb.max.max(gb.max) };
    }
    let (w, d) = ((bb.max.x - bb.min.x) * PX, (bb.max.z - bb.min.z) * PX);
    let mut x = 20.0f32;
    let storeys: Vec<(u32, &Storey)> = bld.storeys.clone().zip(bld.storeys(town)).collect();
    for (k, (index, s)) in storeys.iter().enumerate() {
        let f = &e.storeys[k];
        let cut = s.floor + CUT;
        let (top, left) = (*y, x);
        let px = |wx: f32| left + (wx - bb.min.x) * PX;
        let pz = |wz: f32| top + (wz - bb.min.z) * PX;
        let rect = |lo: [f32; 2], hi: [f32; 2], style: &str| {
            format!(
                "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" {style}/>\n",
                px(lo[0]),
                pz(lo[1]),
                ((hi[0] - lo[0]) * PX).max(0.5),
                ((hi[1] - lo[1]) * PX).max(0.5)
            )
        };
        *body += &format!("<rect x=\"{x:.1}\" y=\"{top:.1}\" width=\"{w:.1}\" height=\"{d:.1}\" class=\"ground\"/>\n");
        let r = s.room;
        *body += &rect([r.min.x, r.min.z], [r.max.x, r.max.z], "class=\"room\"");
        if let Some(op) = s.open {
            *body += &rect([op.min.x, op.min.z], [op.max.x, op.max.z], "class=\"open\"");
        }
        for decor in dressed.decor.iter().filter(|q| bld.pieces.contains(&q.piece)) {
            if let Shape::Box { min, max } = decor.shape
                && min[1] >= s.floor - 0.05
                && max[1] <= s.floor + 1.2
            {
                *body += &rect([min[0], min[2]], [max[0], max[2]], "class=\"soft\"");
            }
        }
        let garden_pieces = garden.filter(|_| k == 0).map_or(&[][..], |g| town.buildings[g as usize].pieces(town));
        for p in bld.pieces(town).iter().chain(garden_pieces) {
            let h = p.hull.bounds;
            if p.role == Role::Deck && p.building != b {
                // The garden's deck, outlined.
                *body += &rect([h.min.x, h.min.z], [h.max.x, h.max.z], "class=\"deck\"");
                continue;
            }
            if h.min.y > cut || h.max.y < s.floor + 0.05 || h.min.y < s.floor - 0.5 && h.max.y < cut {
                continue;
            }
            let class = match p.role {
                Role::Wall | Role::Enclosure | Role::Retaining => "wall",
                Role::Post | Role::Beam => "post",
                Role::Fixture if p.hidden => "lattice",
                Role::Fixture => "fixture",
                Role::Rail => "rail",
                Role::Plinth | Role::Floor | Role::Deck | Role::Roof => continue,
            };
            *body += &rect([h.min.x, h.min.z], [h.max.x, h.max.z], &format!("class=\"{class}\""));
        }
        for st in town.stairs.iter().filter(|st| st.from == *index) {
            let h = town.pieces[st.piece as usize].hull.bounds;
            *body += &rect([h.min.x, h.min.z], [h.max.x, h.max.z], "class=\"stair\"");
        }
        for door in town.doors.iter().filter(|dr| dr.storey == *index) {
            let h = door.opening;
            *body += &rect([h.min.x, h.min.z], [h.max.x, h.max.z], "class=\"door\"");
        }
        *body += &format!(
            "<text x=\"{x:.0}\" y=\"{:.0}\" class=\"s\">storey {}: {:.1} x {:.1} m, {:.0} m2, ceiling {:.1} m{}</text>\n",
            top + d + 14.0,
            k + 1,
            f.inside[0],
            f.inside[1],
            f.area,
            f.ceiling,
            if f.open > 0.0 { format!(", {:.0}% kept open", f.open * 100.0) } else { String::new() }
        );
        x += w + 30.0;
    }
    *width = width.max(x);
    *y += d + 34.0;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Blocks;
    use crate::tests::town_json;

    #[test]
    fn every_archetype_is_built_alone_measured_and_judged() {
        let recipe = Recipe::from_value(town_json()).unwrap();
        let judged = |town: &Settlement, b: u32, a: &Archetype| Some((a.name.clone(), town.buildings[b as usize].floors));
        let room = Showroom::build(&recipe, &Blocks, &[], judged).unwrap();
        assert_eq!(room.entries.len(), recipe.archetypes.len(), "Blocks builds nothing across a road");
        for (e, a) in room.entries.iter().zip(&recipe.archetypes) {
            let b = e.building.unwrap_or_else(|| panic!("`{}` is built", a.name));
            let building = &room.planned.town.buildings[b as usize];
            assert_eq!(building.what, What::Archetype(recipe.archetype(&a.name).unwrap() as u16));
            assert_eq!(e.size, [a.width[0], a.depth[0]], "on its smallest footprint");
            assert_eq!((e.storeys.len(), e.doors), (building.storeys.len(), building.doors.len()));
            assert!(!e.storeys.is_empty() && e.storeys.iter().all(|f| f.area > 0.0) && e.height > 0.0);
            assert_eq!(e.verdict, Some((a.name.clone(), building.floors)), "judged by the check");
            assert!(e.raised.is_none(), "the test town raises nothing");
        }
        let town = &room.planned.town;
        assert!(
            town.buildings.len() == recipe.archetypes.len()
                && town.buildings.iter().all(|b| matches!(b.what, What::Archetype(_))),
            "nothing planned round them: no furnishings, enclosures or bridges"
        );
        assert!(town.resources.is_empty() && town.exits.is_empty() && town.boundary.is_none());

        let only = Showroom::build(&recipe, &Blocks, &["shop".to_string()], |_, _, _| None::<()>).unwrap();
        assert_eq!(only.entries.iter().map(|e| e.archetype.as_str()).collect::<Vec<_>>(), ["shop"]);
        assert!(Showroom::build(&recipe, &Blocks, &["mill".to_string()], |_, _, _| None::<()>).is_err());

        let svg = room.svg(&Blocks, "the test town", |e| format!("judged {}", e.archetype));
        assert!(svg.starts_with("<svg") && svg.contains(">the test town<") && svg.contains("judged house"));
        let measures = room.entries[0].measures();
        assert_eq!(measures["storeys"].as_array().map(Vec::len), Some(room.entries[0].storeys.len()));
    }
}
