// Projected decals (effects/decals.blood): boxes projected through the static surfaces they overlap (boxes,
// building meshes, the ground), each drawn procedurally like a dressing, filtered by the pixel's
// footprint, fading on faces turned away from it and towards the edge of the grid. A pixel reads
// the bits of its cell in the grid round the camera and draws only the decals set there.
// `Tier.High` only: elsewhere `decals_on` leaves the surface as it is.

struct DecalEntry {
    // centre, opacity
    p: vec4<f32>,
    // right / |right|², |right|
    r: vec4<f32>,
    // up / |up|², |up|
    u: vec4<f32>,
    // normal / depth, depth
    f: vec4<f32>,
    // kind, seed, colour (square roots, 8 bits a channel), glow (its hue as the colour is, its
    // brightness over `DECAL_GLOW_MOST` in the top 8 bits)
    k: vec4<u32>,
};
struct DecalBlock {
    // x: decals drawn; y: a cell's side (m); zw: the grid's corner (x, z)
    info: vec4<f32>,
    // A cell's bits are `DECAL_WORDS` words, in two vec4s, cell after cell.
    bins: array<vec4<u32>, 512>,
    decals: array<DecalEntry, 256>,
};
@group(0) @binding(8) var<uniform> decal_block: DecalBlock;

const DECAL_GRID: i32 = 16;
// Words of a cell's bits, a bit per drawn decal (effects/decals.blood `DECAL_WORDS`).
const DECAL_WORDS: u32 = 8u;
const DECAL_STAIN: u32 = 0u;
const DECAL_CRACK: u32 = 1u;
const DECAL_POSTER: u32 = 2u;
const DECAL_OFUDA: u32 = 3u;
const DECAL_SIGN: u32 = 4u;
const DECAL_CREST: u32 = 5u;
const DECAL_WEAR: u32 = 6u;
const DECAL_DIRT: u32 = 7u;
const DECAL_SOOT: u32 = 8u;
const DECAL_SHORE: u32 = 9u;
const DECAL_SLOT: u32 = 10u;
const DECAL_CLOVEN: u32 = 11u;
const DECAL_PAW: u32 = 12u;
const DECAL_BOUND: u32 = 13u;
const DECAL_SCORCH: u32 = 14u;
const DECAL_FISSURES: u32 = 15u;
const DECAL_FROST: u32 = 16u;
const DECAL_WET: u32 = 17u;
const DECAL_SPLATTER: u32 = 18u;

struct Decaled {
    base: vec3<f32>,
    roughness: f32,
    n: vec3<f32>,
    occlusion: f32,
    // Light the decals give off there (data/decals.blood `Decal.glow`), added to the surface's own.
    emit: vec3<f32>,
};

// The brightest a decal's glow is drawn, a channel (data/decals.blood `GLOW_MOST`).
const DECAL_GLOW_MOST: f32 = 8.0;

// A decal's glow (effects/decals.blood `packed_glow`), unpacked: linear light.
fn decal_glow(packed: u32) -> vec3<f32> {
    return unpack_rgb(packed) * (f32(packed >> 24u) / 255.0 * DECAL_GLOW_MOST);
}

// What one decal does where it covers: `cover` 0..1 how much, `paint` 0..1 how much of that
// replaces the colour with `color` (the rest multiplies by it), a roughness offset, occlusion, a
// lean in the decal's (right, up) frame, and how much of its glow it gives off there (0..1).
struct DecalShade {
    cover: f32,
    paint: f32,
    color: vec3<f32>,
    roughness: f32,
    occlusion: f32,
    lean: vec2<f32>,
    lit: f32,
};

// A rectangle's coverage, `half` (metres) either side, the point `p` metres from its middle, its
// edge torn by `tear` metres of noise; filtered over the pixel.
fn decal_rect(p: vec2<f32>, half: vec2<f32>, tear: f32, footprint: f32, seed: f32) -> f32 {
    let ragged = tear * (noise(p * 37.0 + seed * 13.0) * 0.6 + noise(p * 140.0 + seed * 7.0) * 0.4);
    let d = max(abs(p.x) - half.x, abs(p.y) - half.y) + ragged;
    return 1.0 - smoothstep(-footprint, footprint, d);
}

// Brushed or printed characters in a column `w` wide running down from `top` to `bottom` (local
// metres, x across from the column's middle): strokes of each glyph in its own cell.
fn glyphs(p: vec2<f32>, w: f32, top: f32, bottom: f32, footprint: f32, seed: f32) -> f32 {
    if (p.y > top || p.y < bottom || abs(p.x) > w * 0.5) {
        return 0.0;
    }
    let cell = w * 1.1;
    let row = floor((top - p.y) / cell);
    let q = vec2<f32>(p.x / w, ((top - p.y) - row * cell) / cell - 0.5);
    let id = hash2(vec2<i32>(i32(row), i32(seed * 97.0)));
    let id2 = hash2(vec2<i32>(i32(row) + 31, i32(seed * 53.0)));
    let line = max(w * 0.07, footprint * 0.8);
    // A few strokes: a horizontal, a vertical, a slant, a short dot, picked per glyph.
    var ink = 0.0;
    let h = abs(q.y - (id - 0.5) * 0.5) * cell;
    ink = max(ink, (1.0 - smoothstep(line * 0.5, line * 0.5 + footprint, h)) * step(abs(q.x), 0.42));
    let v = abs(q.x - (id2 - 0.5) * 0.5) * w;
    ink = max(ink, (1.0 - smoothstep(line * 0.5, line * 0.5 + footprint, v)) * step(abs(q.y), 0.42) * step(0.3, id2));
    let s = abs(q.x + q.y * select(-1.0, 1.0, id > 0.5)) * w * 0.7;
    ink = max(ink, (1.0 - smoothstep(line * 0.5, line * 0.5 + footprint, s)) * step(length(q), 0.45) * step(id, 0.7));
    return ink;
}

