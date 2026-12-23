// Dressed surfaces: the procedural constructions a box (scene.wgsl) or a building's mesh
// (static_mesh.wgsl, `Shading::Built`) is drawn with (paving, masonry, planks, rock, a paper
// lattice, lime plaster, roof tiles, thatch, matting, leaves, cloth; adobe, rammed earth, mud
// brick, sandstone, coral stone, granite, rubble, fresco; slate, shingles, round tiles; bamboo,
// wicker, carved lacquer; boardwalk, cobbles, flagstones, packed earth; canvas), shaded per face
// in the face's own frame,
// filtered by the pixel's footprint. A box lays each out fitted to its face (joints line up with
// its edges); a mesh face lays it out from its lowest edge (`Face::uv`), so tile courses and
// thatch start at the eaves. What a dressing gives back (`Dressing`) is a tone, a lean of the
// shading normal in the face's frame, occlusion, a roughness offset and how much of the glow it
// keeps; the box adds its own rounded edges (`fs_scene`). Surfaces dressed in world space (the
// ground, matter) are dressed the same way, seen along each axis (`dress_world`), so the rock of
// a cliff is the rock of a box of `rock`.
//
// Every dressing is built to one standard, so that a wall, a crag and a cliff side by side read
// as one world at every distance:
//   macro    tone clouds and hue over metres, in the face's plane (metres, never the module);
//   pieces   the construction or the fracture at its module (`unit`): stones, boards, blocks, beds;
//   joints   joints and cracks as lines of a width in metres, box-filtered over the pixel
//            (`line_coverage`), the piece's edge rounding down into them, occluded;
//   micro    grain and crystals in absolute metres, down to millimetres (`fleck`), faded where
//            they shrink below a pixel, and never scaled with the module: a big module must not
//            become an enlarged blur up close;
//   weather  stains, damp, moss and lichen by how the face is turned, scaled by `wear`; over
//            every dressing, the layers of its weathering (`weather`, at the end of this file);
//   far      where its pieces shrink to a few pixels, a dressing settles into its average tone,
//            occlusion and roughness (`detail`, `work`'s `mean`), so nothing shimmers or moirés.

const PATTERN_GRID: u32 = 0u;
const PATTERN_PAVING: u32 = 2u;
const PATTERN_MASONRY: u32 = 3u;
const PATTERN_PLANKS: u32 = 4u;
const PATTERN_ROCK: u32 = 5u;
const PATTERN_LATTICE: u32 = 6u;
const PATTERN_PLASTER: u32 = 7u;
const PATTERN_TILES: u32 = 8u;
const PATTERN_THATCH: u32 = 9u;
const PATTERN_MATTING: u32 = 10u;
const PATTERN_LEAVES: u32 = 11u;
const PATTERN_CLOTH: u32 = 12u;
const PATTERN_ADOBE: u32 = 13u;
const PATTERN_RAMMED: u32 = 14u;
const PATTERN_MUDBRICK: u32 = 15u;
const PATTERN_SANDSTONE: u32 = 16u;
const PATTERN_CORAL: u32 = 17u;
const PATTERN_GRANITE: u32 = 18u;
const PATTERN_RUBBLE: u32 = 19u;
const PATTERN_FRESCO: u32 = 20u;
const PATTERN_SLATE: u32 = 21u;
const PATTERN_SHINGLES: u32 = 22u;
const PATTERN_KAWARA: u32 = 23u;
const PATTERN_BAMBOO: u32 = 24u;
const PATTERN_WICKER: u32 = 25u;
const PATTERN_CARVED: u32 = 26u;
const PATTERN_BOARDWALK: u32 = 27u;
const PATTERN_COBBLES: u32 = 28u;
const PATTERN_FLAGSTONES: u32 = 29u;
const PATTERN_EARTH: u32 = 30u;
const PATTERN_CANVAS: u32 = 31u;
// The first and last patterns that are dressed (Grid and Plain are not).
const PATTERN_DRESSED_FIRST: u32 = 2u;
const PATTERN_DRESSED_LAST: u32 = 31u;

// How surfaces have aged (weathering.rs): one entry per `Weathering`, entry 0 none.
struct WeatheringEntry {
    // wear, edges, variation, foot
    a: vec4<f32>,
    // foot height (m), growth, bleach, drift
    b: vec4<f32>,
    // streaks, the sun's level direction (x, z), unused
    c: vec4<f32>,
    // dirt, moss, sand: the square roots of linear colours, 8 bits a channel
    colors: vec4<u32>,
};
struct WeatheringTable {
    entries: array<WeatheringEntry, 256>,
};
@group(0) @binding(7) var<uniform> weatherings: WeatheringTable;

