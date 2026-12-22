//! The scene as files, written by `lit-scene` and read back by every engine.
//!
//! Axes and units are glTF's: metres, Y up, right-handed. An instance is a mesh placed at
//! `position`, turned by `yaw` radians about +Y (counter-clockwise seen from above) and scaled
//! uniformly by `scale`. Lights are in photometric units (lux, lumens, nits) seen through a fixed
//! exposure (`exposure_ev100`): each engine maps them to its own units (lit-arena.md).

use std::path::Path;

use serde_json::{Value, json};

/// One mesh's triangles, with the tangent frame its normal map needs (glTF's convention: the
/// bitangent is `cross(normal, tangent.xyz) * tangent.w`, the map's +Y up the image).
#[derive(Clone, Debug, Default)]
pub struct MeshData {
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub tangents: Vec<[f32; 4]>,
    pub uvs: Vec<[f32; 2]>,
    /// Counter-clockwise seen from outside.
    pub indices: Vec<u32>,
}

/// A mesh's surface maps, `size`² RGBA8 each: base colour (sRGB), tangent-space normal
/// (linear, `n * 0.5 + 0.5`), and occlusion-roughness-metalness (linear R, G, B: glTF's packing).
#[derive(Clone, Debug)]
pub struct Maps {
    pub size: u32,
    pub base: Vec<u8>,
    pub normal: Vec<u8>,
    pub orm: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
pub struct Instance {
    pub mesh: usize,
    pub position: [f32; 3],
    pub yaw: f32,
    pub scale: f32,
}

impl Instance {
    /// Column-major 4×4: translate · rotate about Y · scale.
    pub fn matrix(&self) -> [[f32; 4]; 4] {
        let (s, c) = self.yaw.sin_cos();
        let k = self.scale;
        let [x, y, z] = self.position;
        [[c * k, 0.0, -s * k, 0.0], [0.0, k, 0.0, 0.0], [s * k, 0.0, c * k, 0.0], [x, y, z, 1.0]]
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PointLight {
    pub position: [f32; 3],
    /// Linear RGB, brightest channel 1.
    pub color: [f32; 3],
    /// Luminous power.
    pub lumens: f32,
    /// Where it has faded to nothing, metres.
    pub radius: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Sun {
    /// The way its light travels (unit, pointing down).
    pub direction: [f32; 3],
    pub color: [f32; 3],
    /// Illuminance on a surface facing it.
    pub lux: f32,
}

/// The sky: uniform radiance all round, the ambient light and the background. Fog fades towards
/// the same radiance.
#[derive(Clone, Copy, Debug)]
pub struct Sky {
    pub color: [f32; 3],
    pub nits: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Shadows {
    pub cascades: u32,
    /// Texels a side of each cascade.
    pub resolution: u32,
    /// How far from the camera the sun's shadows reach, metres.
    pub distance: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct View {
    pub eye: [f32; 3],
    pub target: [f32; 3],
}

#[derive(Clone, Debug)]
pub struct Camera {
    /// Vertical field of view.
    pub fov_y_deg: f32,
    pub near: f32,
    pub far: f32,
    /// One view a rendered frame; the path is a closed loop.
    pub path: Vec<View>,
    /// Path frames the stills are taken at.
    pub shots: Vec<usize>,
}

#[derive(Clone, Debug)]
pub struct Desc {
    pub meshes: Vec<String>,
    pub instances: Vec<Instance>,
    pub sun: Sun,
    pub sky: Sky,
    /// Extinction per metre of distance from the eye (exponential fog, the same at every height).
    pub fog_density: f32,
    /// Every lamp the scene has; a run lights the first N (the order spreads them over the town).
    pub lights: Vec<PointLight>,
    pub shadows: Shadows,
    pub camera: Camera,
    pub exposure_ev100: f32,
    pub msaa: u32,
    pub anisotropy: u32,
    pub width: u32,
    pub height: u32,
}

impl Desc {
    /// Exposure as a multiplier of luminance (nits) into the scene-referred value tone mapping takes.
    pub fn exposure(&self) -> f32 {
        1.0 / (1.2 * 2f32.powf(self.exposure_ev100))
    }

    pub fn json(&self) -> Value {
        let v3 = |a: [f32; 3]| json!([a[0], a[1], a[2]]);
        json!({
            "about": "lit-scene arena town: glTF axes and units (metres, Y up, right-handed); instance = translate * rotateY(yaw, radians, counter-clockwise from above) * scale; lights photometric (lux, lumens, nits) at exposure_ev100",
            "meshes": self.meshes.iter().map(|m| json!({"name": m, "gltf": format!("meshes/{m}.gltf"),
                "base": format!("textures/{m}_base.png"), "normal": format!("textures/{m}_normal.png"), "orm": format!("textures/{m}_orm.png")})).collect::<Vec<_>>(),
            "instances": self.instances.iter().map(|i| json!([i.mesh, i.position[0], i.position[1], i.position[2], i.yaw, i.scale])).collect::<Vec<_>>(),
            "sun": {"direction": v3(self.sun.direction), "color": v3(self.sun.color), "lux": self.sun.lux},
            "sky": {"color": v3(self.sky.color), "nits": self.sky.nits, "hdr": "sky.hdr"},
            "fog": {"density_per_m": self.fog_density},
            "lights": self.lights.iter().map(|l| json!({"position": v3(l.position), "color": v3(l.color), "lumens": l.lumens, "radius": l.radius})).collect::<Vec<_>>(),
            "shadows": {"cascades": self.shadows.cascades, "resolution": self.shadows.resolution, "distance_m": self.shadows.distance},
            "camera": {"fov_y_deg": self.camera.fov_y_deg, "near": self.camera.near, "far": self.camera.far,
                "frames": self.camera.path.len(), "shots": self.camera.shots,
                "path": self.camera.path.iter().map(|v| json!([v.eye[0], v.eye[1], v.eye[2], v.target[0], v.target[1], v.target[2]])).collect::<Vec<_>>()},
            "exposure_ev100": self.exposure_ev100,
            "msaa": self.msaa,
            "anisotropy": self.anisotropy,
            "size": [self.width, self.height],
        })
    }

    pub fn from_json(v: &Value) -> Desc {
        let f = |v: &Value| v.as_f64().expect("a number") as f32;
        let a3 = |v: &Value| [f(&v[0]), f(&v[1]), f(&v[2])];
        let list = |v: &Value| v.as_array().expect("a list").clone();
        Desc {
            meshes: list(&v["meshes"]).iter().map(|m| m["name"].as_str().expect("name").to_string()).collect(),
            instances: list(&v["instances"])
                .iter()
                .map(|i| Instance {
                    mesh: i[0].as_u64().expect("mesh") as usize,
                    position: [f(&i[1]), f(&i[2]), f(&i[3])],
                    yaw: f(&i[4]),
                    scale: f(&i[5]),
                })
                .collect(),
            sun: Sun { direction: a3(&v["sun"]["direction"]), color: a3(&v["sun"]["color"]), lux: f(&v["sun"]["lux"]) },
            sky: Sky { color: a3(&v["sky"]["color"]), nits: f(&v["sky"]["nits"]) },
            fog_density: f(&v["fog"]["density_per_m"]),
            lights: list(&v["lights"])
                .iter()
                .map(|l| PointLight {
                    position: a3(&l["position"]),
                    color: a3(&l["color"]),
                    lumens: f(&l["lumens"]),
                    radius: f(&l["radius"]),
                })
                .collect(),
            shadows: Shadows {
                cascades: v["shadows"]["cascades"].as_u64().expect("cascades") as u32,
                resolution: v["shadows"]["resolution"].as_u64().expect("resolution") as u32,
                distance: f(&v["shadows"]["distance_m"]),
            },
            camera: Camera {
                fov_y_deg: f(&v["camera"]["fov_y_deg"]),
                near: f(&v["camera"]["near"]),
                far: f(&v["camera"]["far"]),
                path: list(&v["camera"]["path"])
                    .iter()
                    .map(|p| View { eye: [f(&p[0]), f(&p[1]), f(&p[2])], target: [f(&p[3]), f(&p[4]), f(&p[5])] })
                    .collect(),
                shots: list(&v["camera"]["shots"]).iter().map(|s| s.as_u64().expect("shot") as usize).collect(),
            },
            exposure_ev100: f(&v["exposure_ev100"]),
            msaa: v["msaa"].as_u64().expect("msaa") as u32,
            anisotropy: v["anisotropy"].as_u64().expect("anisotropy") as u32,
            width: v["size"][0].as_u64().expect("width") as u32,
            height: v["size"][1].as_u64().expect("height") as u32,
        }
    }
}

/// The whole scene in memory.
pub struct Scene {
    pub desc: Desc,
    pub meshes: Vec<MeshData>,
    pub maps: Vec<Maps>,
}

impl Scene {
    /// Write every file into `dir`.
    pub fn write(&self, dir: &Path) {
        for sub in ["meshes", "textures"] {
            std::fs::create_dir_all(dir.join(sub)).expect("the scene's folders");
        }
        for (mesh, maps) in self.meshes.iter().zip(&self.maps) {
            write_gltf(dir, mesh);
            let n = &mesh.name;
            write_png(&dir.join(format!("textures/{n}_base.png")), maps.size, &maps.base);
            write_png(&dir.join(format!("textures/{n}_normal.png")), maps.size, &maps.normal);
            write_png(&dir.join(format!("textures/{n}_orm.png")), maps.size, &maps.orm);
        }
        let sky = self.desc.sky;
        write_hdr(&dir.join("sky.hdr"), sky.color.map(|c| c * sky.nits));
        let text = serde_json::to_string_pretty(&self.desc.json()).expect("scene.json");
        std::fs::write(dir.join("scene.json"), text).expect("scene.json");
    }

    /// Read the scene `lit-scene` wrote into `dir`.
    pub fn load(dir: &Path) -> Scene {
        let text = std::fs::read_to_string(dir.join("scene.json"))
            .unwrap_or_else(|e| panic!("{}: {e} (run lit-scene first)", dir.join("scene.json").display()));
        let desc = Desc::from_json(&serde_json::from_str(&text).expect("scene.json"));
        let meshes: Vec<MeshData> = desc.meshes.iter().map(|n| read_gltf(dir, n)).collect();
        let maps = desc
            .meshes
            .iter()
            .map(|n| {
                let (size, base) = read_png(&dir.join(format!("textures/{n}_base.png")));
                let (_, normal) = read_png(&dir.join(format!("textures/{n}_normal.png")));
                let (_, orm) = read_png(&dir.join(format!("textures/{n}_orm.png")));
                Maps { size, base, normal, orm }
            })
            .collect();
        Scene { desc, meshes, maps }
    }
}

fn write_png(path: &Path, size: u32, rgba: &[u8]) {
    let file = std::fs::File::create(path).expect("a texture's file");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), size, size);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().expect("PNG header").write_image_data(rgba).expect("PNG data");
}

fn read_png(path: &Path) -> (u32, Vec<u8>) {
    let file = std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut reader = png::Decoder::new(std::io::BufReader::new(file)).read_info().expect("PNG header");
    let mut data = vec![0; reader.output_buffer_size().expect("PNG size")];
    let info = reader.next_frame(&mut data).expect("PNG data");
    assert_eq!(info.color_type, png::ColorType::Rgba, "{} is RGBA", path.display());
    assert_eq!(info.width, info.height, "{} is square", path.display());
    data.truncate(info.buffer_size());
    (info.width, data)
}

/// A Radiance RGBE image, 64×32, of one radiance (an equirectangular sky Unreal imports as a cube map).
fn write_hdr(path: &Path, rgb: [f32; 3]) {
    let (w, h) = (64usize, 32usize);
    let max = rgb[0].max(rgb[1]).max(rgb[2]);
    let e = max.log2().floor() as i32 + 1;
    let scale = 256.0 / 2f32.powi(e);
    let rgbe = [(rgb[0] * scale) as u8, (rgb[1] * scale) as u8, (rgb[2] * scale) as u8, (e + 128) as u8];
    let mut out = format!("#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y {h} +X {w}\n").into_bytes();
    for _ in 0..h {
        // New run-length scanlines: each channel one run of the whole width.
        out.extend_from_slice(&[2, 2, 0, w as u8]);
        for c in rgbe {
            out.extend_from_slice(&[128 + w as u8, c]);
        }
    }
    std::fs::write(path, out).expect("sky.hdr");
}

/// One mesh, one material, its three textures: `meshes/<name>.gltf` and `.bin`.
fn write_gltf(dir: &Path, m: &MeshData) {
    let n = m.positions.len();
    let mut bin: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut put = |bytes: &[u8], target: u32| {
        let offset = bin.len();
        bin.extend_from_slice(bytes);
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        views.push(json!({"buffer": 0, "byteOffset": offset, "byteLength": bytes.len(), "target": target}));
        views.len() - 1
    };
    let floats = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let p = put(&floats(m.positions.as_flattened()), 34962);
    let nv = put(&floats(m.normals.as_flattened()), 34962);
    let t = put(&floats(m.tangents.as_flattened()), 34962);
    let uv = put(&floats(m.uvs.as_flattened()), 34962);
    let idx = put(&m.indices.iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<u8>>(), 34963);
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for q in &m.positions {
        for k in 0..3 {
            lo[k] = lo[k].min(q[k]);
            hi[k] = hi[k].max(q[k]);
        }
    }
    let name = &m.name;
    let gltf = json!({
        "asset": {"version": "2.0", "generator": "integra lit-arena lit-scene"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0, "name": name}],
        "meshes": [{"name": name, "primitives": [{
            "attributes": {"POSITION": 0, "NORMAL": 1, "TANGENT": 2, "TEXCOORD_0": 3},
            "indices": 4, "material": 0, "mode": 4}]}],
        "materials": [{"name": format!("M_{name}"),
            "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicRoughnessTexture": {"index": 2},
                "baseColorFactor": [1.0, 1.0, 1.0, 1.0], "metallicFactor": 1.0, "roughnessFactor": 1.0},
            "normalTexture": {"index": 1}, "occlusionTexture": {"index": 2}}],
        "textures": [{"source": 0, "sampler": 0}, {"source": 1, "sampler": 0}, {"source": 2, "sampler": 0}],
        "images": [{"uri": format!("../textures/{name}_base.png")}, {"uri": format!("../textures/{name}_normal.png")},
            {"uri": format!("../textures/{name}_orm.png")}],
        "samplers": [{"magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497}],
        "buffers": [{"uri": format!("{name}.bin"), "byteLength": bin.len()}],
        "bufferViews": views,
        "accessors": [
            {"bufferView": p, "componentType": 5126, "count": n, "type": "VEC3", "min": lo, "max": hi},
            {"bufferView": nv, "componentType": 5126, "count": n, "type": "VEC3"},
            {"bufferView": t, "componentType": 5126, "count": n, "type": "VEC4"},
            {"bufferView": uv, "componentType": 5126, "count": n, "type": "VEC2"},
            {"bufferView": idx, "componentType": 5125, "count": m.indices.len(), "type": "SCALAR"},
        ],
    });
    std::fs::write(dir.join(format!("meshes/{name}.bin")), &bin).expect("a mesh's buffer");
    std::fs::write(dir.join(format!("meshes/{name}.gltf")), serde_json::to_string_pretty(&gltf).expect("glTF"))
        .expect("a mesh's glTF");
}

/// Read back a glTF [`write_gltf`] wrote.
fn read_gltf(dir: &Path, name: &str) -> MeshData {
    let path = dir.join(format!("meshes/{name}.gltf"));
    let gltf: Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("a mesh's glTF")).expect("glTF");
    let bin = std::fs::read(dir.join("meshes").join(gltf["buffers"][0]["uri"].as_str().expect("buffer uri")))
        .expect("a mesh's buffer");
    let words = |accessor: &Value| -> Vec<[u8; 4]> {
        let a = &gltf["accessors"][accessor.as_u64().expect("accessor") as usize];
        let view = &gltf["bufferViews"][a["bufferView"].as_u64().expect("view") as usize];
        let start = view["byteOffset"].as_u64().unwrap_or(0) as usize;
        let len = view["byteLength"].as_u64().expect("length") as usize;
        bin[start..start + len].chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect()
    };
    let floats = |accessor: &Value| words(accessor).into_iter().map(f32::from_le_bytes).collect::<Vec<f32>>();
    let primitive = &gltf["meshes"][0]["primitives"][0];
    let attr = &primitive["attributes"];
    let three = |v: Vec<f32>| v.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
    MeshData {
        name: name.to_string(),
        positions: three(floats(&attr["POSITION"])),
        normals: three(floats(&attr["NORMAL"])),
        tangents: floats(&attr["TANGENT"]).chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect(),
        uvs: floats(&attr["TEXCOORD_0"]).chunks_exact(2).map(|c| [c[0], c[1]]).collect(),
        indices: words(&primitive["indices"]).into_iter().map(u32::from_le_bytes).collect(),
    }
}

/// `levels` of a mip chain of an RGBA8 `size`² image, box-filtered (sRGB data averaged in linear
/// light when `srgb`); the first is `rgba` itself.
pub fn mip_chain(size: u32, rgba: &[u8], srgb: bool) -> Vec<Vec<u8>> {
    let to_linear = |c: u8| {
        let c = c as f32 / 255.0;
        if srgb { if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) } } else { c }
    };
    let from_linear = |c: f32| {
        let c = if srgb { if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 } } else { c };
        (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    };
    let mut levels = vec![rgba.to_vec()];
    let mut s = size as usize;
    while s > 1 {
        let prev = levels.last().expect("a level");
        let h = s / 2;
        let mut next = vec![0u8; h * h * 4];
        for y in 0..h {
            for x in 0..h {
                for c in 0..4 {
                    let at = |dx: usize, dy: usize| prev[((2 * y + dy) * s + 2 * x + dx) * 4 + c];
                    let px = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
                    next[(y * h + x) * 4 + c] = if c == 3 {
                        ((px.iter().map(|&p| p as u32).sum::<u32>() + 2) / 4) as u8
                    } else {
                        from_linear(px.iter().map(|&p| to_linear(p)).sum::<f32>() / 4.0)
                    };
                }
            }
        }
        levels.push(next);
        s = h;
    }
    levels
}