// ---- animals' prints (data/decals.blood `DecalKind.Slot` ... `Bound`) ---------------------------
// Each print is a height field: its parts (toes, pads, dew claws) sunk into the ground as far as
// each is pressed, a lip of soil pushed up round them. Laid out in units of half the decal's height
// (`u`), the toes towards +y.

// 0..1 for a decal's seed and a salt.
fn print_hash(seed: f32, salt: i32) -> f32 {
    return hash2(vec2<i32>(i32(seed * 97.0), salt));
}

// A round `ra` at `a` narrowing (or widening) to a round `rb` at `b` (Quílez's uneven capsule).
fn print_egg(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, ra: f32, rb: f32) -> f32 {
    let d = b - a;
    let h = length(d);
    let ax = d / h;
    let r = p - a;
    let q = vec2<f32>(abs(dot(r, vec2<f32>(ax.y, -ax.x))), dot(r, ax));
    let s = (ra - rb) / h;
    let c = sqrt(max(1.0 - s * s, 0.0));
    let k = dot(q, vec2<f32>(-s, c));
    if (k < 0.0) {
        return length(q) - ra;
    }
    if (k > c * h) {
        return length(q - vec2<f32>(0.0, h)) - rb;
    }
    return dot(q, vec2<f32>(c, s)) - ra;
}

// An oval of radii `r` at `c`, turned `a` radians anticlockwise (about as far as a distance).
fn print_oval(p: vec2<f32>, c: vec2<f32>, r: vec2<f32>, a: f32) -> f32 {
    let d = p - c;
    let q = vec2<f32>(d.x * cos(a) + d.y * sin(a), -d.x * sin(a) + d.y * cos(a));
    return (length(q / r) - 1.0) * min(r.x, r.y);
}

fn print_smin(a: f32, b: f32, k: f32) -> f32 {
    let h = clamp(0.5 + 0.5 * (b - a) / k, 0.0, 1.0);
    return mix(b, a, h) - k * h * (1.0 - h);
}

fn print_turn(p: vec2<f32>, about: vec2<f32>, a: f32) -> vec2<f32> {
    let d = p - about;
    return about + vec2<f32>(d.x * cos(a) + d.y * sin(a), -d.x * sin(a) + d.y * cos(a));
}

// A part pressed in: the print so far (`x` its distance, `y` how deep, 0..1) with a part at
// distance `d`, pressed `depth` deep, its wall `soft` wide.
fn print_part(acc: vec2<f32>, d: f32, depth: f32, soft: f32) -> vec2<f32> {
    // A bowl: steep at the rim, rounding off towards its floor.
    let x = clamp(-d / soft, 0.0, 1.0);
    return vec2<f32>(min(acc.x, d), max(acc.y, depth * (1.0 - (1.0 - x) * (1.0 - x))));
}

// The shape of a print of `kind` at `u`: (distance from its edge, how deep it is pressed 0..1).
fn print_shape(kind: u32, u: vec2<f32>, seed: f32, soft: f32) -> vec2<f32> {
    var acc = vec2<f32>(1e3, 0.0);
    if (kind == DECAL_SLOT) {
        // Two narrow toes, each a heart's half: round at the heel, pointed at the tip, their
        // inner edges straight and close; pressed deepest at the tips and along the hoof's wall.
        let splay = (print_hash(seed, 1) - 0.3) * 0.14;
        for (var i = 0; i < 2; i = i + 1) {
            let side = f32(i) * 2.0 - 1.0;
            let size = 1.0 + side * (print_hash(seed, 2) - 0.5) * 0.08;
            let q = print_turn(vec2<f32>(u.x * side, u.y), vec2<f32>(0.0, -0.6), -splay) / size;
            // Its outer edge bowed: an oval leaning in at its tip, cut straight inside.
            let t = max(print_oval(q, vec2<f32>(0.2, -0.05), vec2<f32>(0.3, 0.66), 0.18), 0.035 - q.x) * size;
            let tip = smoothstep(-0.5, 0.6, q.y);
            let sole = 1.0 - 0.18 * smoothstep(0.04, 0.12, -t);
            acc = print_part(acc, t, (0.7 + 0.3 * tip) * sole, soft);
        }
    } else if (kind == DECAL_CLOVEN) {
        // Broad blunt toes splayed apart, and where they show the dew claws behind, outside them.
        let splay = 0.05 + print_hash(seed, 1) * 0.12;
        let dew = step(print_hash(seed, 3), 0.75);
        for (var i = 0; i < 2; i = i + 1) {
            let side = f32(i) * 2.0 - 1.0;
            let size = 1.0 + side * (print_hash(seed, 2) - 0.5) * 0.08;
            let q = print_turn(vec2<f32>(u.x * side, u.y), vec2<f32>(0.0, -0.3), -splay) / size;
            let t = max(print_egg(q, vec2<f32>(0.34, 0.02), vec2<f32>(0.26, 0.64), 0.34, 0.22), 0.04 - q.x) * size;
            let tip = smoothstep(-0.3, 0.8, q.y);
            let sole = 1.0 - 0.15 * smoothstep(0.05, 0.16, -t);
            acc = print_part(acc, t, (0.75 + 0.25 * tip) * sole, soft);
            let claw = print_oval(vec2<f32>(u.x * side, u.y), vec2<f32>(0.64, -0.68), vec2<f32>(0.12, 0.17), -0.35);
            acc = print_part(acc, claw + (1.0 - dew), 0.6 * dew, soft);
        }
    } else if (kind == DECAL_PAW) {
        // Four oval toes, the front pair larger, the sides tilted out, clear of the chevron pad
        // behind: bare ground between them in an X. The front claws faint ahead of their toes.
        let spread = 1.0 + (print_hash(seed, 1) - 0.5) * 0.1;
        for (var i = 0; i < 2; i = i + 1) {
            let side = f32(i) * 2.0 - 1.0;
            let m = vec2<f32>(u.x * side, u.y);
            acc = print_part(acc, print_oval(m, vec2<f32>(0.155 * spread, 0.33), vec2<f32>(0.16, 0.27), -0.06), 1.0, soft);
            acc = print_part(acc, print_oval(m, vec2<f32>(0.4 * spread, -0.08), vec2<f32>(0.14, 0.24), -0.3), 0.9, soft);
            acc = print_part(acc, print_oval(m, vec2<f32>(0.18 * spread, 0.7), vec2<f32>(0.03, 0.05), -0.08), 0.4, soft * 0.6);
        }
        // The pad: one chevron, its point towards the toes.
        let pad = print_smin(
            print_oval(u, vec2<f32>(-0.08, -0.54), vec2<f32>(0.2, 0.15), 0.35),
            print_oval(u, vec2<f32>(0.08, -0.54), vec2<f32>(0.2, 0.15), -0.35),
            0.1
        );
        acc = print_part(acc, pad, 0.95, soft);
    } else if (kind == DECAL_BOUND) {
        // Two long hind feet side by side ahead, the toes' end wider and pressed deeper than the
        // heel; two small round fore feet behind, one before the other.
        let lead = select(-1.0, 1.0, print_hash(seed, 1) < 0.5);
        for (var i = 0; i < 2; i = i + 1) {
            let side = f32(i) * 2.0 - 1.0;
            let reach = (print_hash(seed, 4 + i) - 0.5) * 0.06;
            let hind = print_egg(u, vec2<f32>(side * 0.1, 0.33 + reach), vec2<f32>(side * 0.13, 0.6 + reach), 0.045, 0.078);
            acc = print_part(acc, hind, mix(0.3, 1.0, smoothstep(0.3, 0.62, u.y - reach)), soft);
        }
        let f = vec2<f32>(u.x * lead, u.y);
        acc = print_part(acc, print_oval(f, vec2<f32>(-0.035, -0.12), vec2<f32>(0.052, 0.08), 0.15), 0.85, soft);
        acc = print_part(acc, print_oval(f, vec2<f32>(0.03, -0.48), vec2<f32>(0.052, 0.08), -0.1), 0.85, soft);
    }
    return acc;
}

