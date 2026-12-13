//! Matter in a terrain view (`integra terrain … --matter FILE --dig X,Z,R`): the ground made
//! destructible (`integra-matter`) from a matter config, dug where asked, and drawn as a client
//! draws it — the heightfield with holes over every slow brick column, each such column meshed
//! from its voxels (`integra_matter::mesh`).

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use integra_kernel::math::Vec3;
use integra_kernel::{Schema, World};
use integra_matter::{Base, Config, Head, Matter, Op, Page, Shape};
use integra_terrain::mesh::{self, GroundLook};
use integra_terrain::{Land, Props};
use serde_json::{Value, json};

/// The matter of `land` from the config at `file` (with `patch`, inline JSON, over it), dug by
/// `digs` (`[x, z, radius, strength]`: a sphere centred on the land's surface), and a report.
pub(crate) fn build(
    land: &Land,
    file: &Path,
    patch: Option<&str>,
    digs: &[[f32; 4]],
) -> Result<(Matter, Value), String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut value: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    if let Some(patch) = patch {
        let with: Value = serde_json::from_str(patch).map_err(|e| format!("--matter-patch: {e}"))?;
        integra_terrain::patch(&mut value, &with);
    }
    let zones: Vec<&str> = land.recipe.zones.rules.iter().map(|z| z.name.as_str()).collect();
    let config = Config::parse(&value, &zones).map_err(|e| format!("{}: {e}", file.display()))?;
    let start = Instant::now();
    let base = Arc::new(Base::new(config, land));
    let base_ms = start.elapsed().as_secs_f64() * 1000.0;
    let schema = Schema::builder()
        .component::<Page>(integra_kernel::View::Always)
        .component::<Head>(integra_kernel::View::Always)
        .build();
    let mut world = World::new(Arc::new(schema));
    world.insert_resource(Head { base: base.fingerprint(), ..Head::default() });
    let mut removed = 0.0;
    for (tick, &[x, z, radius, strength]) in digs.iter().enumerate() {
        let center = Vec3::new(x, land.ground.height_at(x, z), z);
        let outcome = Matter::apply(
            &mut world,
            &base,
            &[Op::Carve { shape: Shape::Sphere { center, radius }, strength }],
            tick as u64 + 1,
        );
        removed += outcome.removed_total();
    }
    let matter = Matter::of(&world, base);
    let report = json!({
        "base_ms": (base_ms * 10.0).round() / 10.0,
        "digs": digs.len(),
        "dug_m3": (removed * 100.0).round() / 100.0,
        "edited_bricks": matter.edited().count(),
        "slow_columns": integra_matter::mesh::slow_columns(&matter).len(),
    });
    Ok((matter, report))
}

/// The ground as drawn over `matter`: heightfield chunks with every slow brick column left out,
/// then one mesh per slow column. Also how long meshing the columns took, per column.
pub(crate) fn ground(land: &Land, props: &Props, matter: &Matter) -> (Vec<mesh::Mesh>, Value) {
    let look = GroundLook::new(land, Some(props), 64);
    let slow = integra_matter::mesh::slow_columns(matter);
    let e = matter.base().voxel_size() * integra_matter::BRICK as f32;
    let hole = |x: f32, z: f32| slow.contains(&[(x / e).floor() as i32, (z / e).floor() as i32]);
    let start = Instant::now();
    let mut meshes: Vec<mesh::Mesh> = (0..look.chunk_count()).map(|i| look.chunk(land, i, hole)).collect();
    let chunk_ms = start.elapsed().as_secs_f64() * 1000.0 / look.chunk_count().max(1) as f64;
    let mut times = Vec::new();
    let mut triangles = 0;
    for &[bx, bz] in &slow {
        let start = Instant::now();
        let m = integra_matter::mesh::column(matter, bx, bz, Some(&look));
        times.push(start.elapsed().as_secs_f64() * 1000.0);
        triangles += m.indices.len() / 3;
        meshes.push(m);
    }
    times.sort_by(f64::total_cmp);
    let round = |v: f64| (v * 1000.0).round() / 1000.0;
    let report = json!({
        "chunk_ms": round(chunk_ms),
        "columns_meshed": times.len(),
        "triangles": triangles,
        "column_ms": if times.is_empty() { Value::Null } else { json!({
            "mean": round(times.iter().sum::<f64>() / times.len() as f64),
            "median": round(times[times.len() / 2]),
            "max": round(times[times.len() - 1]),
        }) },
    });
    (meshes, report)
}

/// Whether ground cover at `(x, z)` stands over a slow brick column (it does not grow there).
pub(crate) fn covered(matter: &Matter, x: f32, z: f32) -> bool {
    let e = matter.base().voxel_size() * integra_matter::BRICK as f32;
    integra_matter::mesh::is_slow(matter, (x / e).floor() as i32, (z / e).floor() as i32)
}
