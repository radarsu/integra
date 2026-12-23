//! `integra terrain --settlement`: plan a town (integra-settlement) on a generated map, report on
//! it, draw its plan from above and hand its boxes and meshes to the 3D view. Its buildings are
//! plain blocks ([`Blocks`]): the plan is the recipe's, the look a game's own style.

use std::path::Path;
use std::time::Instant;

use integra_render::{Built, BuiltVertex, Decal, DecalKind, Instance, Renderer, WeatheringId};
use integra_settlement::{AnchorKind, Blocks, Foundation, Settlement, Way, What, draw};
use integra_terrain::{Land, Props, Terrain, preview};
use serde_json::{Value, json};

use crate::model::write_png;
use crate::terrain::Generated;

/// Plan the town of the recipe at `path` on `generated`'s land: the land becomes the graded one
/// and the props are scattered again off what the town built. Stage timings join the map's.
pub(crate) fn plan(generated: &mut Generated, path: &Path, core: Option<[f32; 2]>) -> Result<Settlement, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let recipe = integra_settlement::Recipe::from_json(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let land = &generated.terrain.land;
    let start = Instant::now();
    let mut last = start;
    let mut timings = Vec::new();
    let planned = Settlement::plan_with(land, &recipe, &Blocks, land.seed, core, &mut |stage| {
        let now = Instant::now();
        timings.push((stage, (now - last).as_secs_f64() * 1000.0));
        last = now;
    })
    .map_err(|e| format!("{}: {e}", path.display()))?;
    let props = planned.land.scatter_avoiding(&planned.town.clearings(), &planned.town.built);
    timings.push(("rescatter", last.elapsed().as_secs_f64() * 1000.0));
    timings.push(("settlement", start.elapsed().as_secs_f64() * 1000.0));
    for (stage, ms) in timings {
        let name: &'static str = Box::leak(format!("settlement.{stage}").into_boxed_str());
        generated.timings.push((name, ms));
    }
    generated.terrain = Terrain { land: planned.land, props };
    Ok(planned.town)
}

/// Each material's weathering as `renderer` names it, in material order.
fn weatherings(looks: &[draw::Look], renderer: &mut Renderer) -> Vec<WeatheringId> {
    looks.iter().map(|l| renderer.weathering(&l.weathering)).collect()
}

/// The town's boxes as the renderer draws them, in their materials' looks and weathering (as
/// the game draws them).
pub(crate) fn instances(town: &Settlement, land: &Land, renderer: &mut Renderer) -> Vec<Instance> {
    let looks = draw::looks(town);
    let ids = weatherings(&looks, renderer);
    let planned: Vec<u32> = (0..town.buildings.len() as u32).filter(|&b| town.planned(b)).collect();
    draw::boxes(town, &town.dress(&Blocks, land, &planned), &|p| town.planned(town.pieces[p as usize].building))
        .into_iter()
        .map(|b| {
            let look = &looks[b.material as usize];
            let center = [0, 1, 2].map(|k| (b.min[k] + b.max[k]) * 0.5);
            let half = [0, 1, 2].map(|k| ((b.max[k] - b.min[k]) * 0.5).max(0.005));
            Instance::new(center, half, look.color.map(|c| c * b.shade))
                .with_roughness(look.roughness)
                .with_emissive(look.emissive)
                .with_pattern(look.pattern, look.scale)
                .with_wear(0.0)
                .with_weathering(ids[b.material as usize], b.seed, b.ground)
        })
        .collect()
}

/// The town's other shapes (roofs, round walls, beams), one mesh per 48 m chunk.
pub(crate) fn meshes(town: &Settlement, land: &Land, renderer: &mut Renderer) -> Vec<(Vec<BuiltVertex>, Vec<u32>)> {
    let looks = draw::looks(town);
    let ids = weatherings(&looks, renderer);
    draw::chunks(town, 48.0, false)
        .into_iter()
        .map(|(_, buildings)| {
            let buildings: Vec<u32> = buildings.into_iter().filter(|&b| town.planned(b)).collect();
            let (vertices, indices) = draw::mesh(town, &town.dress(&Blocks, land, &buildings), &looks, &|_| true);
            let vertices = vertices
                .iter()
                .map(|v| {
                    let look = &looks[v.material as usize];
                    let dressing = Built {
                        pattern: look.pattern,
                        unit: look.scale,
                        roughness: look.roughness,
                        emissive: look.emissive,
                        weathering: ids[v.material as usize],
                        along_level: v.along_level,
                        seed: v.seed,
                        ground: v.ground,
                    };
                    dressing.vertex(v.position, v.normal, v.color, v.u, v.rise, v.height, v.ends)
                })
                .collect();
            (vertices, indices)
        })
        .collect()
}