// A print of `kind`'s own size, half its length (metres): the animal's foot, whatever the decal's.
fn print_unit(kind: u32) -> f32 {
    if (kind == DECAL_SLOT) {
        return 0.036;
    } else if (kind == DECAL_CLOVEN) {
        return 0.042;
    } else if (kind == DECAL_PAW) {
        return 0.034;
    }
    return 0.2;
}

// How deep (metres, pressed in), the lip round it and how wide a wall is, each kind's.
fn print_depth(kind: u32) -> vec3<f32> {
    if (kind == DECAL_SLOT) {
        return vec3<f32>(0.012, 0.002, 0.005);
    } else if (kind == DECAL_CLOVEN) {
        return vec3<f32>(0.016, 0.003, 0.0065);
    } else if (kind == DECAL_PAW) {
        return vec3<f32>(0.008, 0.0015, 0.006);
    }
    return vec3<f32>(0.01, 0.0015, 0.011);
}

// The ground's height at `p` (metres from the decal's middle) where a print of `kind` is
// pressed in, and how far outside the print it is (metres).
fn print_height(kind: u32, p: vec2<f32>, unit: f32, seed: f32) -> vec2<f32> {
    let look = print_depth(kind);
    let u = p / unit;
    // Crumbled edges: soil does not take a clean outline.
    let ragged = (noise(p * 380.0 + seed * 3.1) * 0.8 + noise(p * 900.0 + seed) * 0.2) * 0.0014 / unit;
    let shape = print_shape(kind, u, seed, look.z / unit);
    let d = (shape.x + ragged) * unit;
    // Pressed soil is not smooth either: a grain in its floor.
    let grain = noise(p * 450.0 + seed * 7.0) * 0.02 * shape.y;
    let sunk = look.x * (shape.y + grain);
    let crumbs = clamp(0.45 + 0.75 * noise(p * 150.0 + seed * 5.0), 0.0, 1.0);
    let off = (d - 0.003) / 0.0035;
    // Pushed up most where the foot drove in: ahead of the toes.
    let ahead = 0.55 + 0.6 * smoothstep(-0.3, 0.9, u.y);
    let lip = look.y * crumbs * ahead * exp(-off * off);
    return vec2<f32>(lip - sunk, d);
}

// A print in the middle of the ground its animal trod (the decal's box): the ground scuffed and
// darker there, ragged, so that a line of them reads from afar where the prints themselves are
// too small to; the print at its foot's own size (a little more or less, by its seed).
// How far the point at `p`, as high as `h`, lies in the shadow its print's own wall casts from
// the sun (`sun` in the decal's frame): 0 lit, 1 in shadow.
fn print_shadow(kind: u32, p: vec2<f32>, unit: f32, seed: f32, h: f32, sun: vec3<f32>) -> f32 {
    let flat = length(sun.xy);
    if (sun.z <= 0.02 || flat < 1e-3) {
        return 0.0;
    }
    let toward = sun.xy / flat;
    let rise = sun.z / flat;
    var lit = 1.0;
    for (var k = 1; k <= 4; k = k + 1) {
        let t = 0.0025 * f32(k * k + 1);
        let above = print_height(kind, p + toward * t, unit, seed).x - (h + rise * t);
        lit = min(lit, 1.0 - smoothstep(0.0, 0.0015, above));
    }
    return 1.0 - lit;
}

