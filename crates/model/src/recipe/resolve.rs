//! A recipe's files, merged, resolved into a [`Model`]: every name checked (its bones, materials,
//! parts and decals), every mirror expanded, every point made absolute and every limit held.

use super::*;

/// The model `merged` (the recipe at `path` and its includes, `files` for what its parts import) comes to.
pub(super) fn model(path: &str, merged: Merged, files: &dyn Files) -> Result<Model, Error> {
    let resolution = merged.resolution.unwrap_or(DEFAULT_RESOLUTION);
    if !(0.002..=0.5).contains(&resolution) {
        return Err(error(path, format!("resolution {resolution} m is outside 0.002..0.5")));
    }

    // Bones: expand mirrors, then order parents first.
    let mut specs: Vec<(String, BoneSpec)> = Vec::new();
    for (file, bone) in &merged.bones {
        specs.push((file.clone(), bone.clone()));
        if bone.mirror {
            let mirrored = BoneSpec {
                name: mirror_name(&bone.name),
                parent: bone.parent.as_deref().map(mirror_name),
                at: bone.at.mirrored(),
                mirror: false,
                slung: bone.slung,
                note: None,
            };
            if mirrored.name == bone.name {
                return Err(error(file, format!("bone `{}` is mirrored but has no `.l`/`.r` side", bone.name)));
            }
            if !merged.bones.iter().any(|(_, b)| b.name == mirrored.name) {
                specs.push((file.clone(), mirrored));
            }
        }
    }
    // Imported meshes: their assets, morphed joints, and (unless they opt out) their skeletons.
    let mut skeleton = Skeleton::default();
    let mut placed = HashSet::new();
    let mut assets = Vec::new();
    let mut from_mesh: HashMap<String, String> = HashMap::new();
    for (file, spec) in &merged.meshes {
        let source = spec.file.clone().unwrap_or_default();
        let fail = |m: String| error(file, format!("mesh `{}`: {m}", spec.name));
        let bytes = files.read_bytes(&source).ok_or_else(|| fail(format!("{source} not found")))?;
        let asset = Arc::new(crate::gltf::parse_glb(&bytes).map_err(|e| fail(format!("{source}: {e}")))?);
        if spec.worn.is_some() {
            if spec.skeleton.is_some() || !spec.bones.is_empty() {
                return Err(fail("a worn mesh moves with the body it is worn on: it takes no `skeleton` or `bones`".into()));
            }
        } else if asset.joints.is_empty() {
            return Err(fail(format!("{source}: no joint for its vertices to follow (a recipe's meshes are bound to bones)")));
        }
        let mut morphs = vec![0.0; asset.morphs.len()];
        for (name, &w) in &spec.morphs {
            let i = asset
                .morph(name)
                .ok_or_else(|| fail(format!("no morph target `{name}` (it has: {})", asset.morphs.join(", "))))?;
            morphs[i] = w;
        }
        for joint in spec.bones.keys() {
            if !asset.joints.iter().any(|j| j.name == *joint) {
                return Err(fail(format!("`bones`: no joint `{joint}` in {source}")));
            }
        }
        let rename = |j: &str| spec.bones.get(j).cloned().unwrap_or_else(|| j.to_string());
        if spec.worn.is_none() && spec.skeleton.unwrap_or(true) {
            let at = asset.joint_positions(&morphs);
            for (joint, at) in asset.joints.iter().zip(at) {
                let name = rename(&joint.name);
                if placed.contains(&name) {
                    continue;
                }
                let parent = joint.parent.map(|p| skeleton.find(&rename(&asset.joints[p].name)).unwrap());
                skeleton.bones.push(Bone { name: name.clone(), parent, at });
                placed.insert(name.clone());
                from_mesh.insert(name, spec.name.clone());
            }
        }
        assets.push((asset, morphs, source));
    }
    for (file, bone) in &specs {
        if let Some(mesh) = from_mesh.get(&bone.name) {
            return Err(error(
                file,
                format!(
                    "bone `{}` comes from mesh `{mesh}`; move it there, or rename the mesh's joint with `bones`",
                    bone.name
                ),
            ));
        }
    }
    let total = specs.len() + placed.len();
    while placed.len() < total {
        let before = placed.len();
        for (file, bone) in &specs {
            if placed.contains(&bone.name) {
                continue;
            }
            let parent = match &bone.parent {
                None => None,
                Some(p) if placed.contains(p) => skeleton.find(p),
                Some(p) if specs.iter().any(|(_, b)| &b.name == p) => continue,
                Some(p) => return Err(error(file, format!("bone `{}`: unknown parent `{p}`", bone.name))),
            };
            let at = match &bone.at {
                Point::Offset(at) => *at,
                Point::Joint(j) | Point::JointOffset { joint: j, .. } => {
                    let offset = if let Point::JointOffset { offset, .. } = &bone.at { *offset } else { V3::ZERO };
                    match skeleton.find(j) {
                        Some(b) => skeleton.bones[b].at + offset,
                        None if specs.iter().any(|(_, b)| &b.name == j) => continue,
                        None => return Err(error(file, format!("bone `{}`: `at` names no bone `{j}`", bone.name))),
                    }
                }
            };
            if bone.slung && parent.is_none() {
                return Err(error(file, format!("bone `{}` is slung but hangs from no `parent`", bone.name)));
            }
            skeleton.bones.push(Bone { name: bone.name.clone(), parent, at });
            placed.insert(bone.name.clone());
        }
        if placed.len() == before {
            return Err(error(path, "bones form a cycle"));
        }
    }
    if skeleton.bones.is_empty() {
        return Err(error(path, "no bones: a model needs at least one"));
    }
    if skeleton.bones.len() > MAX_BONES {
        return Err(error(path, format!("{} bones; at most {MAX_BONES}", skeleton.bones.len())));
    }

    let mut materials: Vec<Material> = Vec::new();
    // Which materials name their own coat (the others take the coat of a mesh material they tint).
    let mut coat_given: Vec<bool> = Vec::new();
    let mut layered = false;
    for (name, (file, m)) in &merged.materials {
        let color =
            hex_linear(&m.color).map_err(|e| error(file, format!("material `{name}`: colour `{}`: {e}", m.color)))?;
        let fail = |e: String| error(file, format!("material `{name}`: {e}"));
        let preset = m.preset.as_deref().map(crate::detail::preset).transpose().map_err(fail)?;
        let detail = match (&m.detail, &preset) {
            (Some(specs), _) => crate::detail::resolve_layers(specs).map_err(fail)?,
            (None, Some(p)) => p.layers(),
            (None, None) => Vec::new(),
        };
        layered |= preset.is_some() || !detail.is_empty();
        let factor = |own: Option<f32>, from_preset: fn(&crate::detail::Preset) -> f32, default: f32| {
            own.or(preset.as_ref().map(from_preset)).unwrap_or(default).clamp(0.0, 1.0)
        };
        let outline = match &m.outline {
            Some(c) => hex_linear(c).map_err(|e| error(file, format!("material `{name}`: outline `{c}`: {e}")))?,
            None => color.map(|c| c * 0.22),
        };
        coat_given.push(m.coat.is_some());
        materials.push(Material {
            name: name.clone(),
            color,
            rim: m.rim.clamp(0.0, 1.0),
            outline,
            outline_width: m.outline_width.max(0.0),
            roughness: factor(m.roughness, |p| p.roughness, 0.8),
            metalness: factor(m.metalness, |p| p.metalness, 0.0),
            subsurface: factor(m.subsurface, |p| p.subsurface, 0.0),
            sheen: factor(m.sheen, |p| p.sheen, 0.0),
            anisotropy: factor(m.anisotropy, |p| p.anisotropy, 0.0),
            coat: m.coat.unwrap_or(0.0).clamp(0.0, 1.0),
            coat_roughness: m.coat_roughness.unwrap_or_else(default_coat_roughness).clamp(0.02, 1.0),
            emissive: m.emissive.max(0.0),
            detail,
        });
    }

    let mut meshes = Vec::new();
    for ((file, spec), (asset, morphs, source)) in merged.meshes.iter().zip(assets) {
        let fail = |m: String| error(file, format!("mesh `{}`: {m}", spec.name));
        let rename = |j: &str| spec.bones.get(j).cloned().unwrap_or_else(|| j.to_string());
        let worn = match &spec.worn {
            None => None,
            Some(body) => {
                let at = merged.meshes.iter().position(|(_, m)| m.name == *body).ok_or_else(|| {
                    fail(format!("worn on `{body}`, which is not a mesh of the recipe"))
                })?;
                if at == meshes.len() || merged.meshes[at].1.worn.is_some() {
                    return Err(fail(format!("worn on `{body}`: gear is worn on a body, not on itself or other gear")));
                }
                Some(at)
            }
        };
        let mut bones = Vec::new();
        for joint in asset.joints.iter().filter(|_| worn.is_none()) {
            let name = rename(&joint.name);
            bones.push(skeleton.find(&name).ok_or_else(|| {
                fail(format!("joint `{name}` is not a bone of the recipe (declare it, or map it with `bones`)"))
            })?);
        }
        for key in spec.materials.keys().chain(spec.textures.keys()).chain(spec.hide.iter().flatten()) {
            if asset.material(key).is_none() {
                let known: Vec<_> = asset.materials.iter().map(|m| m.name.as_str()).collect();
                return Err(fail(format!("no material `{key}` in {source} (it has: {})", known.join(", "))));
            }
        }
        let (mut indices, mut tints, mut textures, mut derived) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let hide = spec.hide.as_deref().unwrap_or_default();
        for m in &asset.materials {
            let target = spec.materials.get(&m.name).cloned().unwrap_or_else(|| m.name.clone());
            let existing = materials.iter().position(|x| x.name == target);
            if hide.contains(&m.name) && existing.is_none() {
                // Never drawn: it takes no slot in the palette (whose size is limited).
                indices.push(None);
                tints.push(None);
                derived.push(false);
                textures.push(None);
                continue;
            }
            let index = match existing {
                Some(i) => {
                    if !coat_given[i] && m.coat > 0.0 {
                        materials[i].coat = m.coat;
                        materials[i].coat_roughness = m.coat_roughness;
                    }
                    i
                }
                None => {
                    let color = [m.base_color[0], m.base_color[1], m.base_color[2]];
                    // Fields this does not name (material properties other recipes may set) keep
                    // their defaults.
                    #[allow(clippy::needless_update)]
                    let material = Material {
                        name: target.clone(),
                        color,
                        rim: default_rim(),
                        outline: color.map(|c| c * 0.22),
                        roughness: m.roughness.clamp(0.0, 1.0),
                        metalness: m.metallic.clamp(0.0, 1.0),
                        subsurface: m.subsurface.clamp(0.0, 1.0),
                        coat: m.coat,
                        coat_roughness: m.coat_roughness,
                        ..Material::default()
                    };
                    coat_given.push(true);
                    materials.push(material);
                    materials.len() - 1
                }
            };
            // A material the recipe defines tints the texture; one made from the mesh is the texture.
            let defined = merged.materials.contains_key(&target);
            tints.push(defined.then(|| materials[index].color));
            derived.push(!defined);
            indices.push(Some(index as u8));
            textures.push(match spec.textures.get(&m.name) {
                Some(image) => {
                    let image = image.clone();
                    let bytes = files.read_bytes(&image).ok_or_else(|| fail(format!("texture {image} not found")))?;
                    Some(EncodedImage { name: image, bytes })
                }
                None => None,
            });
        }
        let hidden = asset.materials.iter().map(|m| hide.contains(&m.name)).collect();
        meshes.push(MeshInstance {
            name: spec.name.clone(),
            file: source,
            asset,
            morphs,
            bones,
            materials: indices,
            tints,
            textures,
            derived,
            hidden,
            cull: match spec.cull {
                None | Some(CullSpec::On(true)) => Some(DEFAULT_CULL_MARGIN),
                Some(CullSpec::On(false)) => None,
                Some(CullSpec::Margin(m)) => Some(m.max(0.0)),
            },
            worn,
            texture_size: spec.texture_size,
            surface: crate::surface::Settings {
                occlusion: spec.occlusion.unwrap_or(0.0).clamp(0.0, 1.0),
                grain: spec.grain.map(|g| (g.scale.max(1e-4), g.depth.max(0.0))),
            },
        });
    }
    if materials.len() > MAX_MATERIALS {
        return Err(error(path, format!("{} materials; at most {MAX_MATERIALS}", materials.len())));
    }

    let ctx = Ctx { skeleton: &skeleton, materials: &materials };
    let mut parts = Vec::new();
    for (index, (file, spec)) in merged.parts.iter().enumerate() {
        let name = spec.name.clone().unwrap_or_else(|| format!("part {index} ({})", spec.bone));
        let fail = |m: String| error(file, format!("part `{name}`: {m}"));
        let detail = crate::detail::resolve_layers(&spec.detail).map_err(fail)?;
        layered |= !detail.is_empty();
        let mut part = ctx.part(spec, &name, false).map_err(fail)?;
        part.file = file.clone();
        part.detail = detail.clone();
        parts.push(part);
        if spec.mirror {
            let mut part = ctx.part(spec, &format!("{name} (mirrored)"), true).map_err(fail)?;
            part.file = file.clone();
            part.detail = detail;
            parts.push(part);
        }
    }

    let mut decals = Vec::new();
    for (file, spec) in &merged.decals {
        let source = join(file, &spec.svg);
        let svg =
            files.read(&source).ok_or_else(|| error(file, format!("decal `{}`: {source} not found", spec.name)))?;
        let fail = |m: String| error(file, format!("decal `{}`: {m}", spec.name));
        decals.push(ctx.decal(spec, &spec.name, svg.clone(), &source, false).map_err(fail)?);
        if spec.mirror {
            let name = format!("{} (mirrored)", spec.name);
            decals.push(ctx.decal(spec, &name, svg, &source, true).map_err(fail)?);
        }
    }
    if decals.len() > MAX_DECALS {
        return Err(error(path, format!("{} decals; at most {MAX_DECALS}", decals.len())));
    }

    let hair = match &merged.hair {
        Some((file, spec)) => {
            Some(crate::hair::resolve(spec, &skeleton, &materials).map_err(|m| error(file, format!("hair: {m}")))?)
        }
        None => None,
    };

    let mut cloth = Vec::new();
    for (file, spec) in &merged.cloth {
        let fail = |m: String| error(file, format!("cloth `{}`: {m}", spec.name));
        let mut piece = ctx.cloth(spec, &spec.name, false).map_err(fail)?;
        piece.file = file.clone();
        cloth.push(piece);
        if spec.mirror {
            let mut piece = ctx.cloth(spec, &format!("{} (mirrored)", spec.name), true).map_err(fail)?;
            piece.file = file.clone();
            cloth.push(piece);
        }
    }

    let keep = match merged.keep {
        Some(spec) => {
            if spec.hair && hair.is_none() {
                return Err(error(path, "`keep`: the recipe has no hair to keep".to_string()));
            }
            if let Some(name) = spec.parts.iter().find(|n| !parts.iter().any(|p| p.name == **n)) {
                return Err(error(path, format!("`keep`: no part is named `{name}`")));
            }
            if !spec.hair && spec.parts.is_empty() {
                return Err(error(path, "`keep` keeps nothing".to_string()));
            }
            Some(Keep { hair: spec.hair, parts: spec.parts })
        }
        None => None,
    };

    let slung: Vec<usize> = specs.iter().filter(|(_, b)| b.slung).filter_map(|(_, b)| skeleton.find(&b.name)).collect();
    let least_strands = merged.far.as_ref().map(|f| f.least_strands()).transpose().map_err(|e| error(path, e))?;
    let scale = merged.scale.unwrap_or(1.0);
    if !(0.1..=10.0).contains(&scale) {
        return Err(error(path, format!("scale {scale} is outside 0.1..10")));
    }
    if scale != 1.0 && (!cloth.is_empty() || !slung.is_empty()) {
        return Err(error(path, "`scale` cannot make cloth or slung gear bigger: they keep lengths of their own"));
    }

    Ok(Model {
        scale,
        hair,
        cloth,
        keep,
        least_strands,
        slung,
        file: path.to_string(),
        name: merged.name.unwrap_or_else(|| path.to_string()),
        resolution,
        skeleton,
        materials,
        parts,
        decals,
        meshes,
        detail: crate::detail::settings(merged.detail.as_ref(), layered).map_err(|e| error(path, e))?,
    })
}