// The height from which a mesh face has no level edges: it runs on round into the next
// (static_mesh.rs `BuiltVertex::SMOOTH`), and the distance such an edge is then said to be at.
const FACE_ROUND: f32 = 1000.0;
const FAR_EDGE: f32 = 1.0e4;

// The face a fragment is on, as a 2D frame: `uv` runs along `t` and along `b` (down the face:
// down a wall, down a roof's slope; on a top, along z), in metres from the face's corner (a box)
// or so that `uv.y` reaches `size.y` at the face's lowest edge (a mesh: see `mesh_face`).
//
// `size` is the same bits in every pixel of the face: it comes from flat inputs, never from
// interpolated ones. What is fitted to the face is counted from it (`round(size / unit)` boards,
// courses, flags), and a count is a step: 6 m of 0.16 m boards is 37.5 of them, so a size a rounding
// error off from pixel to pixel draws 37 boards in one and 38 in the next, a speckle along every
// joint that boils as the camera moves. (`uv`, `plane` and `world` do vary: they only say where on
// the layout a pixel is, never what the layout is.)
struct Face {
    t: vec3<f32>,
    b: vec3<f32>,
    n: vec3<f32>,
    uv: vec2<f32>,
    size: vec2<f32>,
    // World position projected on (t, b): noise that continues across faces.
    plane: vec2<f32>,
    // 1 faces up, -1 faces down, 0 a side (a box: exactly; a mesh: a roof's slope counts as up).
    up: f32,
    // Boards run along `t` (else along `b`).
    along_t: bool,
    // A box's face (boards on the box's sides show their ends across the grain).
    boxed: bool,
};

// A mesh face's frame from its normal `n`: `t` level, along the face (along a roof's eaves), `b`
// down it; `u` metres along `t` and `rise` metres up the face from its lowest edge (both from
// the vertices, so round walls unroll), `height` the face's own from its lowest edge to its highest
// (`BuiltVertex::height`, a flat input; `FACE_ROUND` and more where it runs on smoothly), `world` the
// point.
fn mesh_face(n: vec3<f32>, u: f32, rise: f32, height: f32, world: vec3<f32>, along_t: bool) -> Face {
    var f: Face;
    let level = vec3<f32>(n.z, 0.0, -n.x);
    let l = length(level);
    f.t = select(vec3<f32>(1.0, 0.0, 0.0), level / max(l, 1e-6), l > 1e-3);
    f.b = cross(f.t, n);
    f.n = n;
    // Along it, far enough from the corner that no face reaches it; down it, the face's own
    // height (from its top edge), so courses fit it and streaks hang from its top.
    f.size = vec2<f32>(8192.0, select(height, 4096.0, height >= FACE_ROUND));
    f.uv = vec2<f32>(u + 4096.0, f.size.y - rise);
    f.plane = vec2<f32>(u, dot(world, f.b));
    f.up = select(select(0.0, -1.0, n.y < -0.25), 1.0, n.y > 0.25);
    f.along_t = along_t;
    f.boxed = false;
    return f;
}

// World space seen along `axis` (0 x, 1 y, 2 z) on a surface whose normal is `n`: the face a
// world-space surface (the ground) is dressed in, one per axis (`dress_world`). Its `uv` and
// `plane` are the point projected on the axis' plane, in metres; `b` runs down on a side, along z
// on a top.
fn axis_face(axis: i32, p: vec3<f32>, n: vec3<f32>) -> Face {
    var f: Face;
    f.up = 0.0;
    if (axis == 0) {
        f.t = vec3<f32>(0.0, 0.0, 1.0);
        f.b = vec3<f32>(0.0, -1.0, 0.0);
        f.n = vec3<f32>(select(-1.0, 1.0, n.x >= 0.0), 0.0, 0.0);
    } else if (axis == 1) {
        f.t = vec3<f32>(1.0, 0.0, 0.0);
        f.b = vec3<f32>(0.0, 0.0, 1.0);
        f.up = select(-1.0, 1.0, n.y >= 0.0);
        f.n = vec3<f32>(0.0, f.up, 0.0);
    } else {
        f.t = vec3<f32>(1.0, 0.0, 0.0);
        f.b = vec3<f32>(0.0, -1.0, 0.0);
        f.n = vec3<f32>(0.0, 0.0, select(-1.0, 1.0, n.z >= 0.0));
    }
    f.plane = vec2<f32>(dot(p, f.t), dot(p, f.b));
    // Far enough from any corner that no edge of a face is ever reached.
    f.size = vec2<f32>(8192.0);
    f.uv = f.plane + vec2<f32>(4096.0);
    f.along_t = true;
    f.boxed = false;
    return f;
}

// ---- stones -------------------------------------------------------------------------------------