fn print_shade(kind: u32, p: vec2<f32>, half: vec2<f32>, color: vec3<f32>, seed: f32, footprint: f32, sun: vec3<f32>) -> DecalShade {
    var o: DecalShade;
    let unit = print_unit(kind) * (0.94 + 0.12 * print_hash(seed, 9));
    let look = print_depth(kind);
    let h = print_height(kind, p, unit, seed);
    // Beyond its lip the ground is as it was (but for the scuffing): no slope or shadow to find.
    let near = h.y < 0.012;
    // The slope from differences a pixel apart (no finer than a millimetre), so a print far off
    // keeps its dark hollow but loses the detail it cannot show.
    var slope = vec2<f32>(0.0);
    var shade = 0.0;
    if (near) {
        let e = max(footprint, 0.0008);
        let hx = print_height(kind, p + vec2<f32>(e, 0.0), unit, seed).x;
        let hy = print_height(kind, p + vec2<f32>(0.0, e), unit, seed).x;
        slope = vec2<f32>(hx - h.x, hy - h.x) / e;
        let steep = length(slope);
        if (steep > 2.5) {
            slope = slope * (2.5 / steep);
        }
        // In the shadow of its own wall the sun does not reach its floor (the sun's light is
        // not the decal's to take away: its colour stands in for it).
        shade = print_shadow(kind, p, unit, seed, h.x, sun) * clamp(sun.z * 3.0, 0.0, 1.0);
    }
    let sunk = clamp(-h.x / look.x, 0.0, 1.0);
    let raised = clamp(h.x / look.y, 0.0, 1.0);
    // Trodden: the ground scuffed and turned up round the print, darker and lumpy, mottled and
    // ragged, strongest round the print and gone by the box's edge.
    let s = p / half;
    let blot = length(s) + 0.4 * fbm(p * 14.0 + seed * 5.0, 3);
    let lumps = noise_d(p * 90.0 + seed * 2.0);
    let scuff = (1.0 - smoothstep(0.3, 0.95, blot)) * clamp(0.75 + 0.45 * noise(p * 30.0 + seed * 3.0) + 0.2 * lumps.x, 0.0, 1.0);
    let trodden = mix(vec3<f32>(1.0), color * color, 0.7 * scuff);
    o.cover = 1.0;
    o.paint = 0.0;
    // Its floor damp and darker, the deeper the darker, and holding less of the sky.
    o.color = trodden * mix(vec3<f32>(1.0), color * color, smoothstep(0.0, 1.0, sunk)) * (1.0 + 0.05 * raised) * (1.0 - 0.4 * shade);
    o.roughness = -0.06 * sunk - 0.03 * scuff;
    o.occlusion = 1.0 - 0.3 * sunk;
    o.lean = -slope - lumps.yz * (0.0015 * 90.0) * scuff;
    // Lit from within, where it glows (data/decals.blood `Decal.glow`): its floor brightest, a halo
    // round its edge and the ground it trod faintly; seen from afar, where the print is under a
    // pixel, a glowing smudge of the trodden ground.
    let inside = 1.0 - smoothstep(-footprint, footprint, h.y);
    let halo = exp(-max(h.y, 0.0) / 0.012);
    let far = smoothstep(0.003, 0.015, footprint);
    o.lit = mix(0.7 * inside * (0.6 + 0.4 * sunk) + 0.3 * halo + 0.16 * scuff, 0.5 * scuff, far);
    return o;
}

// ---- an effect's marks (data/decals.blood `DecalKind.Scorch` ... `Splatter`) --------------------
// Round, filling the box out to a ragged rim; `s` the point in the box (-1..1 each way), `heat`
// 0..1 how hot the mark is now (its glow's brightness: embers retreat to its heart as it cools).

// The way out from the middle, as a point on a circle: noise read on it runs round the mark with
// no seam.
fn mark_way(s: vec2<f32>) -> vec2<f32> {
    let r = length(s);
    return select(vec2<f32>(1.0, 0.0), s / r, r > 1e-5);
}

fn scorch_shade(p: vec2<f32>, s: vec2<f32>, half: vec2<f32>, color: vec3<f32>, seed: f32, footprint: f32, heat: f32) -> DecalShade {
    var o: DecalShade;
    let r = length(s);
    let way = mark_way(s);
    let fine = 1.0 - smoothstep(0.004, 0.02, footprint);
    // Thrown outward: streaks of soot by the way out, reaching past the rim as fingers.
    let streaks = smoothstep(-0.1, 0.8, noise(way * 4.0 + seed * 3.0) + 0.35 * noise(way * 11.0 + seed * 5.0));
    let edge = r + 0.24 * fbm(s * 2.6 + seed * 7.0, 4) - 0.2 * streaks * smoothstep(0.3, 0.9, r);
    let mark = 1.0 - smoothstep(0.55, 0.98, edge);
    // Charred black at its heart, through soot browning towards the rim.
    let heart = 1.0 - smoothstep(0.05, 0.75, edge + 0.15 * fbm(p / half.x * 4.0 + seed, 3));
    // Pale ash flecked over the char, and a ring of it blown out to where the soot thins.
    let ash = smoothstep(0.55, 0.85, noise(p * 35.0 + seed * 9.0)) * fine * mark * (0.4 + 0.6 * smoothstep(0.3, 0.6, edge));
    // The char's crust: cracked into plates a hand across.
    let plates = cells(p / 0.11 + seed * 5.3);
    // (Box-filtered: as a crack shrinks under a pixel it thins, never widens.)
    let crack = line_coverage(plates.border * 0.11, 0.004, max(footprint, 1e-4)) * heart;
    o.cover = clamp(mark * (0.75 + 0.25 * heart), 0.0, 1.0);
    o.paint = 0.45 + 0.5 * heart;
    var c = mix(color * 2.2, color, heart) * (1.0 - 0.35 * crack);
    c = mix(c, vec3<f32>(0.32, 0.31, 0.3), ash * 0.6);
    o.color = c;
    o.roughness = 0.25 * mark;
    o.occlusion = 1.0 - 0.2 * heart - 0.3 * crack;
    let lumps = noise_d(p * 24.0 + seed * 2.0);
    o.lean = (lumps.yz * 0.05 * fine + (plates.offset * 0.11) * 0.8 * fine) * heart;
    // Embers in the cracks and in patches of the char, brightest at its heart; as it cools they
    // go out from its rim inwards.
    let hot = 1.0 - smoothstep(0.1, 0.2 + 0.65 * heat, edge);
    // Embers in patches, not everywhere: where the char is still burning.
    let patches = smoothstep(0.55, 0.85, noise(p / half.x * 2.5 + seed * 11.0) * 0.5 + 0.5 + 0.25 * heart);
    let far = smoothstep(0.02, 0.08, footprint);
    o.lit = hot * mix(crack * patches + 0.12 * patches * heart, 0.22 * patches * (0.5 + 0.5 * heart), far);
    return o;
}

