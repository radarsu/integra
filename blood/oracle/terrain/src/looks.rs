//! What stands on a finished land and how it is drawn: its props, its meshes, its cover and details, the backdrops round
//! it. Platform trigonometry decides a few fields (a turned blade's place, a piece's axes); they are hashed apart.

use std::sync::Arc;

use integra_kernel::math::Vec3;
use integra_kernel::{Backdrop, Fall, Footing, Landmark, Meeting};
use integra_terrain::cover::{Blade, Cover};
use integra_terrain::details::{Details, Piece};
use integra_terrain::grid::Start;
use integra_terrain::mesh::{self, GroundLook, Mesh};
use integra_terrain::tops::Tops;
use integra_terrain::{Clearing, Grid, Land, Props, backdrop, preview};
use serde_json::Value;

use crate::{DATA, Digest, OWN, read};

pub const SUN: [f32; 3] = [0.5, 0.6, -0.4];

fn of_props(props: &Props) -> u64 {
    let mut d = Digest::new();
    for p in &props.items {
        d.word(p.layer as u64);
        d.fs(&[p.x, p.y, p.z, p.scale, p.yaw]);
    }
    d.0
}

fn of_meshes(meshes: &[Mesh]) -> u64 {
    let mut d = Digest::new();
    for m in meshes {
        for v in &m.vertices {
            d.fs(&v.position);
            d.fs(&v.normal);
            d.fs(&v.color);
            d.fs(&[v.occlusion, v.sway]);
            d.fs(&v.params);
        }
        m.indices.iter().for_each(|&i| d.word(i as u64));
        d.fs(&m.bounds.0);
        d.fs(&m.bounds.1);
    }
    d.0
}

fn of_blades(blades: &[Blade]) -> u64 {
    let mut d = Digest::new();
    for b in blades {
        d.fs(&b.position);
        d.fs(&[b.facing, b.height, b.width, b.bend]);
        d.fs(&b.base);
        d.fs(&b.tip);
        d.f(b.occlusion);
    }
    d.0
}

fn of_pieces(pieces: &[Piece]) -> (u64, u64) {
    let (mut d, mut turned) = (Digest::new(), Digest::new());
    for p in pieces {
        d.word(p.layer as u64);
        d.word(p.variant as u64);
        d.fs(&p.position);
        d.f(p.scale);
        d.fs(&p.color);
        d.f(p.rank);
        p.transform.iter().for_each(|c| turned.fs(c));
    }
    (d.0, turned.0)
}

/// Where a pretend settlement has built.
fn built(land: &Land) -> Grid<bool> {
    let frame = land.frame();
    let mut blocked = Grid::new(frame.nx, frame.nz, false);
    for j in 0..frame.nz {
        for i in 0..frame.nx {
            blocked.set(i, j, (i / 7 + j / 11) % 5 == 0);
        }
    }
    blocked
}

