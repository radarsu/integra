//! The skinned surface of a character an effect plays on, for its emitters to spawn from
//! (`integra_vfx`'s `"shape": { "body": ... }`): an aura clinging to the body, flames running over
//! it, chakra streaming from the limbs.
//!
//! - **Kept once a model** ([`BodySurface::of`]): its skin's triangles (not its hair's) with each
//!   corner's rest position, normal and bone weights, at most [`MOST_TRIANGLES`] of them (every so
//!   many, evenly over the mesh), each triangle's share of the area, and for each bone the
//!   triangles it moves most (with those of the bones under it: a hand's are its fingers' too).
//!   A few hundred kilobytes, kept after the model's own vertices are dropped (a client keeps
//!   only what animating needs).
//! - **Posed a frame** ([`BodySurface::posed`]): with the model's skinning as last posed (the
//!   same rest-to-posed transforms the GPU skins it by, `ModelInstance::bones`) and its
//!   transform, a point is picked area-weighted over the whole skin or over named bones' and
//!   skinned on the CPU, its three corners blended by their weights and laid across the triangle
//!   ([`PosedBody::surface`]). The picture's skinning blends about optimised centres of rotation,
//!   this one linearly: a few millimetres apart at a bent joint, under any particle.
//!
//! Sampling the skin the GPU already skinned would spare the CPU this; it is done here because it
//! is also what a renderer without compute needs, and an effect spawns at most a few hundred
//! points a frame.

use integra_model::{Baked, Rigid, V3};

/// The most triangles of a model's skin kept to spawn from.
pub const MOST_TRIANGLES: usize = 6000;

/// One corner of a kept triangle: its rest position and normal, model space, and its bones.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Corner {
    position: [f32; 3],
    normal: [f32; 3],
    joints: [u8; 4],
    weights: [f32; 4],
}

/// A model's skin, kept to spawn from (see the module docs).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BodySurface {
    corners: Vec<[Corner; 3]>,
    /// Each triangle's area summed with those before it.
    areas: Vec<f32>,
    /// By bone: the triangles it (or a bone under it) moves most, and their areas summed.
    regions: Vec<(Vec<u32>, Vec<f32>)>,
    bones: Vec<String>,
}

fn area(c: &[Corner; 3]) -> f32 {
    let [a, b, d] = c.map(|c| V3::from(c.position));
    (b - a).cross(d - a).length() * 0.5
}

fn picked(cumulative: &[f32], u: f32) -> Option<usize> {
    let total = *cumulative.last()?;
    if !(total > 0.0) {
        return None;
    }
    let at = u.clamp(0.0, 0.999_999) * total;
    Some(cumulative.partition_point(|&c| c <= at).min(cumulative.len() - 1))
}