fn fissures_shade(p: vec2<f32>, s: vec2<f32>, half: vec2<f32>, color: vec3<f32>, seed: f32, footprint: f32, heat: f32) -> DecalShade {
    var o: DecalShade;
    let r = length(s);
    let a = atan2(s.y, s.x);
    // Five to eight cracks out from the middle, each wandering as it goes, and as many forks
    // from halfway out.
    let arms = 5.0 + floor(hash2(vec2<i32>(i32(seed * 59.0), 3)) * 4.0);
    let wander = 0.35 * fbm(vec2<f32>(r * 3.5, seed * 3.0), 3);
    let t = a * arms / (2.0 * PI) + wander + hash2(vec2<i32>(i32(seed * 23.0), 5));
    let along = abs(fract(t + 0.5) - 0.5) * 2.0 * PI / arms * r * half.x;
    let t2 = a * arms * 2.0 / (2.0 * PI) + 0.5 * fbm(vec2<f32>(r * 5.0, seed * 7.0), 3) + 0.25;
    let fork = abs(fract(t2 + 0.5) - 0.5) * 2.0 * PI / (arms * 2.0) * r * half.x;
    let reach = 1.0 - smoothstep(0.65, 1.0, r + 0.15 * noise(vec2<f32>(a * 3.0, seed)));
    let width = half.x * 0.022 * (1.0 - 0.7 * r) + 0.002;
    let main = line_coverage(along, width, footprint) * reach;
    let forks = line_coverage(fork, width * 0.6, footprint) * smoothstep(0.35, 0.5, r) * (1.0 - smoothstep(0.55, 0.85, r)) * step(0.4, noise(vec2<f32>(t2, seed)) * 0.5 + 0.5);
    let crack = max(main, forks);
    // The ground between them heaved and broken, darker towards the middle, its plates tipped out.
    let heave = (1.0 - smoothstep(0.2, 0.95, r + 0.2 * fbm(s * 3.0 + seed, 3)));
    o.cover = max(crack, 0.3 * heave);
    o.paint = 0.0;
    o.color = mix(mix(vec3<f32>(1.0), color, 0.5), color * 0.4, crack);
    o.roughness = 0.08 * heave;
    o.occlusion = 1.0 - 0.75 * crack - 0.1 * heave;
    o.lean = -mark_way(s) * 0.25 * heave * (0.5 + 0.5 * noise(vec2<f32>(t * 2.0, r * 4.0)));
    // Light down the cracks (molten, charged), brightest near the middle; as it fades, from
    // their tips inwards.
    let hot = 1.0 - smoothstep(0.15, 0.25 + 0.7 * heat, r);
    o.lit = crack * hot + 0.25 * (1.0 - smoothstep(0.0, 0.18, r)) * hot;
    return o;
}

fn frost_shade(p: vec2<f32>, s: vec2<f32>, color: vec3<f32>, seed: f32, footprint: f32) -> DecalShade {
    var o: DecalShade;
    let r = length(s);
    let way = mark_way(s);
    let fine = 1.0 - smoothstep(0.003, 0.015, footprint);
    let edge = r + 0.22 * fbm(s * 3.5 + seed * 5.0, 4);
    let body = 1.0 - smoothstep(0.5, 0.9, edge);
    // Fronds of ice feathering its rim: streaks out along the way out, combed across.
    let comb = abs(noise(way * 30.0 + seed * 3.0)) * (0.6 + 0.4 * abs(noise(p * 60.0 + seed)));
    let fronds = smoothstep(0.25, 0.6, comb) * smoothstep(0.45, 0.8, edge) * (1.0 - smoothstep(0.85, 1.05, edge));
    let thick = 1.0 - smoothstep(0.0, 0.8, edge);
    o.cover = clamp(body * (0.55 + 0.45 * thick) + fronds * 0.7, 0.0, 1.0);
    o.paint = 0.75;
    o.color = color * (0.88 + 0.12 * noise(p * 25.0 + seed) * fine);
    o.roughness = 0.1 * fronds - 0.35 * body * thick;
    o.occlusion = 1.0;
    // Facets of its crystals glinting.
    let facets = noise_d(p * 90.0 + seed * 4.0);
    o.lean = facets.yz * 0.004 * 90.0 * fine * body;
    return o;
}

fn wet_shade(p: vec2<f32>, s: vec2<f32>, color: vec3<f32>, seed: f32) -> DecalShade {
    var o: DecalShade;
    let r = length(s);
    let edge = r + 0.3 * fbm(s * 3.0 + seed * 9.0, 4);
    let wet = 1.0 - smoothstep(0.55, 0.95, edge);
    // Standing water at its heart, where the ground holds it.
    let pool = 1.0 - smoothstep(0.15, 0.4, edge + 0.15 * noise(p * 1.5 + seed));
    o.cover = wet * 0.95;
    o.paint = 0.0;
    o.color = color * (1.0 - 0.15 * pool);
    o.roughness = -0.45 * wet - 0.4 * pool;
    o.occlusion = 1.0;
    o.lean = vec2<f32>(0.0);
    return o;
}