pub fn looks(land: &Land) -> Vec<(&'static str, u64)> {
    let mut out = Vec::new();
    let [x0, z0, x1, z1] = land.frame().bounds();
    let mut rng = integra_math::random::Rng::seeded(41);
    let mut props = land.scatter(&[]);
    out.push(("props", of_props(&props)));
    let clear = [Clearing { x: 0.0, z: 0.0, radius: 12.0 }, Clearing { x: 20.0, z: -30.0, radius: 6.0 }];
    out.push(("avoiding", of_props(&land.scatter_avoiding(&clear, &built(land)))));

    let mut found = Digest::new();
    props.counts().iter().for_each(|&n| found.word(n as u64));
    if let Some(layer) = props.layers.first().map(|l| l.name.clone()) {
        let spots = [[3.0, 1.5, 4.0, 1.25, 0.3], [x1 + 9.0, 2.0, z0 - 20.0, 0.5, 1.5]];
        found.word(props.plant(&land.recipe, &layer, spots) as u64);
        props.items[props.items.len() - 2..].iter().for_each(|p| found.fs(&[p.x, p.y, p.z, p.scale, p.yaw]));
    }
    for _ in 0..300 {
        let (x, z, r) = (rng.range(x0 - 9.0, x1 + 9.0), rng.range(z0 - 9.0, z1 + 9.0), rng.range(0.0, 9.0));
        props.near_indexed(x, z, r).for_each(|(i, _)| found.word(i as u64));
        found.word(props.solid_near(x, z, r).count() as u64);
        let b = [x + rng.range(-60.0, 60.0), z + rng.range(-60.0, 60.0)];
        let (mut sum, mut n) = (0, 0);
        props.along([x, z], b, r * 0.2, |i, _| {
            sum += i as u64;
            n += 1;
            false
        });
        found.word(sum);
        found.word(n);
    }
    out.push(("found", found.0));

    let tops = Tops::of(land);
    let mut marched = Digest::new();
    for k in 0..2000 {
        let (x, z) = (rng.range(x0 - 5.0, x1 + 5.0), rng.range(z0 - 5.0, z1 + 5.0));
        let from = Vec3::new(x, land.surface_at(x, z).height + rng.range(-1.0, 12.0), z);
        let dir = Vec3::new(rng.range(-1.0, 1.0), rng.range(-0.3, 0.1), rng.range(-1.0, 1.0));
        let start = if k % 2 == 0 { Start::Meets } else { Start::Passes };
        marched.f(tops.march(land, from, dir, 90.0, land.frame().cell * 0.5, start).unwrap_or(-1.0));
    }
    out.push(("marched", marched.0));

    let look = GroundLook::new(land, Some(&props), 32);
    let mut d = [(); 3].map(|_| Digest::new());
    look.appearance.colors.data.iter().for_each(|c| d[0].fs(c));
    look.appearance.materials.data.iter().for_each(|m| d[1].fs(m));
    d[2].fs(&look.appearance.occlusion.data);
    out.push(("colors", d[0].0));
    out.push(("materials", d[1].0));
    out.push(("sky", d[2].0));
    let mut convex = Digest::new();
    convex.fs(&mesh::convexity(land).data);
    out.push(("convexity", convex.0));
    let whole: Vec<Mesh> = (0..look.chunk_count()).map(|k| look.chunk(land, k, |_, _| false)).collect();
    out.push(("ground", of_meshes(&whole)));
    let holed: Vec<Mesh> = look.chunks_over(-20.0, -9.0, 41.0, 300.0).into_iter().map(|k| look.chunk(land, k, |x, z| x * x + z * z < 900.0)).collect();
    out.push(("holed", of_meshes(&holed)));
    out.push(("geometry", of_meshes(&mesh::geometry(&land.ground, 48))));
    out.push(("water", of_meshes(&mesh::water(land))));
    let mut at = Digest::new();
    for _ in 0..300 {
        let s = look.at(rng.range(x0 - 3.0, x1 + 3.0), rng.range(z0 - 3.0, z1 + 3.0));
        at.fs(&s.color);
        at.fs(&s.materials);
        at.f(s.occlusion);
        at.fs(&s.normal);
    }
    out.push(("at", at.0));

    let cover = Cover::with_appearance(land, look.appearance.clone());
    let mut blades = Vec::new();
    for (corner, density) in [([-16, -16], 1.0), ([0, -40], 0.6), ([(x1 as i32) - 8, 3], 1.0)] {
        blades.extend(cover.blades(land, corner, 16, density));
    }
    out.push(("blades", blades.len() as u64));
    out.push(("cover", of_blades(&blades)));
    let details = Details::new(land, Some(&props), &look.appearance, SUN);
    let mut pieces = Vec::new();
    for (corner, density) in [([-32, -32], 1.0), ([0, -64], 0.5), ([(x1 as i32) / 4 * 4 - 8, 4], 1.0)] {
        pieces.extend(details.pieces(land, corner, 32, density, |l| l != 1));
    }
    let (own, turned) = of_pieces(&pieces);
    out.push(("details", own));
    out.push(("turned", turned));

    let marks = [preview::Mark { x: 4.0, z: -8.0, radius: 3.0, color: [0.9, 0.1, 0.2] }];
    let image = preview::top_down(land, Some(&props), &marks, 1.5, 5.0);
    let mut d = Digest::new();
    d.word(image.width as u64);
    d.word(image.height as u64);
    image.pixels.iter().for_each(|&p| d.word(p as u64));
    out.push(("picture", d.0));
    out
}

/// A lake poured into a hole: a ragged patch of cells, one of them apart.
pub fn poured() -> u64 {
    let wet: Vec<[i32; 2]> = (0..90).map(|k: i32| [k % 9 - 4, k / 9 - 5]).filter(|c| (c[0] * 7 + c[1] * 3).rem_euclid(5) != 0).chain([[40, -3]]).collect();
    let is = |c: [i32; 2]| wet.contains(&c);
    let colors = [[0.1, 0.4, 0.5], [0.01, 0.1, 0.2]];
    of_meshes(&[mesh::lake_surface(&wet, is, 0.5, 3.25, |c| 0.3 * c[0] as f32 - 0.2 * c[1] as f32, &colors)])
}

