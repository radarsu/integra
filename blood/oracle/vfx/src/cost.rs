//! What every effect costs over its life, what an instance of it is charged, and what of it goes over its quality's budget.
use integra_vfx::*;

/// A cost's numbers, plainly.
fn cost(c: &Cost) -> String {
    [
        c.sprites, c.particles, c.effects, c.ribbons, c.points, c.meshes, c.lights, c.materials, c.distortions, c.volumes, c.debris, c.triangles,
        c.decals,
    ]
    .iter()
    .map(|n| n.to_string())
    .chain([c.fill, c.fill_full, c.surfaces, c.surfaces_lit, c.distortion, c.march, c.march_steps, c.march_sun].iter().map(|x| format!("{x}")))
    .collect::<Vec<_>>()
    .join(" ")
}

/// How an effect is drawn at a quality on the renderers the game ships.
fn draws(quality: Quality) -> Draws {
    let fine = quality >= Quality::High;
    Draws { volumes: fine, fog: fine, decals: quality >= Quality::Medium, simulated: fine }
}

/// A line an effect and a quality: its curve in short, and what is charged at a few ages and sizes.
pub fn row(library: &Library, id: EffectId, quality: Quality) -> String {
    let model = GpuModel::of(quality).at((1500, 900));
    let curve = bake(library, id, quality, draws(quality));
    let most = curve.most.all();
    let charged: Vec<String> = [(0.0, 0.3), (0.2, 1.0), (0.7, 4.0), (30.0, 9.0)]
        .iter()
        .map(|&(age, grown)| {
            let price = curve.at(age, grown, &model);
            format!("{}/{}/{}", price.always.ms(quality).total(), price.whole.ms(quality).total(), price.thinned.ms(quality).total())
        })
        .collect();
    let over = most.over(&Budget::of(quality));
    let ahead: Vec<String> = curve.ahead.iter().chain([&curve.dearest]).map(|a| a.map(|i| format!("{i:x}")).concat()).collect();
    format!(
        "{} {} {} {} {} {} {} {}",
        quality.name(),
        library.effect(id).name,
        curve.reach,
        curve.ends,
        cost(&most),
        ahead.join(""),
        charged.join(" "),
        if over.is_empty() { "-".into() } else { over.join(" | ").replace("Output::volumetric", "Renderer.volumes") },
    )
}

pub fn all(library: &Library) {
    let mut ids: Vec<EffectId> = library.effects().map(|(id, _)| id).collect();
    ids.sort_by_key(|id| id.0);
    for quality in Quality::ALL {
        for &id in &ids {
            println!("cost {}", row(library, id, quality));
        }
    }
}