// The drops of a splatter thrown over one layer of cells `scale` to its half width: at most one a
// cell, kept clear of its edges so no neighbour is asked; drawn out along the way it was thrown,
// fewer and finer towards the rim. How much of the pixel is under one.
fn splatter_drops(s: vec2<f32>, scale: f32, most: f32, seed: f32, blur: f32) -> f32 {
    // Its cells laid from a corner of its own, and its rolls its own.
    let shift = vec2<f32>(fract(seed * 0.73), fract(seed * 0.37));
    let q = s * scale + shift;
    let cell = floor(q);
    let id = vec2<i32>(cell) + vec2<i32>(i32(seed * 13.0), i32(seed * 7.0));
    let there = hash2(id);
    let size = hash2(id + vec2<i32>(57, 113));
    let radius = most * (0.2 + 0.8 * size * size);
    let room = 0.5 - radius * 1.6;
    let at = cell + 0.5 + (vec2<f32>(hash2(id + vec2<i32>(19, 7)), hash2(id + vec2<i32>(3, 41))) * 2.0 - 1.0) * room;
    let landed = (at - shift) / scale;
    let flown = length(landed);
    let shown = step(there, 0.95 - 0.95 * smoothstep(0.35, 0.95, flown));
    let way = mark_way(landed);
    let d = q - at;
    let along = dot(d, way) / (1.0 + 0.6 * smoothstep(0.2, 0.8, flown));
    let across = dot(d, vec2<f32>(-way.y, way.x));
    let edge = length(vec2<f32>(along, across)) - radius;
    return shown * (1.0 - smoothstep(-blur * scale, blur * scale, edge));
}

fn splatter_shade(s: vec2<f32>, half: vec2<f32>, color: vec3<f32>, seed: f32, footprint: f32) -> DecalShade {
    var o: DecalShade;
    let r = length(s);
    let way = mark_way(s);
    let blur = max(footprint / max(half.x, 1e-3), 0.004);
    // Its body: a lopsided pool, lobed, with a few fingers thrown out past it.
    let thrown = smoothstep(0.35, 0.95, noise(way * 3.5 + seed * 3.0) * 0.6 + 0.5 * noise(way * 9.0 + seed * 5.0) + 0.35);
    let edge = r + 0.3 * fbm(s * 2.8 + seed * 7.0, 4) - 0.26 * thrown;
    let pool = 1.0 - smoothstep(0.3 - blur, 0.33 + blur, edge);
    // Round it the drops: a few heavy ones, and a finer spray between them.
    let drops = max(splatter_drops(s, 5.0, 0.24, seed, blur), splatter_drops(s, 12.0, 0.2, seed + 3.7, blur));
    let mark = max(pool, drops);
    // Thick where it stands, thin and soaked in towards its rim.
    let thick = 1.0 - smoothstep(0.05, 0.32, edge);
    o.cover = mark * mix(0.86, 0.97, thick);
    o.paint = 0.9;
    o.color = color * mix(1.5, 1.0, thick);
    // (Wet, but not a mirror: thin on the ground, a gloss would turn it the colour of the sky.)
    o.roughness = -0.12 * mark;
    o.occlusion = 1.0;
    o.lean = vec2<f32>(0.0);
    return o;
}

