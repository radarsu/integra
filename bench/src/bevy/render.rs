//! Bevy's side of the `render.*` cases: `bevy_camera`'s visibility test, as `check_visibility`
//! runs it per entity, and for a shadowed frame as `check_dir_light_mesh_visibility` runs it per
//! cascade; and `bevy_light`'s CPU clustering for `render.lights*`. Sorting transparent items is
//! bevy_render's (its sorted render phases), which is outside the headless subset this arena
//! builds, so `render.particles` has no Bevy side.

use bevy_camera::primitives::{Aabb, Frustum, Sphere};
use bevy_camera::{CameraProjection, PerspectiveProjection};
use bevy_ecs::entity::Entity;
use bevy_ecs::world::World;
use bevy_math::{Affine3A, Mat4, UVec2, UVec3, Vec2, Vec3, Vec3A, Vec3Swizzles as _, Vec4, Vec4Swizzles as _, ops};
use bevy_shape::{HalfSpace, ViewFrustum};
use bevy_transform::components::{GlobalTransform, Transform};
use serde_json::{Value, json};

use crate::cases::render::{CAMERA, LIGHT_CAMERA, MESHES, PICTURE, lamps, light_grid};
use crate::cases::render::{scatter, shadowed};
use crate::{Workload, param};

pub fn workload(id: &str, p: &Value) -> Option<Box<dyn Workload>> {
    Some(match id {
        "render.cull" => Box::new(Cull::new(param(p, "instances"))),
        "render.cull_shadowed" | "render.cull_shadowed_retained" => Box::new(Shadowed::new(param(p, "instances"))),
        "render.lights" | "render.lights_1024" => {
            Box::new(Clustering::new(param(p, "lights"), param(p, "reach") as f32))
        }
        _ => return None,
    })
}

/// The same instances as integra's side, each with its `GlobalTransform`, grouped by mesh (one
/// `Aabb` per mesh, as Bevy computes it from the mesh's positions).
struct Cull {
    camera: GlobalTransform,
    projection: PerspectiveProjection,
    batches: Vec<(Aabb, Vec<GlobalTransform>)>,
    visible: Vec<u32>,
}

impl Cull {
    fn new(n: usize) -> Cull {
        let mut batches: Vec<(Aabb, Vec<GlobalTransform>)> = MESHES
            .iter()
            .map(|m| {
                (Aabb { center: Vec3A::from_array(m.center), half_extents: Vec3A::from_array(m.half) }, Vec::new())
            })
            .collect();
        for (mesh, t) in scatter(n) {
            let matrix = bevy_math::Mat4::from_cols_array_2d(&t);
            batches[mesh].1.push(GlobalTransform::from(matrix));
        }
        let camera = Transform::from_translation(Vec3::from_array(CAMERA.eye))
            .looking_at(Vec3::from_array(CAMERA.target), Vec3::Y);
        let projection = PerspectiveProjection {
            fov: CAMERA.fov_y,
            aspect_ratio: CAMERA.aspect,
            near: CAMERA.near,
            far: CAMERA.far,
            ..Default::default()
        };
        Cull { camera: GlobalTransform::from(camera), projection, batches, visible: Vec::with_capacity(n) }
    }
}

impl Workload for Cull {
    fn run(&mut self) -> f64 {
        // `update_frusta`, then `check_visibility`'s test for each entity with an `Aabb`.
        let frustum: Frustum = self.projection.compute_frustum(&self.camera);
        self.visible.clear();
        let mut index = 0u32;
        for (aabb, transforms) in &self.batches {
            for transform in transforms {
                let world_from_local = transform.affine();
                let sphere = Sphere {
                    center: world_from_local.transform_point3a(aabb.center),
                    radius: transform.radius_vec3a(aabb.half_extents),
                };
                if frustum.intersects_sphere(&sphere, false)
                    && frustum.intersects_obb(aabb, &world_from_local, true, false)
                {
                    self.visible.push(index);
                }
                index += 1;
            }
        }
        self.visible.len() as f64
    }
}