impl BodySurface {
    /// `baked`'s skin (its vertices and indices still there: read before a client drops them).
    pub fn of(baked: &Baked) -> BodySurface {
        let skin = |i: u32| baked.vertices[i as usize].material & integra_model::bake::HAIR == 0;
        let triangles: Vec<[u32; 3]> =
            baked.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).filter(|t| t.iter().all(|&i| skin(i))).collect();
        let stride = triangles.len().div_ceil(MOST_TRIANGLES).max(1);
        let corner = |i: u32| {
            let v = &baked.vertices[i as usize];
            Corner {
                position: v.position,
                normal: v.normal,
                joints: v.joints,
                weights: v.weights.map(|w| w as f32 / 255.0),
            }
        };
        let corners: Vec<[Corner; 3]> = triangles.iter().step_by(stride).map(|t| t.map(corner)).collect();
        let mut sum = 0.0;
        let areas = corners.iter().map(|c| {
            sum += area(c);
            sum
        });
        let areas: Vec<f32> = areas.collect();
        let skeleton = &baked.skeleton.bones;
        // Whether bone `b` is `of` or under it.
        let under = |mut b: usize, of: usize| loop {
            if b == of {
                return true;
            }
            match skeleton.get(b).and_then(|bone| bone.parent) {
                Some(parent) => b = parent,
                None => return false,
            }
        };
        let most = |c: &[Corner; 3]| {
            // The bone weighing most over its corners together.
            let mut weights: Vec<(u8, f32)> = Vec::new();
            for corner in c {
                for (j, w) in corner.joints.iter().zip(corner.weights) {
                    match weights.iter_mut().find(|(b, _)| b == j) {
                        Some((_, total)) => *total += w,
                        None => weights.push((*j, w)),
                    }
                }
            }
            weights.into_iter().max_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |(b, _)| b as usize)
        };
        let owners: Vec<usize> = corners.iter().map(most).collect();
        let regions = (0..skeleton.len())
            .map(|bone| {
                let mut sum = 0.0;
                let (tris, areas): (Vec<u32>, Vec<f32>) = owners
                    .iter()
                    .enumerate()
                    .filter(|(_, owner)| under(**owner, bone))
                    .map(|(t, _)| {
                        sum += area(&corners[t]);
                        (t as u32, sum)
                    })
                    .unzip();
                (tris, areas)
            })
            .collect();
        BodySurface { corners, areas, regions, bones: skeleton.iter().map(|b| b.name.clone()).collect() }
    }

    /// Whether it has any skin to spawn from.
    pub fn is_empty(&self) -> bool {
        self.corners.is_empty()
    }

    /// The bytes it keeps.
    pub fn bytes(&self) -> usize {
        self.corners.len() * size_of::<[Corner; 3]>()
            + self.areas.len() * 4
            + self.regions.iter().map(|(t, a)| t.len() * 4 + a.len() * 4).sum::<usize>()
    }

    /// It posed by `bones` (rest-pose model space to posed model space, one per bone: the
    /// model instance's skinning) and placed by `transform` (model space to world, column-major).
    /// Each bone's transform is turned into one matrix from rest-pose model space to the world
    /// here, once (a bone missing from `bones` stays put).
    pub fn posed(&self, bones: &[Rigid], transform: [[f32; 4]; 4]) -> PosedBody<'_> {
        let t = transform;
        let place = |v: [f32; 3], w: f32| -> [f32; 3] {
            std::array::from_fn(|r| t[0][r] * v[0] + t[1][r] * v[1] + t[2][r] * v[2] + t[3][r] * w)
        };
        let joints = (0..self.bones.len().max(bones.len()))
            .map(|j| {
                let bone = bones.get(j).copied().unwrap_or(Rigid::IDENTITY);
                let axis = |a: V3| {
                    let r = bone.rotation.rotate(a);
                    place([r.x, r.y, r.z], 0.0)
                };
                let o = bone.translation;
                [
                    axis(V3::new(1.0, 0.0, 0.0)),
                    axis(V3::new(0.0, 1.0, 0.0)),
                    axis(V3::new(0.0, 0.0, 1.0)),
                    place([o.x, o.y, o.z], 1.0),
                ]
            })
            .collect();
        PosedBody { surface: self, joints }
    }
}

/// A [`BodySurface`] as it stands this frame (see the module docs).
#[derive(Clone)]
pub struct PosedBody<'a> {
    surface: &'a BodySurface,
    /// By bone: rest-pose model space to the world (its three axes, then where its origin goes).
    joints: Vec<[[f32; 3]; 4]>,
}