// What decal `kind` does at `p` (metres from its middle), `heat` 0..1 how hot it glows now.
fn decal_shade(kind: u32, p: vec2<f32>, half: vec2<f32>, color: vec3<f32>, seed: f32, footprint: f32, sun: vec3<f32>, heat: f32) -> DecalShade {
    var o: DecalShade;
    o.cover = 0.0;
    o.paint = 0.0;
    o.color = color;
    o.roughness = 0.0;
    o.occlusion = 1.0;
    o.lean = vec2<f32>(0.0);
    o.lit = 0.0;
    if (kind >= DECAL_SLOT && kind <= DECAL_BOUND) {
        return print_shade(kind, p, half, color, seed, footprint, sun);
    }
    let s = p / half;
    if (kind == DECAL_SCORCH) {
        return scorch_shade(p, s, half, color, seed, footprint, heat);
    } else if (kind == DECAL_FISSURES) {
        return fissures_shade(p, s, half, color, seed, footprint, heat);
    } else if (kind == DECAL_FROST) {
        return frost_shade(p, s, color, seed, footprint);
    } else if (kind == DECAL_WET) {
        return wet_shade(p, s, color, seed);
    } else if (kind == DECAL_SPLATTER) {
        return splatter_shade(s, half, color, seed, footprint);
    }
    let fine = 1.0 - smoothstep(0.002, 0.01, footprint);
    if (kind == DECAL_STAIN) {
        // A blotch, darker at its rim where the water dried, ragged.
        let r = length(s) + 0.35 * fbm(p * 2.5 + seed * 11.0, 4);
        let blot = 1.0 - smoothstep(0.75, 0.95, r);
        let rim = smoothstep(0.55, 0.85, r) * blot;
        o.cover = blot * (0.55 + 0.3 * rim);
        o.color = color;
        o.roughness = -0.1 * blot;
    } else if (kind == DECAL_CRACK) {
        // A jagged crack along its width, with a branch or two; the plaster lifts beside it.
        let path = 0.35 * fbm(vec2<f32>(p.x * 1.6 + seed * 5.0, seed), 4) * half.y;
        let branch_at = (hash2(vec2<i32>(i32(seed * 31.0), 2)) - 0.5) * half.x;
        let branch = (p.x - branch_at) * 0.8 + 0.2 * half.y * fbm(vec2<f32>(p.y * 3.0, seed * 3.0), 3);
        let taper = 1.0 - smoothstep(0.6, 1.0, abs(s.x));
        let width = (0.0015 + 0.003 * taper) * (0.5 + 0.5 * fine);
        let main = line_coverage(p.y - path, width, footprint) * taper;
        let side = line_coverage(branch, width * 0.6, footprint) * step(p.y, path) * (1.0 - smoothstep(0.0, half.y * 0.8, path - p.y)) * taper;
        let crack = max(main, side);
        let lip = (1.0 - smoothstep(width, width + 0.012, abs(p.y - path))) * taper * fine;
        o.cover = crack;
        o.color = vec3<f32>(0.12);
        o.occlusion = 1.0 - 0.6 * crack - 0.15 * lip;
        o.lean = vec2<f32>(0.0, sign(p.y - path) * 0.3 * lip);
    } else if (kind == DECAL_POSTER) {
        // Paper pasted up: a heading, blocks of text lines, a red stamp, torn at its corners.
        let paper = decal_rect(p, half * 0.98, 0.012 + 0.01 * step(0.7, abs(s.x * s.y)), footprint, seed);
        let margin = half * vec2<f32>(0.85, 0.88);
        let heading = step(abs(s.x), 0.8) * step(0.62, s.y) * step(s.y, 0.82);
        let rows = fract(s.y * 7.0 + 0.5);
        let ragged_right = 0.4 + 0.5 * hash2(vec2<i32>(i32(floor(s.y * 7.0 + 0.5)), i32(seed * 17.0)));
        let text = step(abs(rows - 0.5), 0.12) * step(s.y, 0.5) * step(-0.75, s.y) * step(abs(s.x), 0.8) * step(s.x, -0.8 + ragged_right * 1.6);
        let ink_text = text * mix(0.6, 1.0, fine) + heading;
        let stamp_at = vec2<f32>(0.55, -0.6) * margin;
        let stamp = line_coverage(length(p - stamp_at) - 0.25 * min(half.x, half.y), 0.006, footprint);
        let faded = 0.7 + 0.3 * noise(p * 4.0 + seed);
        o.cover = paper;
        o.paint = 1.0;
        var c = color * (0.9 + 0.1 * noise(p * 60.0) * fine) * faded;
        c = mix(c, vec3<f32>(0.04), min(ink_text, 1.0) * 0.85 * faded);
        c = mix(c, vec3<f32>(0.45, 0.04, 0.03), stamp * 0.8);
        o.color = c;
        o.roughness = 0.15;
        o.lean = vec2<f32>(noise(p * 30.0), noise(p * 30.0 + 4.0)) * 0.05 * fine;
    } else if (kind == DECAL_OFUDA) {
        // A narrow strip of paper, a column of brushed characters, a red seal low on it.
        let paper = decal_rect(p, half, 0.004, footprint, seed);
        let ink = glyphs(p, half.x * 1.1, half.y * 0.82, -half.y * 0.35, footprint, seed);
        let seal_at = vec2<f32>(0.0, -half.y * 0.62);
        let seal = 1.0 - smoothstep(-footprint, footprint, max(abs(p.x - seal_at.x), abs(p.y - seal_at.y)) - half.x * 0.42);
        o.cover = paper;
        o.paint = 1.0;
        var c = color * (0.92 + 0.08 * noise(p * 80.0) * fine);
        c = mix(c, vec3<f32>(0.02), ink * 0.9);
        c = mix(c, vec3<f32>(0.5, 0.03, 0.02), seal * 0.85);
        o.color = c;
        o.roughness = 0.12;
    } else if (kind == DECAL_SIGN) {
        // A painted board: its field in the colour inside a pale border, a column or two of
        // characters, the paint flaking.
        let field = decal_rect(p, half, 0.0, footprint, seed);
        let border = 1.0 - decal_rect(p, half - vec2<f32>(min(half.x, half.y) * 0.1), 0.0, footprint, seed);
        let columns = select(1.0, 2.0, half.x > half.y * 0.6);
        let col_w = half.x * 2.0 / columns;
        let cx = (fract((p.x + half.x) / col_w) - 0.5) * col_w;
        let ink = glyphs(vec2<f32>(cx, p.y), col_w * 0.55, half.y * 0.8, -half.y * 0.8, footprint, seed + floor((p.x + half.x) / col_w));
        let flake = smoothstep(0.55, 0.75, fbm(p * 6.0 + seed * 3.0, 4)) * fine;
        let light = vec3<f32>(0.85, 0.8, 0.68);
        o.cover = field * (1.0 - flake);
        o.paint = 1.0;
        o.color = mix(mix(color, light, border), mix(light, vec3<f32>(0.03), step(0.5, luminance(color))), ink * (1.0 - border));
        o.roughness = -0.1;
    } else if (kind == DECAL_CREST) {
        // A mon: a ring round petals, the number of petals by its seed.
        let r = length(s);
        let petals = 3.0 + floor(hash2(vec2<i32>(i32(seed * 41.0), 9)) * 6.0);
        let a = atan2(s.y, s.x);
        let petal = abs(cos(a * petals * 0.5));
        let fp = footprint / max(min(half.x, half.y), 1e-3);
        let ring = line_coverage(r - 0.88, 0.06, fp);
        let shape = 1.0 - smoothstep(-fp, fp, r - (0.18 + 0.55 * pow(petal, 3.0)));
        let hub = 1.0 - smoothstep(-fp, fp, r - 0.14);
        o.cover = max(max(ring, shape * (1.0 - hub * 0.7)), 0.0) * (1.0 - smoothstep(0.95, 1.0, r));
        o.paint = 1.0;
        o.color = color;
        o.roughness = -0.05;
    } else if (kind == DECAL_WEAR) {
        // Rubbed: the paint and grime worn off in patches, paler and rougher.
        let patch_ = smoothstep(0.1, 0.5, 1.0 - length(s) + 0.5 * fbm(p * 3.0 + seed * 7.0, 4));
        o.cover = patch_;
        o.color = vec3<f32>(1.3) * color;
        o.roughness = 0.12 * patch_;
    } else if (kind == DECAL_DIRT || kind == DECAL_SOOT) {
        // Rising from its bottom edge: dirt in a ragged band, soot in a plume spreading upwards.
        let from_bottom = (s.y + 1.0) * 0.5;
        if (kind == DECAL_DIRT) {
            let top = 0.55 + 0.25 * noise(vec2<f32>(p.x * 3.0, seed)) + 0.15 * noise(vec2<f32>(p.x * 13.0, seed));
            o.cover = (1.0 - smoothstep(top * 0.5, top, from_bottom)) * (1.0 - smoothstep(0.85, 1.0, abs(s.x)));
        } else {
            let spread = 0.35 + 0.65 * from_bottom;
            let streak = 0.75 + 0.25 * noise(vec2<f32>(s.x * 7.0, from_bottom * 2.0 + seed));
            o.cover = (1.0 - smoothstep(spread * 0.4, spread, abs(s.x))) * (1.0 - smoothstep(0.3, 1.0, from_bottom)) * streak;
        }
        o.color = color;
        o.roughness = 0.08 * o.cover;
    } else if (kind == DECAL_SHORE) {
        // A wet band below a wavering line (along its width), a pale tide mark along the line.
        let line = 0.6 * noise(vec2<f32>(p.x * 0.8, seed)) * 0.5 + 0.15 * noise(vec2<f32>(p.x * 5.0, seed));
        let wet = 1.0 - smoothstep(line - 0.08, line, s.y);
        let fpy = footprint / max(half.y, 1e-3);
        let mark = line_coverage(s.y - line - 0.04, 0.03, fpy);
        o.cover = max(wet, mark) * (1.0 - smoothstep(0.85, 1.0, abs(s.x)));
        o.color = mix(color, vec3<f32>(1.5), mark / max(o.cover, 1e-3));
        o.roughness = -0.4 * wet;
    }
    return o;
}