/// A frame with sun shadows: the camera's test (as in `render.cull`), then each cascade's
/// (`check_dir_light_mesh_visibility`: the oriented box against the cascade's frustum), each
/// entity a view sees pushed to that view's list. The cascades are integra's caster prisms (the
/// same volumes), tested on all six planes where Bevy's own skip their near plane.
struct Shadowed {
    cull: Cull,
    cascades: Vec<Frustum>,
    lists: Vec<Vec<u32>>,
}

impl Shadowed {
    fn new(n: usize) -> Shadowed {
        let cascades: Vec<Frustum> = shadowed()[1..]
            .iter()
            .map(|v| Frustum(ViewFrustum { half_spaces: v.planes().map(|p| HalfSpace::new(Vec4::from_array(p))) }))
            .collect();
        Shadowed { cull: Cull::new(n), lists: vec![Vec::new(); cascades.len()], cascades }
    }
}

impl Workload for Shadowed {
    fn run(&mut self) -> f64 {
        let frustum: Frustum = self.cull.projection.compute_frustum(&self.cull.camera);
        self.cull.visible.clear();
        for list in &mut self.lists {
            list.clear();
        }
        let mut index = 0u32;
        for (aabb, transforms) in &self.cull.batches {
            for transform in transforms {
                let world_from_local: Affine3A = transform.affine();
                let sphere = Sphere {
                    center: world_from_local.transform_point3a(aabb.center),
                    radius: transform.radius_vec3a(aabb.half_extents),
                };
                if frustum.intersects_sphere(&sphere, false)
                    && frustum.intersects_obb(aabb, &world_from_local, true, false)
                {
                    self.cull.visible.push(index);
                }
                for (cascade, list) in self.cascades.iter().zip(&mut self.lists) {
                    if cascade.intersects_obb(aabb, &world_from_local, true, true) {
                        list.push(index);
                    }
                }
                index += 1;
            }
        }
        (self.cull.visible.len() + self.lists.iter().map(Vec::len).sum::<usize>()) as f64
    }
}

// ---- clustering (bevy_light 0.20.1, cluster/assign.rs and cluster/mod.rs) --------------------

const NDC_MIN: Vec2 = Vec2::NEG_ONE;
const NDC_MAX: Vec2 = Vec2::ONE;
const VEC2_HALF: Vec2 = Vec2::splat(0.5);
const VEC2_HALF_NEGATIVE_Y: Vec2 = Vec2::new(0.5, -0.5);

/// `ClusterableObjectAssignmentData` for a point light.
struct Object {
    entity: Entity,
    transform: GlobalTransform,
    range: f32,
}

/// `ClusterableObjectCounts`.
#[derive(Clone, Default)]
struct Counts {
    point_lights: u32,
    _spot_lights: u32,
    _rect_lights: u32,
    _reflection_probes: u32,
    _irradiance_volumes: u32,
    _decals: u32,
}

/// `ObjectsInClusterCpu`.
#[derive(Clone, Default)]
struct InCluster {
    clusterables: Vec<Entity>,
    counts: Counts,
}

/// `assign_objects_to_clusters` (the Iterative Sphere Refinement of Persson's *Practical
/// Clustered Shading*), transcribed from `bevy_light` 0.20.1's `cluster/assign.rs` for one
/// perspective camera and point lights: the system is `pub(crate)`, so it cannot be called from
/// here. Left out is only what does not apply: the ECS queries (the lights arrive as a slice),
/// render layers, the other kinds of clusterable object and the orthographic branches; every
/// step a point light takes is kept. The grid is integra's (its tiles over a 1080p picture, its
/// slices to where integra's end), and a light out of the lamps' reach is skipped where Bevy
/// collects its lights, as integra's frame does not list it.
struct Clustering {
    /// The lights as their query hands them: entity, transform, range.
    lights: Vec<(Entity, GlobalTransform, f32)>,
    camera_transform: GlobalTransform,
    clip_from_view: Mat4,
    frustum: Frustum,
    screen_size: UVec2,
    requested: UVec3,
    first_slice_depth: f32,
    far_z: f32,
    /// How far the lamps reach, metres.
    reach: f32,
    // Locals and the `Clusters` component, kept between frames as Bevy keeps them.
    objects: Vec<Object>,
    cluster_aabb_spheres: Vec<Option<Sphere>>,
    clusters: Vec<InCluster>,
    dimensions: UVec3,
    total: usize,
}

