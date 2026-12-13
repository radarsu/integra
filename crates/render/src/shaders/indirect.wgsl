// The irradiance probes' volume round the camera (indirect.rs), at `High`: each cell's light less
// the open sky's on a surface facing each way along the axes (an ambient cube: +x, -x, +y, -y,
// +z, -z), its eighteen values four to a texel in `PROBE_SLABS` texels, each in a slab of its own
// beside the others along x. Follows common.wgsl, which reads it through `probe_at`.

const PROBE_SLABS: f32 = 5.0;

struct ProbeVolume {
    // xyz: the world position of cell (0, 0, 0)'s probe; w: 1 / the lattice's spacing
    origin: vec4<f32>,
    // xyz: cells along each axis; w: 1 when it is read
    size: vec4<f32>,
};

@group(0) @binding(14) var<uniform> probe_volume: ProbeVolume;
@group(0) @binding(15) var probe_sampler: sampler;
@group(0) @binding(16) var probe_light: texture_3d<f32>;

// Where `world` is in the volume, in cells, pushed half a cell along `n` (the side a surface
// faces: its own light, not the far side of the wall it is on).
fn probe_cells(world: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    return (world - probe_volume.origin.xyz) * probe_volume.origin.w + n * 0.5;
}

// How much the volume speaks for `world`: 0 where it is not read or outside it, fading in over
// its outermost cells.
fn probe_cover(world: vec3<f32>, n: vec3<f32>) -> f32 {
    if (probe_volume.size.w < 0.5) {
        return 0.0;
    }
    let c = probe_cells(world, n);
    let edge = min(c, probe_volume.size.xyz - 1.0 - c);
    return clamp(min(min(edge.x, edge.y), edge.z) / 3.0, 0.0, 1.0);
}

// Texel `slab` of the cell at `c` (in cells, inside the volume: filtering then stays in the slab).
fn probe_slab(c: vec3<f32>, slab: f32) -> vec4<f32> {
    let size = probe_volume.size.xyz;
    let uvw = vec3<f32>((slab * size.x + c.x + 0.5) / (size.x * PROBE_SLABS), (c.yz + 0.5) / size.yz);
    return textureSampleLevel(probe_light, probe_sampler, uvw, 0.0);
}

fn probe_at(world: vec3<f32>, n: vec3<f32>) -> ProbeLight {
    var p: ProbeLight;
    p.cover = probe_cover(world, n);
    if (p.cover <= 0.0) {
        return p;
    }
    let c = probe_cells(world, n);
    let a = probe_slab(c, 0.0);
    let b = probe_slab(c, 1.0);
    let d = probe_slab(c, 2.0);
    let e = probe_slab(c, 3.0);
    let f = probe_slab(c, 4.0);
    p.px = a.rgb;
    p.nx = vec3<f32>(a.a, b.r, b.g);
    p.py = vec3<f32>(b.b, b.a, d.r);
    p.ny = d.gba;
    p.pz = e.rgb;
    p.nz = vec3<f32>(e.a, f.r, f.g);
    return p;
}