// The decals over a surface at `world` with shading normal `n` (geometric `geometric`).
fn decals_on(base: vec3<f32>, roughness: f32, n: vec3<f32>, geometric: vec3<f32>, world: vec3<f32>, footprint: f32) -> Decaled {
    var out: Decaled;
    out.base = base;
    out.roughness = roughness;
    out.n = n;
    out.occlusion = 1.0;
    out.emit = vec3<f32>(0.0);
    let count = u32(decal_block.info.x);
    if (count == 0u) {
        return out;
    }
    let cell = vec2<i32>(floor((world.xz - decal_block.info.zw) / decal_block.info.y));
    if (any(cell < vec2<i32>(0)) || any(cell >= vec2<i32>(DECAL_GRID))) {
        return out;
    }
    let reach = decal_block.info.y * f32(DECAL_GRID) * 0.5;
    let away = length(world - view.eye.xyz);
    let fade_far = 1.0 - smoothstep(reach * 0.7, reach * 0.95, away);
    let first = u32(cell.y * DECAL_GRID + cell.x) * (DECAL_WORDS / 4u);
    for (var word = 0u; word < DECAL_WORDS; word = word + 1u) {
        var mask = decal_block.bins[first + word / 4u][word % 4u];
        loop {
            if (mask == 0u) {
                break;
            }
            // The lowest bit set (a power of two, so its logarithm is exact; WebGL2's shading
            // language has no bit scan).
            let lowest = mask & (~mask + 1u);
            let bit = u32(round(log2(f32(lowest))));
            mask = mask ^ lowest;
            let e = decal_block.decals[word * 32u + bit];
            let rel = world - e.p.xyz;
            let local = vec3<f32>(dot(rel, e.r.xyz), dot(rel, e.u.xyz), dot(rel, e.f.xyz));
            if (any(abs(local) > vec3<f32>(1.0))) {
                continue;
            }
            let normal = e.f.xyz * e.f.w;
            let facing = smoothstep(0.2, 0.5, dot(geometric, normal));
            let through = 1.0 - smoothstep(0.6, 1.0, abs(local.z));
            let weight = e.p.w * facing * through * fade_far;
            if (weight <= 0.0) {
                continue;
            }
            let half = vec2<f32>(e.r.w, e.u.w);
            // The sun in the decal's own frame (along its width, its height, out of it).
            let sun = vec3<f32>(dot(scene.sun_dir.xyz, e.r.xyz) * e.r.w, dot(scene.sun_dir.xyz, e.u.xyz) * e.u.w, dot(scene.sun_dir.xyz, normal));
            // How hot it glows now: its glow's brightness, whole from 2.
            let heat = clamp(f32(e.k.w >> 24u) / 255.0 * DECAL_GLOW_MOST * 0.5, 0.0, 1.0);
            let d = decal_shade(e.k.x, local.xy * half, half, unpack_rgb(e.k.z), f32(e.k.y % 4096u) * 0.618, footprint, sun, heat);
            let k = clamp(d.cover * weight, 0.0, 1.0);
            let tinted = out.base * d.color;
            out.base = mix(out.base, mix(tinted, d.color, d.paint), k);
            out.roughness = clamp(out.roughness + d.roughness * k + (0.85 - out.roughness) * 0.3 * d.paint * k, 0.04, 1.0);
            out.occlusion = out.occlusion * mix(1.0, d.occlusion, k);
            if (e.k.w != 0u) {
                out.emit = out.emit + decal_glow(e.k.w) * clamp(d.lit, 0.0, 1.0) * weight;
            }
            let right = e.r.xyz * e.r.w;
            let up = e.u.xyz * e.u.w;
            out.n = normalize(out.n + (right * d.lean.x + up * d.lean.y) * k);
        }
    }
    return out;
}