impl PosedBody<'_> {
    /// The bone named `name`, if the model has one.
    pub fn bone(&self, name: &str) -> Option<u32> {
        self.surface.bones.iter().position(|b| b == name).map(|i| i as u32)
    }

    /// A point on its skin picked by three numbers 0..1, evenly by area over the whole skin (no
    /// `bones`) or over the skin the bones named move (with the bones under them): where it is in
    /// the world now and its outward normal. None where there is no such skin.
    pub fn surface(&self, pick: [f32; 3], bones: &[u32]) -> Option<([f32; 3], [f32; 3])> {
        let s = self.surface;
        let triangle = if bones.is_empty() {
            picked(&s.areas, pick[0])?
        } else {
            // Which bone's skin, by how much of it there is, then where on it (two passes over the
            // bones named, nothing allocated: this runs for every particle of a body emitter).
            let area_of =
                |b: &u32| s.regions.get(*b as usize).and_then(|(_, areas)| areas.last().copied()).unwrap_or(0.0);
            let total: f32 = bones.iter().map(area_of).sum();
            if !(total > 0.0) {
                return None;
            }
            let at = pick[0].clamp(0.0, 0.999_999) * total;
            let mut before = 0.0;
            let mut chosen = None;
            for b in bones {
                let area = area_of(b);
                if area > 0.0 && at < before + area {
                    chosen = Some((*b, (at - before) / area));
                    break;
                }
                before += area;
            }
            let (bone, within) = chosen?;
            let region = &s.regions[bone as usize];
            region.0[picked(&region.1, within.clamp(0.0, 1.0))?] as usize
        };
        let corners = &s.corners[triangle];
        // Even over the triangle.
        let (mut u, mut v) = (pick[1], pick[2]);
        if u + v > 1.0 {
            (u, v) = (1.0 - u, 1.0 - v);
        }
        let weights = [1.0 - u - v, u, v];
        // Skinning is linear: the corners' rest positions and normals, weighted by where the point
        // lies and by their bones, are summed bone by bone, and each bone's sum placed once.
        let mut sums: [(u8, [f32; 3], [f32; 3], f32); 12] = [(0, [0.0; 3], [0.0; 3], 0.0); 12];
        let mut used = 0;
        for (corner, w) in corners.iter().zip(weights) {
            for (j, bw) in corner.joints.iter().zip(corner.weights) {
                let k = w * bw;
                if k <= 0.0 {
                    continue;
                }
                let slot = match sums[..used].iter().position(|s| s.0 == *j) {
                    Some(slot) => slot,
                    None => {
                        sums[used].0 = *j;
                        used += 1;
                        used - 1
                    }
                };
                let sum = &mut sums[slot];
                for i in 0..3 {
                    sum.1[i] += corner.position[i] * k;
                    sum.2[i] += corner.normal[i] * k;
                }
                sum.3 += k;
            }
        }
        let (mut position, mut normal, mut total) = ([0.0f32; 3], [0.0f32; 3], 0.0);
        for (j, p, n, k) in &sums[..used] {
            let m = self.joints.get(*j as usize)?;
            for r in 0..3 {
                position[r] += m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r] * k;
                normal[r] += m[0][r] * n[0] + m[1][r] * n[1] + m[2][r] * n[2];
            }
            total += k;
        }
        if !(total > 0.0) {
            return None;
        }
        let length = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt().max(1e-9);
        Some((position.map(|x| x / total), normal.map(|x| x / length)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use integra_model::Quat;
    use integra_model::bake::Vertex;
    use integra_model::recipe::{Bone, Skeleton};

    /// Two triangles: one on the hips (bone 0) at the origin, one on the hand (bone 2, under the
    /// arm, bone 1) a metre up.
    fn body() -> Baked {
        let vertex = |p: [f32; 3], joint: u8| Vertex {
            position: p,
            normal: [0.0, 0.0, 1.0],
            joints: [joint, 0, 0, 0],
            weights: [255, 0, 0, 0],
            ..Vertex::default()
        };
        let mut baked = cast_skeleton();
        baked.vertices = vec![
            vertex([0.0, 0.0, 0.0], 0),
            vertex([0.1, 0.0, 0.0], 0),
            vertex([0.0, 0.1, 0.0], 0),
            vertex([0.0, 1.0, 0.0], 2),
            vertex([0.1, 1.0, 0.0], 2),
            vertex([0.0, 1.1, 0.0], 2),
        ];
        baked.indices = vec![0, 1, 2, 3, 4, 5];
        baked
    }

    fn cast_skeleton() -> Baked {
        let bone = |name: &str, parent: Option<usize>| Bone { name: name.into(), parent, at: V3::ZERO };
        let skeleton = Skeleton { bones: vec![bone("hips", None), bone("arm", Some(0)), bone("hand", Some(1))] };
        Baked {
            name: "body".into(),
            vertices: Vec::new(),
            indices: Vec::new(),
            skeleton,
            materials: Vec::new(),
            atlas: integra_model::Atlas::empty(),
            textures: None,
            decal_rects: Vec::new(),
            bounds: (V3::ZERO, V3::ZERO),
            cloth: None,
            groom: None,
            slings: Vec::new(),
            far: None,
            report: Default::default(),
        }
    }

    const IDENTITY: [[f32; 4]; 4] =
        [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

    /// What a crowd's auras cost the main thread a frame: 20 bodies of 6000 kept triangles over three
    /// bones, each spawning the ~130 particles alive of `eight-gates-aura` at `high` (half on its
    /// whole skin, half on named bones). Prints the time; run by name with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn a_crowd_of_auras_costs_little_a_frame() {
        let mut baked = cast_skeleton();
        let joint = |k: usize| (k % 3) as u8;
        for k in 0..18_000 {
            let a = k as f32 * 0.37;
            baked.vertices.push(Vertex {
                position: [a.sin() * 0.2, (k as f32 / 18_000.0) * 1.8, a.cos() * 0.15],
                normal: [a.sin(), 0.0, a.cos()],
                joints: [joint(k / 3), joint(k / 3 + 1), 0, 0],
                weights: [180, 75, 0, 0],
                ..Vertex::default()
            });
        }
        baked.indices = (0..18_000).collect();
        let surface = BodySurface::of(&baked);
        let bones = [Rigid::IDENTITY; 3];
        let posed = surface.posed(&bones, IDENTITY);
        let named = [posed.bone("arm").unwrap(), posed.bone("hand").unwrap()];
        let frames = 200;
        let start = std::time::Instant::now();
        let mut sum = 0.0;
        for f in 0..frames {
            for body in 0..20 {
                for k in 0..130u32 {
                    let h = |s: u32| {
                        ((k.wrapping_mul(2_654_435_761) ^ (s + body * 7 + f * 13).wrapping_mul(40_503)) % 10_007) as f32
                            / 10_007.0
                    };
                    let on: &[u32] = if k % 2 == 0 { &[] } else { &named };
                    if let Some((p, _)) = posed.surface([h(1), h(2), h(3)], on) {
                        sum += p[1];
                    }
                }
            }
        }
        let per_frame = start.elapsed().as_secs_f64() * 1000.0 / frames as f64;
        println!("20 auras, 2600 body samples: {per_frame:.3} ms a frame (checksum {sum:.1})");
        assert!(per_frame < 5.0);
    }

    #[test]
    fn a_point_on_named_bones_lies_on_their_skin_as_posed() {
        let baked = body();
        let surface = BodySurface::of(&baked);
        // The hand lifted half a metre and turned a quarter about up.
        let lifted = Rigid::new(
            Quat::from_axis_angle(V3::new(0.0, 1.0, 0.0), std::f32::consts::FRAC_PI_2),
            V3::new(0.0, 0.5, 0.0),
        );
        let bones = [Rigid::IDENTITY, Rigid::IDENTITY, lifted];
        let posed = surface.posed(&bones, IDENTITY);
        let arm = posed.bone("arm").expect("an arm");
        for k in 0..20 {
            let pick = [k as f32 / 20.0, 0.3, 0.4];
            // The arm's skin is its hand's: up where the hand was lifted, its normal turned with it.
            let (p, n) = posed.surface(pick, &[arm]).expect("skin under the arm");
            assert!(p[1] > 1.45 && p[1] < 1.65, "{p:?}");
            assert!((n[0] - 1.0).abs() < 1e-4, "{n:?}");
            // The whole skin: on the hips or on the lifted hand.
            let (p, _) = posed.surface(pick, &[]).expect("skin");
            assert!(p[1] < 0.11 || p[1] > 1.45, "{p:?}");
        }
        // A bone with no skin of its own or under it has none to spawn from.
        assert!(posed.surface([0.5; 3], &[99]).is_none());
    }
}