impl Clustering {
    fn new(n: usize, reach: f32) -> Clustering {
        let mut world = World::new();
        let c = &LIGHT_CAMERA;
        let lights = lamps(n)
            .iter()
            .map(|l| {
                (world.spawn_empty().id(), GlobalTransform::from_translation(Vec3::from_array(l.position)), l.radius)
            })
            .collect();
        let camera_transform = GlobalTransform::from(
            Transform::from_translation(Vec3::from_array(c.eye)).looking_at(Vec3::from_array(c.target), Vec3::Y),
        );
        let projection = PerspectiveProjection {
            fov: c.fov_y,
            aspect_ratio: c.aspect,
            near: c.near,
            far: c.far,
            ..Default::default()
        };
        Clustering {
            lights,
            frustum: projection.compute_frustum(&camera_transform),
            clip_from_view: projection.get_clip_from_view(),
            camera_transform,
            screen_size: UVec2::from_array(PICTURE),
            requested: UVec3::from_array(integra_render::CLUSTERS),
            first_slice_depth: 1.0,
            far_z: light_grid(reach).far(),
            reach,
            objects: Vec::new(),
            cluster_aabb_spheres: Vec::new(),
            clusters: Vec::new(),
            dimensions: UVec3::ZERO,
            total: 0,
        }
    }