// One piece of a construction (a stone, a board, a tile) around the point, in face (u, v) metres.
struct Stone {
    // The point within the piece, from its corner, and the piece's size.
    p: vec2<f32>,
    size: vec2<f32>,
    // Distance to the piece's nearest border, and the unit direction (u, v) towards it.
    edge: f32,
    toward: vec2<f32>,
    // Two random 0..1 values for the piece.
    id: vec2<f32>,
};

fn stone_in(p: vec2<f32>, size: vec2<f32>, key: vec2<i32>) -> Stone {
    var s: Stone;
    s.p = p;
    s.size = size;
    let hi = size - p;
    s.edge = p.x;
    s.toward = vec2<f32>(-1.0, 0.0);
    if (hi.x < s.edge) {
        s.edge = hi.x;
        s.toward = vec2<f32>(1.0, 0.0);
    }
    if (p.y < s.edge) {
        s.edge = p.y;
        s.toward = vec2<f32>(0.0, -1.0);
    }
    if (hi.y < s.edge) {
        s.edge = hi.y;
        s.toward = vec2<f32>(0.0, 1.0);
    }
    s.id = vec2<f32>(hash2(key), hash2(key + vec2<i32>(57, 113)));
    return s;
}

// The piece also ends at a joint `d` away in direction `dir`.
fn bounded(s: Stone, d: f32, dir: vec2<f32>) -> Stone {
    var out = s;
    if (d < s.edge) {
        out.edge = d;
        out.toward = dir;
    }
    return out;
}

// Swap u and v of a piece laid out in a (v, u) frame.
fn swapped(s: Stone) -> Stone {
    var out = s;
    out.p = s.p.yx;
    out.size = s.size.yx;
    out.toward = s.toward.yx;
    return out;
}

// Rectangular flags on a face of `size`: rows fitted to the face, every other row shifted by half
// a flag, some flags split in two or four; with `kerb`, a ring of long edge stones around them.
fn flags(uv: vec2<f32>, size: vec2<f32>, unit: f32, kerb_on: bool) -> Stone {
    var kerb = 0.0;
    if (kerb_on && min(size.x, size.y) > unit * 4.0) {
        kerb = unit * 0.5;
    }
    if (kerb > 0.0) {
        let hi = size - uv;
        // Strips along u run the full length (they own the corners); strips along v fit between.
        if (min(uv.y, hi.y) < kerb) {
            let n = max(1.0, round(size.x / (unit * 1.6)));
            let len = size.x / n;
            let i = min(floor(uv.x / len), n - 1.0);
            let near = uv.y < hi.y;
            let y = select(uv.y - (size.y - kerb), uv.y, near);
            let s = stone_in(vec2<f32>(uv.x - i * len, y), vec2<f32>(len, kerb), vec2<i32>(i32(i), select(-3, -2, near)));
            return s;
        }
        if (min(uv.x, hi.x) < kerb) {
            let span = size.y - 2.0 * kerb;
            let n = max(1.0, round(span / (unit * 1.6)));
            let len = span / n;
            let i = clamp(floor((uv.y - kerb) / len), 0.0, n - 1.0);
            let near = uv.x < hi.x;
            let x = select(uv.x - (size.x - kerb), uv.x, near);
            return stone_in(vec2<f32>(x, uv.y - kerb - i * len), vec2<f32>(kerb, len), vec2<i32>(select(-5, -4, near), i32(i)));
        }
    }
    let q = uv - vec2<f32>(kerb);
    let inner = size - vec2<f32>(2.0 * kerb);
    let count = max(vec2<f32>(1.0), round(inner / unit));
    let m = inner / count;
    let row = clamp(floor(q.y / m.y), 0.0, count.y - 1.0);
    let shift = select(0.0, 0.5 * m.x, (i32(row) & 1) == 1);
    let qx = q.x + shift;
    let col = floor(qx / m.x);
    var p = vec2<f32>(qx - col * m.x, q.y - row * m.y);
    var sz = m;
    let key = vec2<i32>(i32(col), i32(row));
    let h = hash2(key + vec2<i32>(7, 3));
    var sub = vec2<i32>(0);
    if (h < 0.16 || (h >= 0.3 && h < 0.36)) {
        let k = min(floor(p.x / (m.x * 0.5)), 1.0);
        p.x = p.x - k * m.x * 0.5;
        sz.x = m.x * 0.5;
        sub.x = i32(k) + 1;
    }
    if (h >= 0.16 && h < 0.36) {
        let k = min(floor(p.y / (m.y * 0.5)), 1.0);
        p.y = p.y - k * m.y * 0.5;
        sz.y = m.y * 0.5;
        sub.y = i32(k) + 1;
    }
    var s = stone_in(p, sz, key * 4 + sub);
    if (kerb > 0.0) {
        s = bounded(s, q.x, vec2<f32>(-1.0, 0.0));
        s = bounded(s, inner.x - q.x, vec2<f32>(1.0, 0.0));
    }
    return s;
}

