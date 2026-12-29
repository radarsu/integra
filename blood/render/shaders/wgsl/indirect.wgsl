// The irradiance probes' volume round the camera (light/probes.blood), at `High`: each cell's light less
// the open sky's on a surface facing each way along the axes (an ambient cube: +x, -x, +y, -y,
// +z, -z), its eighteen values and the walls between it and the next cells four to a texel in
// `PROBE_SLABS` texels, each in a slab of its own beside the others along x. Follows common.wgsl,
// which reads it through `probe_at`.

const PROBE_SLABS: f32 = 5.0;
// How far off a surface tells the side of a wall it is on, cells: past what a wall's place is
// rounded to and a detail stands out from it.
const PROBE_CLEAR: f32 = 0.05;

struct ProbeVolume {
    // xyz: the world position of cell (0, 0, 0)'s probe; w: 1 / the lattice's spacing
    origin: vec4<f32>,
    // xyz: cells along each axis; w: 1 when it is read
    size: vec4<f32>,
    // xyz: which cell of the texture cell (0, 0, 0) is: across and along it goes round
    turned: vec4<f32>,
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

// Texel `slab` of the cell at `c` (in cells, inside the volume: filtering then stays in the slab,
// whose last column is its first again).
fn probe_slab(c: vec3<f32>, slab: f32) -> vec4<f32> {
    let size = probe_volume.size.xyz;
    let at = c + probe_volume.turned.xyz;
    let x = at.x - select(0.0, size.x, at.x >= size.x);
    let across = size.x + 1.0;
    let uvw = vec3<f32>((slab * across + x + 0.5) / (across * PROBE_SLABS), (at.yz + 0.5) / size.yz);
    return textureSampleLevel(probe_light, probe_sampler, uvw, 0.0);
}

// The way to the next cells along x, y and z where a wall stands between cell `c` and them, else 0.
fn probe_walls(c: vec3<i32>) -> vec3<f32> {
    let size = vec3<i32>(probe_volume.size.xyz);
    let at = (c + vec3<i32>(probe_volume.turned.xyz)) % size;
    let held = textureLoad(probe_light, vec3<i32>(at.x + (size.x + 1) * (i32(PROBE_SLABS) - 1), at.yz), 0);
    let word = u32(held.b) | (u32(held.a) << 11u);
    return vec3<f32>(vec3<u32>(word, word >> 7u, word >> 14u) & vec3<u32>(127u)) / 127.0;
}

// How far to go from one cell to the next: `f` of the way, but all or none of it where a wall
// stands at `walls` of the way, whichever keeps to the side `at` is on.
fn probe_way(walls: vec3<f32>, f: vec3<f32>, at: vec3<f32>) -> vec3<f32> {
    return select(f, step(walls, at), walls > vec3<f32>(0.0));
}

// `c` moved so that what is read there comes from the side of the walls round it that `at` is on
// (both in cells): each axis by the walls along it on its four sides of the cell, weighted as
// they are read.
fn probe_in_sight(c: vec3<f32>, at: vec3<f32>) -> vec3<f32> {
    let first = min(floor(c), probe_volume.size.xyz - 2.0);
    let f = c - first;
    let a = at - first;
    let i = vec3<i32>(first);
    let o = probe_way(probe_walls(i), f, a);
    let x = probe_way(probe_walls(i + vec3<i32>(1, 0, 0)), f, a);
    let y = probe_way(probe_walls(i + vec3<i32>(0, 1, 0)), f, a);
    let z = probe_way(probe_walls(i + vec3<i32>(0, 0, 1)), f, a);
    let yz = probe_way(probe_walls(i + vec3<i32>(0, 1, 1)), f, a);
    let xz = probe_way(probe_walls(i + vec3<i32>(1, 0, 1)), f, a);
    let xy = probe_way(probe_walls(i + vec3<i32>(1, 1, 0)), f, a);
    return first + vec3<f32>(
        mix(mix(o.x, y.x, f.y), mix(z.x, yz.x, f.y), f.z),
        mix(mix(o.y, x.y, f.x), mix(z.y, xz.y, f.x), f.z),
        mix(mix(o.z, x.z, f.x), mix(y.z, xy.z, f.x), f.y),
    );
}

fn probe_at(world: vec3<f32>, n: vec3<f32>) -> ProbeLight {
    var p: ProbeLight;
    p.cover = probe_cover(world, n);
    if (p.cover <= 0.0) {
        return p;
    }
    var c = probe_cells(world, n);
    var f = probe_slab(c, 4.0);
    // Something of the walls is read where any of the cells round it has one.
    if (f.b + f.a > 0.0) {
        c = probe_in_sight(c, c - n * (0.5 - PROBE_CLEAR));
        f = probe_slab(c, 4.0);
    }
    let a = probe_slab(c, 0.0);
    let b = probe_slab(c, 1.0);
    let d = probe_slab(c, 2.0);
    let e = probe_slab(c, 3.0);
    p.px = a.rgb;
    p.nx = vec3<f32>(a.a, b.r, b.g);
    p.py = vec3<f32>(b.b, b.a, d.r);
    p.ny = d.gba;
    p.pz = e.rgb;
    p.nz = vec3<f32>(e.a, f.r, f.g);
    return p;
}