struct Ctx<'a> {
    skeleton: &'a Skeleton,
    materials: &'a [Material],
}

impl Ctx<'_> {
    fn bone(&self, name: &str, mirror: bool) -> Result<usize, String> {
        let name = if mirror { mirror_name(name) } else { name.to_string() };
        self.skeleton.find(&name).ok_or_else(|| format!("unknown bone `{name}`"))
    }

    fn material(&self, name: &str) -> Result<u8, String> {
        self.materials.iter().position(|m| m.name == name).map(|i| i as u8).ok_or_else(|| {
            let known: Vec<_> = self.materials.iter().map(|m| m.name.as_str()).collect();
            format!("unknown material `{name}` (known: {})", known.join(", "))
        })
    }

    fn point(&self, p: &Point, bone: usize, mirror: bool) -> Result<V3, String> {
        let flip = |v: V3| if mirror { v.mirror_x() } else { v };
        let joint = |name: &str| self.bone(name, mirror).map(|b| self.skeleton.bones[b].at);
        Ok(match p {
            Point::Offset(o) => self.skeleton.bones[bone].at + flip(*o),
            Point::Joint(name) => joint(name)?,
            Point::JointOffset { joint: name, offset } => joint(name)? + flip(*offset),
        })
    }

    fn cloth(&self, spec: &crate::cloth::PieceSpec, name: &str, mirror: bool) -> Result<crate::cloth::Piece, String> {
        use crate::cloth::{Panel, PanelSpec, Piece};
        let bone = self.bone(&spec.bone, mirror)?;
        let pt = |p: &Point| self.point(p, bone, mirror);
        let flip = |v: V3| if mirror { v.mirror_x() } else { v };
        let spacing = spec.spacing.unwrap_or(0.04);
        if !(0.01..=0.5).contains(&spacing) {
            return Err("`spacing` must be within 0.01..0.5".into());
        }
        let facing = |f: Option<V3>| {
            let f = flip(f.unwrap_or(V3::Z)).normalize();
            if f == V3::ZERO { Err("`facing` must not be zero".to_string()) } else { Ok(f) }
        };
        let panel = match &spec.shape {
            PanelSpec::Tube { a, b, r, rb, arc, facing: f } => {
                let r = r.pair();
                let rb = rb.map_or(r, |x| x.pair());
                if r.iter().chain(&rb).any(|&x| x <= 0.0) {
                    return Err("tube radii must be > 0".into());
                }
                let (a, b) = (pt(a)?, pt(b)?);
                if (b - a).length() < spacing * 0.5 {
                    return Err("tube `a` and `b` are too close".into());
                }
                let arc = match arc {
                    Some([from, to]) => {
                        if (to - from).abs() < 1.0 || (to - from).abs() > 360.0 {
                            return Err("`arc` must span 1..360 degrees".into());
                        }
                        // Mirrored: angles towards the model's left turn to its right.
                        let (from, to) = if mirror { (-to, -from) } else { (*from, *to) };
                        Some([from.to_radians(), to.to_radians()])
                    }
                    None => None,
                };
                Panel::Tube { a, b, r, rb, arc, facing: facing(*f)? }
            }
            PanelSpec::Strip { along, width, width_end, facing: f } => {
                if along.len() < 2 {
                    return Err("a strip needs at least two points `along`".into());
                }
                if *width <= 0.0 || width_end.is_some_and(|w| w <= 0.0) {
                    return Err("strip widths must be > 0".into());
                }
                let along = along.iter().map(pt).collect::<Result<Vec<_>, _>>()?;
                Panel::Strip { along, width: *width, width_end: width_end.unwrap_or(*width), facing: facing(*f)? }
            }
        };
        Ok(Piece {
            name: name.to_string(),
            bone,
            material: self.material(&spec.material)?,
            panel,
            spacing,
            pin: spec.pin.unwrap_or(0.0).max(0.0),
            params: spec.params()?,
            file: String::new(),
        })
    }

    fn part(&self, spec: &PartSpec, name: &str, mirror: bool) -> Result<Part, String> {
        let bone = self.bone(&spec.bone, mirror)?;
        let pt = |p: &Point| self.point(p, bone, mirror);
        let positive = |what: &str, v: f32| if v > 0.0 { Ok(v) } else { Err(format!("{what} must be > 0")) };
        let shape = match &spec.shape {
            ShapeSpec::Sphere { c, r } => Shape::Sphere { c: pt(c)?, r: positive("r", *r)? },
            ShapeSpec::Ellipsoid { c, r } => {
                positive("r", r.x.min(r.y).min(r.z))?;
                Shape::Ellipsoid { c: pt(c)?, r: *r }
            }
            ShapeSpec::Capsule { a, b, r, rb } => {
                Shape::RoundCone { a: pt(a)?, b: pt(b)?, ra: positive("r", *r)?, rb: positive("rb", rb.unwrap_or(*r))? }
            }
            ShapeSpec::Box { c, half, round } => {
                positive("half", half.x.min(half.y).min(half.z))?;
                Shape::Box { c: pt(c)?, half: *half, round: round.clamp(0.0, half.x.min(half.y).min(half.z)) }
            }
            ShapeSpec::Cylinder { a, b, r, round } => {
                Shape::Cylinder { a: pt(a)?, b: pt(b)?, r: positive("r", *r)?, round: round.clamp(0.0, *r) }
            }
            ShapeSpec::Torus { c, major, minor } => {
                Shape::Torus { c: pt(c)?, major: positive("major", *major)?, minor: positive("minor", *minor)? }
            }
        };
        let rotation = match spec.rotate {
            Some(r) => {
                let r = if mirror { V3::new(r.x, -r.y, -r.z) } else { r };
                Quat::from_euler(r.x.to_radians(), r.y.to_radians(), r.z.to_radians())
            }
            None => Quat::IDENTITY,
        };
        let material = spec.material.as_deref().map(|m| self.material(m)).transpose()?;
        if material.is_none() && matches!(spec.op, Op::Add | Op::Paint) {
            return Err("needs a `material`".into());
        }
        if spec.blend < 0.0 {
            return Err("blend must be >= 0".into());
        }
        if let Some(offset) = spec.skin {
            if spec.op != Op::Add || spec.shell.is_some() || spec.collider {
                return Err("`skin` is for an `add` part (no `shell`, not a `collider`)".into());
            }
            if !(0.0..=crate::skin::MAX_OFFSET).contains(&offset) {
                return Err(format!("`skin` must be 0..{} m", crate::skin::MAX_OFFSET));
            }
        }
        if spec.collider {
            if spec.op != Op::Add || spec.shell.is_some() || spec.clip.is_some() {
                return Err("a `collider` must be a solid `add` part (no `shell`, no `clip`)".into());
            }
            if matches!(spec.shape, ShapeSpec::Torus { .. }) {
                return Err("a torus cannot be a `collider` (use a capsule or a box)".into());
            }
        }
        Ok(Part {
            name: name.to_string(),
            bone,
            shape,
            rotation,
            material,
            op: spec.op,
            blend: spec.blend,
            shell: spec.shell.filter(|t| *t > 0.0),
            skin: spec.skin,
            file: String::new(),
            detail: Vec::new(),
            collider: spec.collider,
            clip: match &spec.clip {
                Some(clip) => {
                    if clip.half.x.min(clip.half.y).min(clip.half.z) <= 0.0 {
                        return Err("clip half extents must be > 0".into());
                    }
                    Some((self.point(&clip.c, bone, mirror)?, clip.half))
                }
                None => None,
            },
        })
    }

    fn decal(&self, spec: &DecalSpec, name: &str, svg: String, source: &str, mirror: bool) -> Result<Decal, String> {
        let bone = self.bone(&spec.bone, mirror)?;
        let flip = |v: V3| if mirror { v.mirror_x() } else { v };
        let facing = flip(spec.facing).normalize();
        if facing == V3::ZERO {
            return Err("`facing` must not be zero".into());
        }
        // Make `up` perpendicular to `facing`, then right = up × facing (seen from the front).
        let raw_up = flip(spec.up);
        let up = (raw_up - facing * raw_up.dot(facing)).normalize();
        if up == V3::ZERO {
            return Err("`up` must not be parallel to `facing`".into());
        }
        let right = up.cross(facing);
        let mut mask = 0u32;
        for m in &spec.materials {
            mask |= 1 << self.material(m)?;
        }
        if spec.materials.is_empty() {
            mask = u32::MAX;
        }
        if spec.size[0] <= 0.0 || spec.size[1] <= 0.0 || spec.depth <= 0.0 {
            return Err("size and depth must be > 0".into());
        }
        Ok(Decal {
            name: name.to_string(),
            svg,
            source: source.to_string(),
            bone,
            origin: self.point(&spec.at, bone, mirror)?,
            facing,
            up,
            right,
            size: spec.size,
            depth: spec.depth,
            materials: mask,
            pixels: spec.pixels.clamp(16, 1024),
            flip: mirror,
        })
    }
}