    /// `assign_objects_to_clusters` for this one camera: returns the lights in its view.
    fn assign(&mut self) -> usize {
        // Collect the clusterable objects (each visible: `ViewVisibility` set), those in reach.
        let eye = self.camera_transform.translation();
        self.objects.clear();
        self.objects.extend(
            self.lights
                .iter()
                .filter(|(_, transform, _)| transform.translation().distance_squared(eye) < self.reach * self.reach)
                .map(|(entity, transform, range)| Object {
                    entity: *entity,
                    transform: GlobalTransform::from_translation(transform.translation()),
                    range: *range,
                }),
        );

        let camera_transform = &self.camera_transform;
        let screen_size = self.screen_size;
        let requested_cluster_dimensions = self.requested;
        let world_from_view = camera_transform.affine();
        let view_from_world_scale = camera_transform.compute_transform().scale.recip();
        let view_from_world_scale_max = view_from_world_scale.abs().max_element();
        let view_from_world = Mat4::from(world_from_view.inverse());
        let is_orthographic = self.clip_from_view.w_axis.w == 1.0;
        debug_assert!(!is_orthographic);
        let first_slice_depth = self.first_slice_depth * view_from_world_scale.z;
        let far_z = self.far_z.max(first_slice_depth);
        let cluster_factors =
            calculate_cluster_factors(first_slice_depth, far_z, requested_cluster_dimensions.z as f32, is_orthographic);

        // Clusters::update
        let tile_size =
            (screen_size.as_vec2() / requested_cluster_dimensions.xy().as_vec2()).ceil().as_uvec2().max(UVec2::ONE);
        self.dimensions = (screen_size.as_vec2() / tile_size.as_vec2())
            .ceil()
            .as_uvec2()
            .extend(requested_cluster_dimensions.z)
            .max(UVec3::ONE);
        let dimensions = self.dimensions;

        let view_from_clip = self.clip_from_view.inverse();
        let cluster_count = (dimensions.x * dimensions.y * dimensions.z) as usize;
        // Clusters::reset_for_new_frame
        for c in self.clusters.iter_mut() {
            c.clusterables.clear();
            c.counts = Counts::default();
        }
        self.clusters.resize_with(cluster_count, InCluster::default);

        let (mut total_cluster_index_count, mut farthest_z) = (0, 0.0f32);
        let view_from_world_row_2 = view_from_world.row(2);

        self.cluster_aabb_spheres.clear();
        self.cluster_aabb_spheres.extend(core::iter::repeat_n(None, cluster_count));

        let mut x_planes = Vec::with_capacity(dimensions.x as usize + 1);
        let mut y_planes = Vec::with_capacity(dimensions.y as usize + 1);
        let mut z_planes = Vec::with_capacity(dimensions.z as usize + 1);
        let x_slices = dimensions.x as f32;
        for x in 0..=dimensions.x {
            let x_proportion = x as f32 / x_slices;
            let x_pos = x_proportion * 2.0 - 1.0;
            let nb = clip_to_view(view_from_clip, Vec4::new(x_pos, -1.0, 1.0, 1.0)).xyz();
            let nt = clip_to_view(view_from_clip, Vec4::new(x_pos, 1.0, 1.0, 1.0)).xyz();
            let normal = nb.cross(nt);
            let d = nb.dot(normal);
            x_planes.push(HalfSpace::new(normal.extend(d)));
        }
        let y_slices = dimensions.y as f32;
        for y in 0..=dimensions.y {
            let y_proportion = 1.0 - y as f32 / y_slices;
            let y_pos = y_proportion * 2.0 - 1.0;
            let nl = clip_to_view(view_from_clip, Vec4::new(-1.0, y_pos, 1.0, 1.0)).xyz();
            let nr = clip_to_view(view_from_clip, Vec4::new(1.0, y_pos, 1.0, 1.0)).xyz();
            let normal = nr.cross(nl);
            let d = nr.dot(normal);
            y_planes.push(HalfSpace::new(normal.extend(d)));
        }
        let z_slices = dimensions.z;
        for z in 0..=z_slices {
            let view_z = z_slice_to_view_z(first_slice_depth, far_z, z_slices, z, is_orthographic);
            let normal = -Vec3::Z;
            let d = view_z * normal.z;
            z_planes.push(HalfSpace::new(normal.extend(d)));
        }

        let mut visible = 0;
        for clusterable_object in &self.objects {
            let clusterable_object_sphere =
                Sphere { center: clusterable_object.transform.translation_vec3a(), radius: clusterable_object.range };
            if !self.frustum.intersects_sphere(&clusterable_object_sphere, true) {
                continue;
            }
            visible += 1;
            let (aabb_min, aabb_max) = cluster_space_clusterable_object_aabb(
                view_from_world,
                view_from_world_scale,
                self.clip_from_view,
                &clusterable_object_sphere,
            );
            let min_cluster =
                ndc_position_to_cluster(dimensions, cluster_factors, is_orthographic, aabb_min, aabb_min.z);
            let max_cluster =
                ndc_position_to_cluster(dimensions, cluster_factors, is_orthographic, aabb_max, aabb_max.z);
            let (min_cluster, max_cluster) = (min_cluster.min(max_cluster), min_cluster.max(max_cluster));

            let view_clusterable_object_sphere = Sphere {
                center: Vec3A::from_vec4(view_from_world * clusterable_object_sphere.center.extend(1.0)),
                radius: clusterable_object_sphere.radius * view_from_world_scale_max,
            };
            let this_object_far_z = -view_from_world_row_2.dot(clusterable_object.transform.translation().extend(1.0))
                + clusterable_object.range * view_from_world_scale.z;
            farthest_z = farthest_z.max(this_object_far_z);

            let clusterable_object_center_clip =
                self.clip_from_view * view_clusterable_object_sphere.center.extend(1.0);
            let object_center_ndc = clusterable_object_center_clip.xyz() / clusterable_object_center_clip.w;
            let cluster_coordinates = ndc_position_to_cluster(
                dimensions,
                cluster_factors,
                is_orthographic,
                object_center_ndc,
                view_clusterable_object_sphere.center.z,
            );
            let z_center = if object_center_ndc.z <= 1.0 { Some(cluster_coordinates.z) } else { None };
            let y_center = if object_center_ndc.y > 1.0 {
                None
            } else if object_center_ndc.y < -1.0 {
                Some(dimensions.y + 1)
            } else {
                Some(cluster_coordinates.y)
            };
            for z in min_cluster.z..=max_cluster.z {
                let mut z_object = view_clusterable_object_sphere;
                if z_center.is_none() || z != z_center.unwrap() {
                    let z_plane = if z_center.is_some() && z < z_center.unwrap() {
                        z_planes[(z + 1) as usize]
                    } else {
                        z_planes[z as usize]
                    };
                    if let Some(projected) = project_to_plane_z(z_object, z_plane) {
                        z_object = projected;
                    } else {
                        continue;
                    }
                }
                for y in min_cluster.y..=max_cluster.y {
                    let mut y_object = z_object;
                    if y_center.is_none() || y != y_center.unwrap() {
                        let y_plane = if y_center.is_some() && y < y_center.unwrap() {
                            y_planes[(y + 1) as usize]
                        } else {
                            y_planes[y as usize]
                        };
                        if let Some(projected) = project_to_plane_y(y_object, y_plane, is_orthographic) {
                            y_object = projected;
                        } else {
                            continue;
                        }
                    }
                    let mut min_x = min_cluster.x;
                    loop {
                        if min_x >= max_cluster.x
                            || -get_distance_x(x_planes[(min_x + 1) as usize], y_object.center, is_orthographic)
                                + y_object.radius
                                > 0.0
                        {
                            break;
                        }
                        min_x += 1;
                    }
                    let mut max_x = max_cluster.x;
                    loop {
                        if max_x <= min_x
                            || get_distance_x(x_planes[max_x as usize], y_object.center, is_orthographic)
                                + y_object.radius
                                > 0.0
                        {
                            break;
                        }
                        max_x -= 1;
                    }
                    let mut cluster_index = ((y * dimensions.x + min_x) * dimensions.z + z) as usize;
                    // ClusterableObjectType::PointLight
                    for _ in min_x..=max_x {
                        let cluster = &mut self.clusters[cluster_index];
                        cluster.clusterables.push(clusterable_object.entity);
                        cluster.counts.point_lights += 1;
                        cluster_index += dimensions.z as usize;
                    }
                    total_cluster_index_count += (max_x - min_x + 1) as usize;
                }
            }
        }
        std::hint::black_box(farthest_z);
        self.total = total_cluster_index_count;
        visible
    }
}

