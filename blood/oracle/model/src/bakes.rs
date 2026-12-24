//! Whole bakes of the game's recipes and scans, and what they are made of.
//!
//! `bakes <list>` prints a line per path of the list (paths in the game's data): what its asset
//! hashes to. With `DUMP=<folder>` it also writes each asset there.
use integra_math::hash::Fnv64;
use integra_model::math::V3;
use integra_model::{MeshAsset, asset, scan};

const GAME: &str = "../../../../shinobi-society/data";

struct Data;
impl integra_model::Files for Data {
    fn read(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(format!("{GAME}/{path}")).ok()
    }
    fn read_bytes(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(format!("{GAME}/{path}")).ok()
    }
}

/// The bytes of the asset a path of the game's data bakes into, or why it does not (half the recipes are parts of
/// others). A scan's maps, big and as they were, are not encoded again: their texels follow the rest.
fn baked(path: &str) -> Result<Vec<u8>, String> {
    if !path.ends_with(".glb") {
        return asset::write(&integra_model::bake_file(path, &Data)?, 0, None);
    }
    let mut baked = scan::bake("scan", &std::fs::read(format!("{GAME}/{path}")).expect(path))?;
    let maps = baked.textures.take().expect("a scan has maps");
    let mut bytes = asset::write(&baked, 0, None)?;
    [maps.base_color, maps.normal, maps.orm].iter().for_each(|m| bytes.extend(m));
    Ok(bytes)
}

pub fn list(list: &str) {
    for path in std::fs::read_to_string(list).expect(list).split_whitespace().filter(|w| w.contains('/')) {
        let clock = std::time::Instant::now();
        let bytes = match baked(path) {
            Ok(bytes) => bytes,
            Err(why) => {
                println!("{path} refused: {why}");
                continue;
            }
        };
        let mut h = Fnv64::new();
        h.write(&bytes);
        println!("{path} {}", h.finish());
        if let Ok(dump) = std::env::var("DUMP") {
            eprintln!("{path} {} ms, {} bytes", clock.elapsed().as_millis(), bytes.len());
            std::fs::write(format!("{dump}/{}", path.replace('/', "_")), bytes).expect("dumped");
        }
    }
}

fn points(h: &mut Fnv64, list: &[V3]) {
    h.write_u64(list.len() as u64);
    list.iter().for_each(|p| p.to_array().iter().for_each(|&x| h.write_f32(x)));
}

fn text(h: &mut Fnv64, s: &str) {
    h.write_u64(s.len() as u64);
    h.write(s.as_bytes());
}

pub fn parsed(h: &mut Fnv64, a: &MeshAsset) {
    for p in &a.primitives {
        h.write_u64(p.material as u64);
        points(h, &p.positions);
        points(h, p.normals.as_deref().unwrap_or_default());
        p.uvs.iter().flatten().for_each(|&x| h.write_f32(x));
        p.joints.iter().flatten().for_each(|&x| h.write_u64(u64::from(x)));
        p.weights.iter().flatten().for_each(|&x| h.write_f32(x));
        p.indices.iter().for_each(|&x| h.write_u64(u64::from(x)));
        for morph in &p.morphs {
            h.write_u64(morph.len() as u64);
            for (i, by) in morph {
                h.write_u64(u64::from(*i));
                points(h, &[*by]);
            }
        }
    }
    for j in &a.joints {
        text(h, &j.name);
        h.write_u64(j.parent.map_or(u64::MAX, |p| p as u64));
        points(h, &[j.at]);
    }
    for m in &a.materials {
        text(h, &m.name);
        m.base_color.iter().for_each(|&x| h.write_f32(x));
        for i in [m.base_color_texture, m.metallic_roughness_texture, m.normal_texture, m.occlusion_texture] {
            h.write_u64(i.map_or(u64::MAX, |i| i as u64));
        }
        [m.metallic, m.roughness, m.subsurface, m.coat, m.coat_roughness, m.alpha_cutoff.unwrap_or(-1.0)]
            .iter()
            .for_each(|&x| h.write_f32(x));
        h.write_u64(u64::from(m.double_sided));
    }
    for i in &a.images {
        h.write_u64(i.bytes.len() as u64);
        h.write(&i.bytes);
    }
    for (name, joints) in a.morphs.iter().zip(&a.joint_morphs) {
        text(h, name);
        points(h, joints);
    }
    for (name, list) in &a.groups {
        text(h, name);
        list.iter().for_each(|m| text(h, m));
    }
    if let Some(g) = &a.groom {
        h.write_u64(g.material as u64);
        [g.width, g.detail, g.segment].iter().for_each(|&x| h.write_f32(x));
        for l in &g.locks {
            points(h, &l.points);
            points(h, &[l.normal]);
            [l.width, l.taper, l.clump, l.wave, l.round, l.stagger].iter().for_each(|&x| h.write_f32(x));
            h.write_u64(u64::from(l.strands));
            l.root.iter().chain(&l.tip).chain(&l.blend).for_each(|&x| h.write_f32(x));
            l.joints.iter().for_each(|&j| h.write_u64(j as u64));
        }
    }
}

/// Meshes with a skin, morphs, a coat, and none of them, as they are read.
pub fn gltf() -> u64 {
    let mut h = Fnv64::new();
    for path in [
        "characters/base/body.glb",
        "monsters/models/nue.glb",
        "props/models/woodcutting/log.glb",
        "props/models/mines/vein-cinnabar.glb",
    ] {
        let bytes = std::fs::read(format!("{GAME}/{path}")).expect(path);
        parsed(&mut h, &integra_model::parse_glb(&bytes).expect(path));
    }
    h.finish()
}

/// Two bumps and a plane, cut into a net.
pub fn nets() -> u64 {
    let mut h = Fnv64::new();
    let n = [41usize, 37, 29];
    let (origin, res) = (V3::new(-0.4, -0.3, -0.2), 0.02f32);
    let mut values = Vec::new();
    for z in 0..n[2] {
        for y in 0..n[1] {
            for x in 0..n[0] {
                let p = origin + V3::new(x as f32, y as f32, z as f32) * res;
                let a = (p - V3::new(0.05, 0.1, 0.0)).length() - 0.17;
                let b = (p - V3::new(-0.15, 0.05, 0.12)).length() - 0.13;
                values.push(a.min(b).min(p.y + 0.2 + p.x * 0.1));
            }
        }
    }
    let (at, triangles) = integra_model::bake::surface_nets_grid(n, origin, res, &values);
    points(&mut h, &at);
    triangles.iter().flatten().for_each(|&i| h.write_u64(u64::from(i)));
    h.finish()
}

/// How the game's body and one of its looks measure up.
pub fn appeal() -> u64 {
    let mut h = Fnv64::new();
    for path in ["characters/base/humanoid.json", "characters/looks/duelist/akane.json"] {
        let model = integra_model::load(path, &Data).unwrap_or_else(|e| panic!("{path}: {e}"));
        let a = integra_model::appeal::measure(&model);
        for m in &a.meshes {
            text(&mut h, &m.mesh);
            for g in &m.groups {
                text(&mut h, &g.group);
                // (Of no weights, it is -0.)
                h.write_u64((g.distinctiveness + 0.0).to_bits());
                for (name, w) in &g.largest {
                    text(&mut h, name);
                    h.write_u64(w.to_bits());
                }
            }
        }
        if let Some(p) = &a.proportions {
            [p.height, p.heads_tall, p.legs, p.shoulders_to_hips].iter().for_each(|x| h.write_u64(x.to_bits()));
        }
        a.notes.iter().for_each(|n| text(&mut h, n));
    }
    h.finish()
}