/// Soot over the windows of walls whose material soots, as the game places it.
pub(crate) fn decals(town: &Settlement, renderer: &mut Renderer) {
    let looks = draw::looks(town);
    let soot: Vec<Decal> = draw::soot(town, &looks)
        .iter()
        .enumerate()
        .map(|(i, s)| {
            Decal::on(DecalKind::Soot, s.center, s.out, s.width, s.height)
                .with_color([0.2, 0.18, 0.17])
                .with_opacity(s.strength)
                .with_depth(0.25)
                .with_seed(i as u32)
        })
        .collect();
    if !soot.is_empty() {
        renderer.add_decals(&soot);
    }
}

/// Draw the map from above with the town over it into a PNG.
pub(crate) fn write_map(
    land: &Land,
    props: &Props,
    town: &Settlement,
    px_per_m: f32,
    out: &Path,
) -> Result<(u32, u32), String> {
    let px = px_per_m.clamp(0.25, 8.0);
    let mut image = preview::top_down(land, Some(props), &[], px, 5.0);
    // The town as planned: its held forms stand only where a game raises them.
    let planned: Vec<u32> = (0..town.buildings.len() as u32).filter(|&b| town.planned(b)).collect();
    integra_settlement::preview::draw(town, &town.dress(&Blocks, land, &planned), &mut image, land.frame().bounds(), px);
    write_png(out, image.width, image.height, &image.pixels)?;
    Ok((image.width, image.height))
}

fn round(v: f32, digits: i32) -> f64 {
    let k = 10f64.powi(digits);
    (v as f64 * k).round() / k
}

/// What the town is: roads by kind and way, districts, buildings by archetype and foundation,
/// landmarks, resources, anchors.
pub(crate) fn report(town: &Settlement) -> Value {
    let r = &town.recipe;
    let roads: Vec<Value> = r
        .roads
        .iter()
        .enumerate()
        .map(|(k, kind)| {
            let mut lengths = [0.0f32; 3];
            let mut count = 0;
            for road in town.roads.iter().filter(|x| x.kind as usize == k) {
                count += 1;
                let l = road.lengths();
                (0..3).for_each(|i| lengths[i] += l[i]);
            }
            json!({ "kind": kind.name, "count": count, "ground_m": round(lengths[Way::Ground as usize], 0),
                    "stairs_m": round(lengths[Way::Stairs as usize], 0), "bridge_m": round(lengths[Way::Bridge as usize], 0) })
        })
        .collect();
    let mut districts = vec![0usize; r.districts.len()];
    let mut foundations = [0usize; 4];
    for lot in &town.lots {
        if let Some(d) = districts.get_mut(lot.district as usize) {
            *d += 1;
        }
        foundations[Foundation::ALL.iter().position(|f| *f == lot.foundation).expect("one of all")] += 1;
    }
    let items = town.buildings.iter().filter(|b| matches!(b.what, What::Item(_))).count();
    let bridges = town.buildings.iter().filter(|b| matches!(b.what, What::Bridge(_))).count();
    let tallest = town.buildings.iter().map(|b| b.bounds.max.y - b.origin[1]).fold(0.0f32, f32::max);
    let mut anchors = [0usize; 5];
    let mut residents = 0u32;
    for a in &town.anchors {
        let k = match a.kind {
            AnchorKind::Home => {
                residents += a.capacity as u32;
                0
            }
            AnchorKind::Work(_) => 1,
            AnchorKind::Gathering => 2,
            AnchorKind::Pasture => 3,
            AnchorKind::Wild => 4,
        };
        anchors[k] += 1;
    }
    json!({
        "name": r.name,
        "fingerprint": format!("{:016x}", town.fingerprint()),
        "core": town.core.map(|v| round(v, 1)),
        "exits": town.exits.iter().map(|e| e.map(|v| round(v, 1))).collect::<Vec<_>>(),
        "roads": roads,
        "lots": town.lots.len(),
        "districts": r.districts.iter().zip(&districts).map(|(d, n)| json!({ "name": d.name, "lots": n })).collect::<Vec<_>>(),
        "foundations": Foundation::ALL.iter().zip(foundations).map(|(f, n)| json!({ "kind": f.name(), "lots": n })).collect::<Vec<_>>(),
        "archetypes": town.archetype_counts().into_iter().map(|(n, c)| json!({ "name": n, "count": c })).collect::<Vec<_>>(),
        "resources": town.resources.iter().map(|s| json!({ "name": r.resources[s.resource as usize].name, "at": [round(s.x, 1), round(s.z, 1)] })).collect::<Vec<_>>(),
        "furnishings": items,
        "bridges_and_stairs": bridges,
        "pieces": town.pieces.len(),
        "hooks": town.hooks.len(),
        "tallest_m": round(tallest, 1),
        "anchors": { "homes": anchors[0], "residents": residents, "work": anchors[1], "gathering": anchors[2], "pasture": anchors[3], "wild": anchors[4] },
    })
}