impl Workload for Clustering {
    fn run(&mut self) -> f64 {
        self.assign() as f64
    }

    fn notes(&self) -> Option<Value> {
        let most = self.clusters.iter().map(|c| c.clusterables.len()).max().unwrap_or(0);
        Some(json!({ "listings": self.total, "most_in_a_cluster": most }))
    }
}

fn calculate_cluster_factors(near: f32, far: f32, z_slices: f32, is_orthographic: bool) -> Vec2 {
    if is_orthographic {
        Vec2::new(-near, z_slices / (-far - -near))
    } else {
        let z_slices_of_ln_zfar_over_znear = (z_slices - 1.0) / ops::ln(far / near);
        Vec2::new(z_slices_of_ln_zfar_over_znear, ops::ln(near) * z_slices_of_ln_zfar_over_znear)
    }
}

fn z_slice_to_view_z(near: f32, far: f32, z_slices: u32, z_slice: u32, is_orthographic: bool) -> f32 {
    if is_orthographic {
        return -near - (far - near) * z_slice as f32 / z_slices as f32;
    }
    if z_slice == 0 { 0.0 } else { -near * ops::powf(far / near, (z_slice - 1) as f32 / (z_slices - 1) as f32) }
}

fn ndc_position_to_cluster(
    cluster_dimensions: UVec3,
    cluster_factors: Vec2,
    is_orthographic: bool,
    ndc_p: Vec3,
    view_z: f32,
) -> UVec3 {
    let cluster_dimensions_f32 = cluster_dimensions.as_vec3();
    let frag_coord = (ndc_p.xy() * VEC2_HALF_NEGATIVE_Y + VEC2_HALF).clamp(Vec2::ZERO, Vec2::ONE);
    let xy = (frag_coord * cluster_dimensions_f32.xy()).floor();
    let z_slice = view_z_to_z_slice(cluster_factors, cluster_dimensions.z, view_z, is_orthographic);
    xy.as_uvec2().extend(z_slice).clamp(UVec3::ZERO, cluster_dimensions - UVec3::ONE)
}