fn map(x: f32, z: f32) -> (f32, [f32; 3]) {
    (12.0 + 0.12 * x.abs() - 0.04 * z, [0.1 + 0.001 * x.abs(), 0.2, 0.3 + 0.0005 * z.abs()])
}

fn none(_: &str) -> Option<&'static str> {
    None
}

fn f(v: &Value) -> f32 {
    v.as_f64().unwrap() as f32
}

/// The backdrops: those of the game's levels, and the package's own small one three ways.
pub fn backdrops() -> Vec<(String, Backdrop)> {
    let text = |path: String| -> &'static str { Box::leak(std::fs::read_to_string(path).unwrap().into_boxed_str()) };
    let meets = |bound: f32, band: f32, sink: f32| {
        Some(Meeting { bounds: [-bound, -bound, bound, bound], ground: Arc::new(map), band, sink, key: 1 })
    };
    let mut out = Vec::new();
    for level in ["prologue", "seiryo-ruins", "training-grounds", "twin-islands"] {
        let file = read(&format!("{DATA}/levels/{level}.json"));
        let b = &file["backdrop"];
        let offset = &b["offset"];
        let landmarks = b["landmarks"].as_array().into_iter().flatten().map(|l| Landmark {
            layer: l["layer"].as_str().unwrap().into(),
            at: [f(&l["at"][0]), f(&l["at"][1])],
            footing: Footing::Peak,
            reach: f(&l["reach"]),
            scale: f(&l["scale"]),
            turn: 0.25,
        });
        out.push((level.to_string(), Backdrop {
            recipe: text(format!("{DATA}/terrain/{}.json", b["biome"].as_str().unwrap())),
            patch: b["patch"].clone(),
            seed: b["seed"].as_u64().unwrap(),
            offset: Vec3::new(f(&offset[0]), f(&offset[1]), f(&offset[2])),
            files: none,
            prop_range: 500.0,
            haze: None,
            mist_height: None,
            meets: b["meets"].as_object().and_then(|m| meets(128.0, f(&m["band"]), f(&m["sink"]))),
            landmarks: landmarks.collect(),
            falls: Vec::new(),
            coarser: if b["coarser"].is_array() { [f(&b["coarser"][0]), f(&b["coarser"][1])] } else { [f32::INFINITY; 2] },
            hidden_below: None,
        }));
    }
    let steep = r#"{ "shape": { "layers": [ { "name": "hills", "amplitude": 160 } ] } }"#;
    let sea = r#"{ "water": { "sea": 10.0, "max_fraction": 1.0 } }"#;
    let mouth = r#"{ "shape": { "base": 30, "layers": [], "edges": { "width": 120, "height": -60 } },
                     "water": { "min_area": 64.0, "min_depth": 0.5, "max_fraction": 1.0 } }"#;
    for (name, patch, footing) in [("steep", steep, Footing::Cliff), ("sea", sea, Footing::Ground), ("mouth", mouth, Footing::Peak)] {
        out.push((name.to_string(), Backdrop {
            recipe: text(format!("{OWN}/backdrop.json")),
            patch: serde_json::from_str(patch).unwrap(),
            seed: 3,
            offset: Vec3::new(4.0, -10.0, -12.0),
            files: none,
            prop_range: 500.0,
            haze: None,
            mist_height: None,
            meets: meets(96.0, 120.0, 2.0),
            landmarks: vec![Landmark { layer: "shrine".into(), at: [300.0, 290.0], footing, reach: 120.0, scale: 1.5, turn: 0.75 }],
            falls: vec![Fall { at: [-250.0, 240.0], reach: 150.0, width: 6.0, color: "#88aacc".into(), plume: Some("shrine".into()), plume_scale: 0.7 }],
            coarser: [200.0, 350.0],
            hidden_below: Some(-15.0),
        }));
    }
    out
}