// Coursed ashlar on a side: courses fitted to the face's height from its top, each with its own
// stone length and bond, some stones cut shorter.
fn coursed(uv: vec2<f32>, size: vec2<f32>, unit: f32) -> Stone {
    let courses = max(1.0, round(size.y / (unit * 0.55)));
    let height = size.y / courses;
    let row = min(floor(uv.y / height), courses - 1.0);
    let r = i32(row);
    let len = unit * mix(0.9, 1.7, hash2(vec2<i32>(r, 17)));
    let x = uv.x + hash2(vec2<i32>(r, 5)) * len;
    let col = floor(x / len);
    var p = vec2<f32>(x - col * len, uv.y - row * height);
    var sz = vec2<f32>(len, height);
    var key = vec2<i32>(i32(col), r) * 2;
    let h = hash2(key + vec2<i32>(11, 29));
    if (h < 0.35) {
        let cut = len * mix(0.35, 0.65, hash2(key + vec2<i32>(3, 9)));
        if (p.x < cut) {
            sz.x = cut;
        } else {
            p.x = p.x - cut;
            sz.x = len - cut;
            key.x = key.x + 1;
        }
    }
    return stone_in(p, sz, key);
}

// Boards `unit` wide running along `along`, side by side across `across` (fitted to
// `across_size`), with staggered butt joints. `grain` gets (along, across) the board.
fn board_run(along: f32, across: f32, across_size: f32, unit: f32, grain: ptr<function, vec2<f32>>) -> Stone {
    let length = unit * 12.0;
    let n = max(1.0, round(across_size / unit));
    let w = across_size / n;
    let board = min(floor(across / w), n - 1.0);
    let x = along + hash2(vec2<i32>(i32(board), 41)) * length;
    let seg = floor(x / length);
    *grain = vec2<f32>(x, across);
    return stone_in(vec2<f32>(x - seg * length, across - board * w), vec2<f32>(length, w), vec2<i32>(i32(seg), i32(board)));
}

// Boards on a face. On a box's top and bottom, and on any face of a mesh, they run along
// `f.along_t` (else along `b`); on a box's sides, a board's long edge where the face runs along
// them, the boards' ends where it runs across.
fn boards(f: Face, unit: f32, grain: ptr<function, vec2<f32>>) -> Stone {
    if (f.up != 0.0 || !f.boxed) {
        if (f.along_t) {
            return board_run(f.uv.x, f.uv.y, f.size.y, unit, grain);
        }
        return swapped(board_run(f.uv.y, f.uv.x, f.size.x, unit, grain));
    }
    let length = unit * 12.0;
    if (f.along_t) {
        let x = f.uv.x + hash2(vec2<i32>(i32(f.n.x + f.n.z * 3.0), 43)) * length;
        let seg = floor(x / length);
        *grain = vec2<f32>(x, f.uv.y);
        return stone_in(vec2<f32>(x - seg * length, f.uv.y), vec2<f32>(length, f.size.y), vec2<i32>(i32(seg), 77));
    }
    let n = max(1.0, round(f.size.x / unit));
    let w = f.size.x / n;
    let board = min(floor(f.uv.x / w), n - 1.0);
    *grain = vec2<f32>(-1.0, 0.0);
    return stone_in(vec2<f32>(f.uv.x - board * w, f.uv.y), vec2<f32>(w, f.size.y), vec2<i32>(i32(board), 79));
}

// ---- dressing -----------------------------------------------------------------------------------

// What a pattern does to a fragment: albedo multiplier, lean of the shading normal in the face's
// (t, b) frame, occlusion, roughness offset, how much of the instance's glow it keeps (a
// lattice's bars none), how strongly a box's own edges are rounded (rock: more) and, where the
// dressing has relief worth blending by (rock), how high the point stands, 0..1 (layers of
// ground meet where one stands higher; 0 where it has no say).
struct Dressing {
    tone: vec3<f32>,
    tilt: vec2<f32>,
    occlusion: f32,
    roughness: f32,
    glow: f32,
    bevel: f32,
    height: f32,
};

// Crystals in stone (pale feldspar, dark mica), in absolute metres on the face's plane whatever
// the module: a tone offset of about ±0.1, gone where a crystal is smaller than a pixel.
fn fleck(plane: vec2<f32>, footprint: f32) -> f32 {
    let near = 1.0 - smoothstep(0.004, 0.016, footprint);
    return ((hash2(vec2<i32>(floor(plane * 70.0))) - 0.5) * 0.6 + noise(plane * 23.0) * 0.4) * 0.2 * near;
}