fn cluster_space_clusterable_object_aabb(
    view_from_world: Mat4,
    view_from_world_scale: Vec3,
    clip_from_view: Mat4,
    clusterable_object_sphere: &Sphere,
) -> (Vec3, Vec3) {
    let clusterable_object_aabb_view = Aabb {
        center: Vec3A::from_vec4(view_from_world * clusterable_object_sphere.center.extend(1.0)),
        half_extents: Vec3A::from(clusterable_object_sphere.radius * view_from_world_scale.abs()),
    };
    let (mut min, mut max) = (clusterable_object_aabb_view.min(), clusterable_object_aabb_view.max());
    min.z = min.z.min(-f32::MIN_POSITIVE);
    max.z = max.z.min(-f32::MIN_POSITIVE);
    let (xymin_near, xymin_far, xymax_near, xymax_far) = (min, min.xy().extend(max.z), max.xy().extend(min.z), max);
    let (c0, c1, c2, c3) = (
        clip_from_view * xymin_near.extend(1.0),
        clip_from_view * xymin_far.extend(1.0),
        clip_from_view * xymax_near.extend(1.0),
        clip_from_view * xymax_far.extend(1.0),
    );
    let (n0, n1, n2, n3) = (c0.xyz() / c0.w, c1.xyz() / c1.w, c2.xyz() / c2.w, c3.xyz() / c3.w);
    let (ndc_min, ndc_max) = (n0.min(n1).min(n2).min(n3), n0.max(n1).max(n2).max(n3));
    let (aabb_min_ndc, aabb_max_ndc) = (ndc_min.xy().clamp(NDC_MIN, NDC_MAX), ndc_max.xy().clamp(NDC_MIN, NDC_MAX));
    (aabb_min_ndc.extend(min.z), aabb_max_ndc.extend(max.z))
}

fn view_z_to_z_slice(cluster_factors: Vec2, z_slices: u32, view_z: f32, is_orthographic: bool) -> u32 {
    let z_slice = if is_orthographic {
        ((view_z - cluster_factors.x) * cluster_factors.y).floor() as u32
    } else {
        (ops::ln(-view_z) * cluster_factors.x - cluster_factors.y + 1.0) as u32
    };
    z_slice.min(z_slices - 1)
}

fn clip_to_view(view_from_clip: Mat4, clip: Vec4) -> Vec4 {
    let view = view_from_clip * clip;
    view / view.w
}

fn get_distance_x(plane: HalfSpace, point: Vec3A, is_orthographic: bool) -> f32 {
    if is_orthographic { point.x - plane.d() } else { plane.normal_d().xz().dot(point.xz()) }
}

fn project_to_plane_z(z_object: Sphere, z_plane: HalfSpace) -> Option<Sphere> {
    let z = z_plane.d() / z_plane.normal_d().z;
    let distance_to_plane = z - z_object.center.z;
    if distance_to_plane.abs() > z_object.radius {
        return None;
    }
    Some(Sphere {
        center: Vec3A::from(z_object.center.xy().extend(z)),
        radius: (z_object.radius * z_object.radius - distance_to_plane * distance_to_plane).sqrt(),
    })
}

fn project_to_plane_y(y_object: Sphere, y_plane: HalfSpace, is_orthographic: bool) -> Option<Sphere> {
    let distance_to_plane = if is_orthographic {
        y_plane.d() - y_object.center.y
    } else {
        -y_object.center.yz().dot(y_plane.normal_d().yz())
    };
    if distance_to_plane.abs() > y_object.radius {
        return None;
    }
    Some(Sphere {
        center: y_object.center + distance_to_plane * y_plane.normal(),
        radius: (y_object.radius * y_object.radius - distance_to_plane * distance_to_plane).sqrt(),
    })
}