pub fn of_backdrop(b: &Backdrop) -> Vec<(&'static str, u64)> {
    let g = backdrop::generate(b).unwrap();
    let mut landed = Digest::new();
    g.landmark_layers.iter().for_each(|&l| landed.word(l as u64));
    for p in g.terrain.props.items.iter().filter(|p| g.landmark_layers.contains(&(p.layer as usize))) {
        landed.fs(&[p.x, p.y, p.z, p.scale, p.yaw]);
    }
    let mut props = Digest::new();
    for p in g.terrain.props.items.iter().filter(|p| !g.landmark_layers.contains(&(p.layer as usize))) {
        props.word(p.layer as u64);
        props.fs(&[p.x, p.y, p.z, p.scale, p.yaw]);
    }
    let mut falls = Digest::new();
    g.falls.iter().flatten().for_each(|p| falls.fs(p));
    vec![
        ("land", g.terrain.land.fingerprint()),
        ("props", props.0),
        ("landmarks", landed.0),
        ("falls", falls.0),
        ("ground", of_meshes(&backdrop::ground(&g, b, 1))),
        ("silhouette", of_meshes(&backdrop::ground(&g, b, 3))),
        ("water", of_meshes(&backdrop::water(&g, b, 1))),
        ("ribbons", of_meshes(&backdrop::falls(&g, b))),
    ]
}

/// The milliseconds each step of growing on `land` and drawing it takes, the fastest of five runs.
pub fn time(land: &Land) -> Vec<(&'static str, f64)> {
    let mut all = Vec::new();
    let mut fastest = |name: &'static str, run: &mut dyn FnMut() -> usize| {
        let ms = (0..5).map(|_| {
            let at = std::time::Instant::now();
            std::hint::black_box(run());
            at.elapsed().as_secs_f64() * 1e3
        });
        all.push((name, ms.fold(f64::INFINITY, f64::min)));
    };
    let [x0, z0, x1, z1] = land.frame().bounds().map(|v| v as i32);
    let props = land.scatter(&[]);
    let look = GroundLook::new(land, Some(&props), 32);
    let cover = Cover::with_appearance(land, look.appearance.clone());
    let details = Details::new(land, Some(&props), &look.appearance, SUN);
    let tops = Tops::of(land);
    fastest("scatter", &mut || land.scatter(&[]).items.len());
    fastest("tops", &mut || std::hint::black_box(Tops::of(land)).march(land, Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), 1.0, 1.0, Start::Meets).is_some() as usize);
    fastest("marches", &mut || {
        let mut rng = integra_math::random::Rng::seeded(41);
        (0..20_000)
            .filter(|_| {
                let (x, z) = (rng.range(x0 as f32, x1 as f32), rng.range(z0 as f32, z1 as f32));
                let dir = Vec3::new(rng.range(-1.0, 1.0), rng.range(-0.3, 0.1), rng.range(-1.0, 1.0));
                tops.march(land, Vec3::new(x, 30.0, z), dir, 90.0, land.frame().cell * 0.5, Start::Meets).is_some()
            })
            .count()
    });
    fastest("look", &mut || GroundLook::new(land, Some(&props), 32).chunk_count());
    fastest("convexity", &mut || mesh::convexity(land).len());
    fastest("chunks", &mut || (0..look.chunk_count()).map(|k| look.chunk(land, k, |_, _| false).indices.len()).sum());
    fastest("geometry", &mut || mesh::geometry(&land.ground, 48).len());
    fastest("water", &mut || mesh::water(land).len());
    let tiles = |size: usize| (z0..z1).step_by(size).flat_map(move |z| (x0..x1).step_by(size).map(move |x| [x, z]));
    fastest("cover", &mut || tiles(16).map(|c| cover.blades(land, c, 16, 1.0).len()).sum());
    fastest("details of", &mut || {
        std::hint::black_box(Details::new(land, Some(&props), &look.appearance, SUN)).pieces(land, [0, 0], 4, 0.0, |_| false).len()
    });
    fastest("details", &mut || tiles(16).map(|c| details.pieces(land, c, 16, 1.0, |_| true).len()).sum());
    fastest("picture", &mut || preview::top_down(land, Some(&props), &[], 1.5, 5.0).pixels.len());
    let (_, b) = backdrops().swap_remove(0);
    let g = backdrop::generate(&b).unwrap();
    fastest("backdrop", &mut || backdrop::generate(&b).unwrap().falls.len());
    fastest("backdrop ground", &mut || backdrop::ground(&g, &b, 1).len());
    fastest("backdrop water", &mut || backdrop::water(&g, &b, 1).len());
    all
}