// How much of a pixel `footprint` wide around a point `e` from a line's centre the line of half
// width `w` covers (a box filter, for joints and cracks that shrink below a pixel).
fn line_coverage(e: f32, w: f32, footprint: f32) -> f32 {
    let r = footprint * 0.5;
    let a = min(e + r, w);
    let b = max(e - r, -w);
    return clamp((a - b) / (2.0 * r), 0.0, 1.0);
}

// Rain stains on an outside face: streaks hanging from its top edge (drips off what is above:
// a beam, a sill, the eaves), fading downwards, and splash and damp rising from its foot,
// with a ragged line. Multiplies the tone; `wear` scales it.
fn stains(f: Face, wear: f32) -> f32 {
    if (f.up != 0.0) {
        return 1.0;
    }
    let below = f.uv.y;
    let above = f.size.y - f.uv.y;
    let streak = smoothstep(-0.2, 0.7, noise(vec2<f32>(f.plane.x * 2.6, below * 0.4)));
    let hang = streak * exp(-below / 1.6) * smoothstep(0.0, 0.08, below);
    let line = 0.55 + 0.2 * noise(vec2<f32>(f.plane.x * 1.7, 3.1)) + 0.08 * noise(vec2<f32>(f.plane.x * 9.0, 1.3));
    let damp = (1.0 - smoothstep(line * 0.4, line, above)) * (0.7 + 0.3 * noise(f.plane * 4.0));
    return (1.0 - wear * 0.35 * hang) * (1.0 - wear * 0.3 * damp);
}

// ---- shared by the full and the Flat dressings ------------------------------------------------

// Bricks a module long in a running bond, courses `height` metres fitted to the face from its top.
fn bricks(uv: vec2<f32>, size: vec2<f32>, unit: f32, height: f32) -> Stone {
    let courses = max(1.0, round(size.y / height));
    let h = size.y / courses;
    let row = min(floor(uv.y / h), courses - 1.0);
    let x = uv.x + select(0.0, unit * 0.5, (i32(row) & 1) == 1);
    let col = floor(x / unit);
    return stone_in(vec2<f32>(x - col * unit, uv.y - row * h), vec2<f32>(unit, h), vec2<i32>(i32(col), i32(row)));
}

// The pieces of a stone construction on a face: coursed on a side, flags on a top.
fn ashlar(f: Face, unit: f32) -> Stone {
    if (f.up == 0.0) {
        return coursed(f.uv, f.size, unit);
    }
    return flags(f.uv, f.size, unit, false);
}

// ---- world space --------------------------------------------------------------------------------

// A dressing of a surface in world space (the ground, matter), blended from the faces it is seen
// in along each axis (`axis_face`): its tone, how its shading normal leans (world space, along
// the surface), occlusion, roughness offset and height.
struct WorldDressing {
    tone: vec3<f32>,
    lean: vec3<f32>,
    occlusion: f32,
    roughness: f32,
    height: f32,
};

// `pattern` dressed on a world-space surface at `p` with normal `n` (unit): along each axis the
// surface mostly faces, the same dressing a box's face of that pattern gets, blended by how much
// it faces that way.
fn dress_world(pattern: u32, p: vec3<f32>, n: vec3<f32>, unit: f32, wear: f32, footprint: f32) -> WorldDressing {
    var blend = pow(abs(n), vec3<f32>(6.0));
    blend = blend / (blend.x + blend.y + blend.z);
    var out: WorldDressing;
    for (var axis = 0; axis < 3; axis = axis + 1) {
        let w = blend[axis];
        if (w > 0.02) {
            let f = axis_face(axis, p, n);
            let d = dress(pattern, f, unit, wear, footprint, p);
            out.tone = out.tone + d.tone * w;
            out.lean = out.lean + (f.t * d.tilt.x + f.b * d.tilt.y) * w;
            out.occlusion = out.occlusion + d.occlusion * w;
            out.roughness = out.roughness + d.roughness * w;
            out.height = out.height + d.height * w;
        }
    }
    // (Weights under the threshold were left out: what was blended is renormalised.)
    let kept = dot(blend, select(vec3<f32>(0.0), vec3<f32>(1.0), blend > vec3<f32>(0.02)));
    let k = 1.0 / max(kept, 1e-4);
    out.tone = out.tone * k;
    out.lean = out.lean * k;
    out.occlusion = out.occlusion * k;
    out.roughness = out.roughness * k;
    out.height = out.height * k;
    return out;
}

