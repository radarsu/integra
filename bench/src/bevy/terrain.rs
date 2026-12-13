//! Bevy's side of the `terrain.*` cases. Bevy has no noise, terrain generator or tree generator;
//! it has meshes built from data (`bevy_mesh`, with its normal and bounds computations) and ray
//! casts against them (`bevy_picking`'s mesh picking), so `terrain.mesh` and `terrain.raycast`.
//! The heights and rays are integra's (`cases::terrain::fixture_json`).

use bevy_asset::RenderAssetUsages;
use bevy_camera::primitives::MeshAabb;
use bevy_math::{Affine3A, Dir3, Vec3};
use bevy_mesh::{Indices, Mesh, PrimitiveTopology, VertexAttributeValues};
use bevy_picking::mesh_picking::ray_cast::{Backfaces, ray_mesh_intersection};
use bevy_shape::Ray3d;
use serde::Deserialize;
use serde_json::Value;

use crate::Workload;

pub fn workload(id: &str, _p: &Value) -> Option<Box<dyn Workload>> {
    Some(match id {
        "terrain.mesh" => Box::new(Ground { heights: Heights::load() }),
        "terrain.raycast" => Box::new(Raycast::new()),
        _ => return None,
    })
}

#[derive(Deserialize)]
struct Heights {
    nx: usize,
    nz: usize,
    cell: f32,
    origin: [f32; 2],
    heights: Vec<f32>,
}

impl Heights {
    fn load() -> Heights {
        let json = crate::cases::terrain::fixture_json("terrain.heights").expect("terrain.heights");
        serde_json::from_str(&json).expect("terrain.heights parses")
    }

    /// The ground as one Bevy mesh: positions and UVs per sample, two triangles per cell split
    /// along the same diagonal as integra's (counter-clockwise from above), smooth normals, bounds.
    fn mesh(&self) -> Mesh {
        let (nx, nz) = (self.nx, self.nz);
        let mut positions = Vec::with_capacity(nx * nz);
        let mut uvs = Vec::with_capacity(nx * nz);
        for j in 0..nz {
            for i in 0..nx {
                let x = self.origin[0] + i as f32 * self.cell;
                let z = self.origin[1] + j as f32 * self.cell;
                positions.push([x, self.heights[j * nx + i], z]);
                uvs.push([i as f32 / (nx - 1) as f32, j as f32 / (nz - 1) as f32]);
            }
        }
        let mut indices = Vec::with_capacity((nx - 1) * (nz - 1) * 6);
        let row = nx as u32;
        for j in 0..(nz - 1) as u32 {
            for i in 0..(nx - 1) as u32 {
                let v00 = j * row + i;
                let (v10, v01, v11) = (v00 + 1, v00 + row, v00 + row + 1);
                indices.extend_from_slice(&[v00, v11, v10, v00, v01, v11]);
            }
        }
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
            .with_inserted_indices(Indices::U32(indices));
        mesh.compute_smooth_normals();
        mesh
    }
}

/// Building the ground mesh from the heights: `Mesh` with positions, UVs and indices,
/// `compute_smooth_normals` (Bevy's default smooth normals, angle-weighted) and its bounds
/// (`MeshAabb::get_aabb`, what Bevy's visibility needs). Counts triangles.
struct Ground {
    heights: Heights,
}

impl Workload for Ground {
    fn run(&mut self) -> f64 {
        let mesh = self.heights.mesh();
        let aabb = mesh.get_aabb().expect("the ground has bounds");
        std::hint::black_box(aabb);
        (mesh.indices().expect("indexed").len() / 3) as f64
    }
}

#[derive(Deserialize)]
struct Rays {
    rays: Vec<[f32; 7]>,
}

/// `ray_mesh_intersection`, what Bevy's `MeshRayCast` runs per mesh: every triangle of the
/// ground mesh (one mesh, like the map; Bevy has no acceleration structure inside a mesh), back
/// faces culled, nearest hit within the ray's reach. Sums hit distances.
struct Raycast {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    indices: Vec<u32>,
    rays: Vec<(Ray3d, f32)>,
}

impl Raycast {
    fn new() -> Raycast {
        let mesh = Heights::load().mesh();
        let Some(VertexAttributeValues::Float32x3(positions)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else {
            unreachable!()
        };
        let Some(VertexAttributeValues::Float32x3(normals)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL) else {
            unreachable!()
        };
        let Some(Indices::U32(indices)) = mesh.indices() else { unreachable!() };
        let json = crate::cases::terrain::fixture_json("terrain.rays").expect("terrain.rays");
        let rays: Rays = serde_json::from_str(&json).expect("terrain.rays parses");
        let rays = rays
            .rays
            .iter()
            .map(|r| {
                let dir = Dir3::new(Vec3::new(r[3], r[4], r[5])).expect("a ray has a direction");
                (Ray3d::new(Vec3::new(r[0], r[1], r[2]), dir), r[6])
            })
            .collect();
        Raycast { positions: positions.clone(), normals: normals.clone(), indices: indices.clone(), rays }
    }
}

impl Workload for Raycast {
    fn run(&mut self) -> f64 {
        let mut sum = 0.0;
        for &(ray, max_t) in &self.rays {
            let hit = ray_mesh_intersection(
                ray,
                &Affine3A::IDENTITY,
                &self.positions,
                Some(&self.normals),
                Some(&self.indices),
                None,
                Backfaces::Cull,
            );
            if let Some(hit) = hit.filter(|h| h.distance <= max_t) {
                sum += f64::from(hit.distance);
            }
        }
        sum
    }
}