// ---- weathering ---------------------------------------------------------------------------------
// The layers over a dressing (integra-surface `Weathering`), by the geometry and placement of what
// it is on, each as strong as its weathering's entry says: each building and piece its own tone,
// value, hue and age; worn arrises; dirt and damp rising from the ground; moss and lichen on
// faces turned up or away from the sun, or bleaching on those turned to it and sand drifted
// against the foot; streaks hanging from a face's top edge. All of it over metres and centimetres
// in world space, so it holds still at any distance and settles into its average far away.

fn unpack_rgb(c: u32) -> vec3<f32> {
    let v = vec3<f32>(f32(c & 255u), f32((c >> 8u) & 255u), f32((c >> 16u) & 255u)) / 255.0;
    return v * v;
}

fn luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// 0..1 from a seed and a salt.
fn seed_hash(seed: u32, salt: u32) -> f32 {
    return f32(pcg(seed * 0x9e3779b9u + salt) >> 8u) * (1.0 / 16777216.0);
}

// How old one piece of one building looks: the wear its dressing is drawn with (the entry's,
// varied by building and piece, worn further by `own`: a damaged box, a damaged building), its
// colour's departure from the material's (a multiplier) and how far it is greyed.
struct Aging {
    wear: f32,
    tone: vec3<f32>,
    grey: f32,
};

fn aging(e: WeatheringEntry, own: f32, seed: u32) -> Aging {
    var a: Aging;
    let variation = e.a.z;
    let building = seed >> 16u;
    let piece = seed & 0xffffu;
    let b0 = seed_hash(building, 1u) - 0.5;
    let b1 = seed_hash(building, 2u);
    let b2 = seed_hash(building, 3u) - 0.5;
    let p0 = seed_hash(piece + building * 7919u, 4u) - 0.5;
    let p1 = seed_hash(piece + building * 7919u, 5u) - 0.5;
    let age = clamp(e.a.x + variation * (0.5 * b2 + 0.15 * p1), 0.0, 1.0);
    a.wear = clamp(age + (1.0 - age) * own, 0.0, 1.0);
    // A house a shade lighter or darker, warmer or cooler; each piece a little apart from it.
    let value = 1.0 + variation * (0.3 * b0 + 0.1 * p0);
    let hue = mix(vec3<f32>(0.95, 1.0, 1.06), vec3<f32>(1.06, 1.0, 0.92), b1);
    a.tone = value * mix(vec3<f32>(1.0), hue, variation);
    a.grey = variation * 0.3 * max(b2, 0.0);
    return a;
}

// A face's distances to its edges (metres): x to the one at -t, y to +t, z to -b, w to +b.
// How far its arrises are worn: the lean of the shading normal there in the face's (t, b) frame
// (xy) and how near the pixel is to an arris, 0..1 (z). Never thinner than a pixel or two, so
// silhouettes catch the light and edges read at a glance; but a face itself narrower than that (a
// chamfer, a board's end) leans both ways within a pixel, which is neither: by the nearer edge alone
// each pixel would come out lit or dark by which half its middle fell in, and boil as the camera moves.
fn arris(f: Face, e: vec4<f32>, wear: f32, edges: f32, bevel: f32, footprint: f32) -> vec3<f32> {
    let radius = (0.012 + 0.05 * wear) * bevel * (1.0 + 0.8 * edges);
    if (min(min(e.x, e.y), min(e.z, e.w)) >= max(radius * 1.45, footprint * 1.5)) {
        return vec3<f32>(0.0);
    }
    let chip = vec2<f32>(noise(vec2<f32>(f.plane.y * 4.0, f.plane.x * 0.5)), noise(vec2<f32>(f.plane.x * 4.0, f.plane.y * 0.5))) * 0.5 + 0.5;
    let rt = max(radius * (0.55 + 0.9 * chip.x), footprint * 1.5);
    let rb = max(radius * (0.55 + 0.9 * chip.y), footprint * 1.5);
    // Near each of the four edges.
    let k = clamp(1.0 - e / vec4<f32>(rt, rt, rb, rb), vec4<f32>(0.0), vec4<f32>(1.0));
    let pixels = vec2<f32>(e.x + e.y, e.z + e.w) / footprint;
    let lean = (k.yw - k.xz) * clamp((pixels - 1.0) * 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
    return vec3<f32>(lean, max(max(k.x, k.y), max(k.z, k.w)));
}

// The shading normal of a dressed face whose arrises lean `a.xy` (`arris`), its dressing leaning
// `tilt` where the face is flat.
fn arris_normal(f: Face, a: vec3<f32>, tilt: vec2<f32>) -> vec3<f32> {
    let flat_part = sqrt(max(1.0 - a.x * a.x - a.y * a.y, 0.0));
    let bevelled = f.n * flat_part + f.t * a.x + f.b * a.y;
    return normalize(bevelled + (f.t * tilt.x + f.b * tilt.y) * flat_part);
}

// What weathering does to a fragment: its colour, a roughness offset, occlusion, and a lean of
// the shading normal (world space).
struct Weathered {
    base: vec3<f32>,
    roughness: f32,
    occlusion: f32,
    lean: vec3<f32>,
};

// The layers over `base` on face `f` (geometric normal `n`) at `world`, `height` metres above
// the ground, `near_arris` 0..1 how near an arris (`arris`), `below` metres under the face's top
// edge (far on a face with none). `wear` is the piece's own (`aging`).
fn weather(e: WeatheringEntry, a: Aging, base_in: vec3<f32>, f: Face, n: vec3<f32>, world: vec3<f32>, height: f32, near_arris: f32, below: f32, footprint: f32) -> Weathered {
    var w: Weathered;
    w.roughness = 0.0;
    w.occlusion = 1.0;
    w.lean = vec3<f32>(0.0);
    let wear = a.wear;
    let edges = e.a.y;
    let foot = e.a.w;
    let foot_height = max(e.b.x, 0.05);
    let growth = e.b.y;
    let bleach = e.b.z;
    let drift = e.b.w;
    let streaks = e.c.x;
    let sun = e.c.yz;
    let dirt = unpack_rgb(e.colors.x);
    let moss_color = unpack_rgb(e.colors.y);
    let sand = unpack_rgb(e.colors.z);
    // The piece's own colour and age.
    var base = base_in * a.tone;
    base = mix(base, vec3<f32>(luminance(base)), a.grey);
    let side = abs(n.y) < 0.5;
    let up = max(n.y, 0.0);
    let toward_sun = dot(n.xz, sun);
    let q = world.xz + world.y * vec2<f32>(0.37, -0.29);
    let fine = 1.0 - smoothstep(0.004, 0.02, footprint);

    // Worn arrises: paler, the coat rubbed through, rougher (and chipped along them).
    if (near_arris > 0.0) {
        let chips = smoothstep(-0.2, 0.5, noise(f.plane * 9.0)) * fine + (1.0 - fine) * 0.6;
        let worn_edge = near_arris * (0.14 * wear + edges * 0.5 * chips);
        base = base * (1.0 + worn_edge) + vec3<f32>(0.03) * near_arris * edges * chips;
        w.roughness = w.roughness + 0.12 * near_arris * edges;
    }

    // Streaks hanging from the top edge (a sill, a beam, the eaves): runs of dirt down the face,
    // narrow and wavering, fading as they fall; on upright faces.
    if (side && streaks > 0.0 && below < 8.0 * (0.6 + 1.6 * streaks)) {
        let x = dot(world.xz, vec2<f32>(-n.z, n.x));
        let run = smoothstep(0.15, 0.75, noise(vec2<f32>(x * 3.1, below * 0.25 + 4.0)) * 0.6 + noise(vec2<f32>(x * 11.0, below * 0.6)) * 0.4 * fine + 0.25);
        let hang = run * exp(-below / (0.6 + 1.6 * streaks)) * smoothstep(0.0, 0.05, below);
        let k = hang * streaks * (0.4 + 0.6 * wear);
        let stain = base * 0.5 * clamp(dirt / max(luminance(dirt), 0.02), vec3<f32>(0.5), vec3<f32>(1.5));
        base = mix(base, stain, k * 0.8);
        w.roughness = w.roughness + 0.08 * k;
    }

    // Dirt and damp from the ground: a wavering line, splashes under it, darkest at the foot.
    if (foot > 0.0 && height < foot_height) {
        let line = foot_height * (0.55 + 0.3 * noise(q * 0.9 + vec2<f32>(3.1, 1.7)) + 0.15 * noise(q * 5.0) * fine);
        let k = (1.0 - smoothstep(line * 0.35, line, height)) * foot;
        let splash = smoothstep(0.3, 0.8, noise(q * 23.0 + vec2<f32>(world.y * 17.0, 0.0))) * fine * (1.0 - smoothstep(0.0, foot_height * 0.4, height));
        let damp = k * (0.5 + 0.5 * smoothstep(-0.3, 0.5, noise(q * 1.7)));
        base = mix(base, dirt * (0.7 + 0.6 * noise(q * 3.3)) * 2.0, clamp(k * 0.35 + splash * foot * 0.25, 0.0, 1.0));
        base = base * (1.0 - 0.2 * damp);
        w.roughness = w.roughness - 0.18 * damp;
        w.occlusion = w.occlusion * (1.0 - 0.15 * k);
    }

    // Moss and lichen where it stays damp: on what faces up, on sides turned away from the sun,
    // low down; in clumps, fuzzy, with crusts of pale lichen where it is drier.
    if (growth > 0.0) {
        let shade = clamp(0.5 - 0.6 * toward_sun, 0.0, 1.0);
        let where_ = up * 0.9 + select(0.0, shade * 0.55, side) + 0.35 * (1.0 - smoothstep(0.0, foot_height * 1.5, height));
        let clump = fbm(q * 0.7 + vec2<f32>(world.y * 0.4, 5.3), 3) + 0.25 * noise(q * 6.0) * (1.0 - smoothstep(0.015, 0.06, footprint));
        let moss = smoothstep(0.55, 0.9, where_ * (0.55 + 0.6 * wear) + clump * 0.8 - 0.25 + growth * 0.35) * growth;
        var fuzz = 0.0;
        if (moss > 0.0 && footprint < 0.006) {
            fuzz = noise(q * 140.0 + vec2<f32>(world.y * 90.0, 0.0)) * (1.0 - smoothstep(0.001, 0.006, footprint));
        }
        base = mix(base, moss_color * (0.85 + 0.35 * fuzz + 0.2 * clump), moss * 0.85);
        w.roughness = w.roughness + 0.25 * moss;
        w.occlusion = w.occlusion * (1.0 - 0.15 * moss * (0.5 - 0.5 * fuzz));
        // Lichen: pale crusts in rosettes, a few centimetres across.
        // (Far away, where a rosette shrinks to a pixel or two, its average share of the face.)
        let near = 1.0 - smoothstep(0.004, 0.015, footprint);
        let fp = footprint * 9.0;
        var rosette = 0.06;
        if (near > 0.0 && moss < 1.0) {
            let c = cells(q * 9.0 + vec2<f32>(world.y * 3.0, 0.0));
            rosette = mix(0.06, (1.0 - smoothstep(0.2 - fp, 0.3 + fp, length(c.offset))) * step(0.62, c.id), near);
        }
        let lichen = rosette * smoothstep(0.2, 0.6, where_ + 0.3) * growth * wear * (1.0 - moss);
        let crust = mix(vec3<f32>(luminance(base)) * 1.35 + vec3<f32>(0.04), moss_color * 2.2 + vec3<f32>(0.08), 0.35);
        base = mix(base, crust, lichen * 0.6);
    }

    // Bleached by the sun: faces turned to it and up greyed and paled, drier.
    if (bleach > 0.0) {
        let sunlit = clamp(up * 0.8 + select(0.0, max(toward_sun, 0.0), side), 0.0, 1.0);
        if (sunlit > 0.0) {
            let blotch = 0.75 + 0.25 * fbm(q * 0.5 + vec2<f32>(2.2, 8.1), 3);
            let k = sunlit * bleach * blotch * (0.5 + 0.5 * wear);
            let pale = vec3<f32>(luminance(base)) * 1.3 + vec3<f32>(0.035);
            base = mix(base, mix(base, pale, 0.75), k);
            w.roughness = w.roughness + 0.08 * k;
        }
    }

    // Sand drifted against the foot: a bank whose top wavers along the wall, grained up close,
    // its surface leaning out from the wall, and a dusting above it.
    if (drift > 0.0) {
        let along = dot(world.xz, vec2<f32>(-f.n.z, f.n.x)) + world.y * 0.1;
        let bank = foot_height * drift * (0.25 + 0.55 * smoothstep(-0.6, 0.8, noise(vec2<f32>(along * 0.35, 1.3)) + 0.4 * noise(vec2<f32>(along * 1.4, 7.7))));
        let cover = 1.0 - smoothstep(bank - footprint - 0.01, bank + footprint + 0.01, height);
        let dust = (1.0 - smoothstep(bank, bank + foot_height * 0.8, height)) * 0.35 * drift;
        let grain = noise(q * 260.0 + vec2<f32>(world.y * 210.0, 0.0)) * (1.0 - smoothstep(0.0005, 0.003, footprint));
        let ripple = noise(vec2<f32>(along * 3.0, height * 9.0));
        let sand_tone = mix(sand, vec3<f32>(luminance(sand)), 0.2) * (0.82 + 0.1 * ripple + 0.1 * grain);
        base = mix(base, sand_tone, max(cover * select(0.4 * up, 1.0, side), dust));
        w.roughness = w.roughness + 0.2 * cover;
        w.occlusion = mix(w.occlusion, 0.9 + 0.1 * smoothstep(0.0, bank, height), cover);
        // The bank's face slopes out from the wall: the normal turns up.
        w.lean = w.lean + vec3<f32>(0.0, 0.9, 0.0) * cover * select(0.0, 1.0, side);
    }
    w.base = base;
    return w;
}
