// VFX (effects/vfx_draw.blood): flipbook sprites, ribbons and parametric meshes drawn from the library's
// textures. What every VFX module shares: the library's bindings, the vertex shaders and what a
// sprite's flipbook or a material shows. Prepended with common.wgsl (view, scene, lighting, fog)
// and the effects' detail (effects_full.wgsl or effects_low.wgsl: `VFX_MOTION`); followed by
// the scene's fragment shaders (vfx_draw.wgsl: drawn with the other soft sprites,
// base/soft_order.blood) or the distortions' (vfx_distort.wgsl, `High`: pushing the scene's copy about).

@group(1) @binding(0) var vfx_layers: texture_2d_array<f32>;
@group(1) @binding(1) var vfx_sampler: sampler;
@group(1) @binding(2) var vfx_ramps: texture_2d<f32>;

const VFX_BOOKS: u32 = 32u;
// Rows a book takes in the tables (effects/vfx_library.blood `BOOK_BYTES`).
const VFX_BOOK_ROWS: u32 = 3u;
const VFX_MATERIALS: u32 = 64u;
const VFX_RAMP_WIDTH: f32 = 64.0;
const VFX_MESH_COLUMNS: u32 = 48u;
const VFX_MESH_ROWS: u32 = 12u;
const VFX_FLAT: u32 = 0x10000u;
// A material's flags (shape.w, `VfxMaterial.one_sided`, `VfxMaterial.distorts`).
const VFX_ONE_SIDED: u32 = 1u;
const VFX_DISTORT: u32 = 2u;
// Its colour alone: no texture, no ramp (`VfxMaterial.plain`).
const VFX_PLAIN: u32 = 4u;
const VFX_PI: f32 = 3.14159265;

struct VfxMaterial {
    // x: the slot its layer is in (-1: not in, clear), y: channel, zw: scroll along u and v per second
    main: vec4<f32>,
    // xy: repeats along u and v; z: the second layer's slot (-1: not in), w: its channel
    tiling: vec4<f32>,
    // xy: the second's scroll; z: how far it pushes the first about; w: how much it eats away
    second: vec4<f32>,
    // x: ramp, y: emissive, z: how much it hides, w: erosion
    look: vec4<f32>,
    // x: edge softness across v, y: fade along u (a power), z: rim (a power), w: flags
    shape: vec4<f32>,
    // x: how much of it is lit by the scene (0: a glow), y: its relief; z: how fast it falls off from
    // its middle line (0: not); w unused
    light: vec4<f32>,
};

struct VfxTables {
    // Per book: (cols, rows, frames, motion scale), (pivot x, pivot y, A's slot, flags: 1 looped,
    // 2 liquid), (B's slot, unused). A slot of -1 is a layer not in the array: it draws clear.
    books: array<vec4<f32>, 96>,
    materials: array<VfxMaterial, 64>,
};

@group(1) @binding(3) var<uniform> vfx_tables: VfxTables;

fn vfx_brightest(c: vec3<f32>) -> f32 {
    return max(c.r, max(c.g, c.b));
}

// The light a ramp gives at `t` (0..1).
fn vfx_ramp(ramp: f32, t: f32) -> vec3<f32> {
    let rows = f32(textureDimensions(vfx_ramps).y);
    let u = (clamp(t, 0.0, 1.0) * (VFX_RAMP_WIDTH - 1.0) + 0.5) / VFX_RAMP_WIDTH;
    // Rounded: a sprite's ramp comes interpolated across its quad, a constant but not exactly.
    let v = (clamp(floor(ramp + 0.5), 0.0, rows - 1.0) + 0.5) / rows;
    return vfx_shown(textureSampleLevel(vfx_ramps, vfx_sampler, vec2<f32>(u, v), 0.0).rgb);
}

// Light a VFX gives off (a ramp's), as the scene is to hold it so that the picture shows it as
// the ramp says under the scene's grade. A ramp says how its fire is to look; a dark scene's
// exposure (a night's: stops up for the moonlit ground) would put every part of it at the top of
// the tone curve, one pale colour from its heart to its skin. So the light is held against any
// lift above 1, and a little under it (VFX_GLOW_DEEPEN: against the dark a fire a stop lower is
// as bright to the eye and keeps more of its orange), and against the grade's white balance. The
// night's grey and blue (`night_dim` in tone.wgsl) take only light too dim for the eye's cones,
// so a fire keeps its colour by night as by day, but for its faintest smoky skin.
const VFX_GLOW_DEEPEN: f32 = 0.15;

fn vfx_shown(light: vec3<f32>) -> vec3<f32> {
    let grade = scene.display;
    let balance = max(scene.balance.rgb, vec3<f32>(0.05));
    let luma = vec3<f32>(0.2126, 0.7152, 0.0722);
    let lift = max(grade.x, 1.0);
    return light * (dot(balance, luma) / balance) / (lift * min(pow(lift, VFX_GLOW_DEEPEN), 2.83));
}

// Laid over what is behind it: `light` (premultiplied by `opacity` where it is reflected), seen
// through the air in front, covering `cover` of the pixel.
fn vfx_out(light: vec3<f32>, opacity: f32, cover: f32, fog_keep: vec3<f32>, fog_add: vec3<f32>) -> vec4<f32> {
    let o = clamp(opacity, 0.0, 1.0);
    let seen = max(light, vec3<f32>(0.0)) * fog_keep + fog_add * o;
    let stored = encode_hdr(seen).rgb;
    let c = clamp(cover, 0.0, 1.0);
    return vec4<f32>(stored * c, clamp(mix(vfx_brightest(stored), 1.0, o), 0.0, 1.0) * c);
}

// The camera's right and up in the world.
fn vfx_camera_right() -> vec3<f32> {
    return vec3<f32>(view.view[0].x, view.view[1].x, view.view[2].x);
}

fn vfx_camera_up() -> vec3<f32> {
    return vec3<f32>(view.view[0].y, view.view[1].y, view.view[2].y);
}

// ---- sprites ------------------------------------------------------------------------------------

struct SpriteIn {
    @builtin(vertex_index) corner: u32,
    // xyz: where its book's pivot lies; w: half its frame's width
    @location(0) position: vec4<f32>,
    // rgb: albedo; a: alpha
    @location(1) tint: vec4<f32>,
    // xyz: axis; w: spin
    @location(2) axis: vec4<f32>,
    @location(3) book: u32,
    // x: frame, y: ramp, z: emissive, w: erosion
    @location(4) look: vec4<f32>,
    // x: seed, y: soft, z: lit
    @location(5) extra: vec3<f32>,
};

struct SpriteOut {
    @builtin(position) clip: vec4<f32>,
    // xy: where in its frame (0..1 across, 0..1 down); z: frame; w: book
    @location(0) uv_frame: vec4<f32>,
    // x: ramp, y: emissive, z: erosion, w: alpha (thinned near the eye)
    @location(1) look: vec4<f32>,
    // rgb: albedo; a: how much it is lit
    @location(2) tint_lit: vec4<f32>,
    // xyz: the way to the sun in its frame (across, up, towards the eye); w: the sun's share
    // past the shadow maps and clouds
    @location(3) sun: vec4<f32>,
    // rgb: the local lights' light where it is; a: soft distance
    @location(4) local_light: vec4<f32>,
    // xyz: the way they come from in its frame; w: its view depth here
    @location(5) local_way: vec4<f32>,
    // The sky's light from above it and from below it.
    @location(6) sky_up: vec3<f32>,
    @location(7) sky_down: vec3<f32>,
    @location(8) fog_keep: vec3<f32>,
    @location(9) fog_add: vec3<f32>,
};

@vertex
fn vs_sprite(in: SpriteIn) -> SpriteOut {
    var out: SpriteOut;
    let book = in.book & 0xffffu;
    let lying = (in.book & VFX_FLAT) != 0u;
    let b1 = vfx_tables.books[book * VFX_BOOK_ROWS + 1u];
    let pivot = b1.xy;
    let cu = f32(in.corner & 1u);
    let cv = f32(in.corner >> 1u);

    let center = in.position.xyz;
    let size = max(in.position.w, 1e-4);
    let to_center = center - view.eye.xyz;
    let eye_distance = max(length(to_center), 1e-4);
    let forward = to_center / eye_distance;

    // Its plane and axes: facing the eye (upright on screen, or its up turned along its axis), or
    // lying in the plane facing its axis.
    var facing = -forward;
    var right: vec3<f32>;
    var up: vec3<f32>;
    var stretch = 0.0;
    let axis = in.axis.xyz;
    if (lying) {
        facing = normalize(select(vec3<f32>(0.0, 1.0, 0.0), axis, dot(axis, axis) > 1e-12));
        let helper = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(facing.y) > 0.9);
        right = normalize(cross(helper, facing));
        up = cross(facing, right);
    } else {
        let r = cross(forward, vfx_camera_up());
        right = normalize(select(vfx_camera_right(), r, dot(r, r) > 1e-6));
        up = cross(facing, right);
        let along = axis - facing * dot(axis, facing);
        if (dot(along, along) > 1e-8) {
            up = normalize(along);
            right = cross(up, facing);
            stretch = length(axis);
        }
    }
    let turn = vec2<f32>(cos(in.axis.w), sin(in.axis.w));
    var axis_x = right * turn.x + up * turn.y;
    let axis_y = up * turn.x - right * turn.y;

    // No two alike: half of them mirrored, each a little wider or taller than its book's frame and
    // leaning its own way (a stretched one keeps its line, one whose book reads one way is drawn as it
    // is). Free: the quad's corners, not its pixels.
    let roll = fract(in.extra.x * vec3<f32>(61.7, 97.3, 41.9)) - 0.5;
    let one_way = (u32(b1.w + 0.5) & 4u) != 0u;
    let own = select(0.0, 1.0, stretch <= 0.0 && !one_way);
    let mirror = select(1.0, -1.0, roll.x > 0.0 && !one_way);
    axis_x = axis_x * mirror;
    let width = 2.0 * size;
    let wide = 1.0 + 0.24 * roll.y * own;
    let x = (cu - pivot.x) * width * wide;
    let y = (pivot.y - cv) * (width / wide + stretch);
    let world = center + axis_x * (x + y * 0.3 * roll.z * own) + axis_y * y;
    out.clip = view.view_proj * vec4<f32>(world, 1.0);
    let depth = max(-(view.view * vec4<f32>(world, 1.0)).z, 1e-3);
    // Thinning out as the eye comes into it.
    let near = smoothstep(0.3, 1.3, max(-(view.view * vec4<f32>(center, 1.0)).z, 1e-3) / size);
    out.uv_frame = vec4<f32>(cu, cv, in.look.x, f32(book));
    out.look = vec4<f32>(in.look.y, in.look.z, in.look.w, clamp(in.tint.a, 0.0, 1.0) * near);
    out.tint_lit = vec4<f32>(in.tint.rgb, clamp(in.extra.z, 0.0, 1.0));

    let towards_eye = facing * select(1.0, -1.0, dot(facing, forward) > 0.0);
    let sun = scene.sun_dir.xyz;
    out.sun = vec4<f32>(dot(sun, axis_x), dot(sun, axis_y), dot(sun, towards_eye), 1.0);
    out.local_light = vec4<f32>(0.0, 0.0, 0.0, max(in.extra.y, 0.0));
    out.local_way = vec4<f32>(0.0, 0.0, 0.0, depth);
    out.sky_up = vec3<f32>(0.0);
    out.sky_down = vec3<f32>(0.0);
    if (in.extra.z > 0.0) {
        // The scene's light gathered half way in from the corner, as every soft sprite's is
        // (particles.wgsl): a cloud's sprite is metres across, and lit at its middle alone it is
        // one flat sheet beside a lantern.
        let at = mix(center, world, 0.5);
        out.sun.w = air_shadow(at, max(-(view.view * vec4<f32>(at, 1.0)).z, 1e-3));
        let local = point_gathered(at);
        out.local_light = vec4<f32>(soft_lamps(local.light), out.local_light.w);
        out.local_way = vec4<f32>(dot(local.way, axis_x), dot(local.way, axis_y), dot(local.way, towards_eye), depth);
        out.sky_up = sh_irradiance(axis_y);
        out.sky_down = sh_irradiance(-axis_y);
    }
    out.fog_add = apply_fog(vec3<f32>(0.0), center);
    out.fog_keep = apply_fog(vec3<f32>(1.0), center) - out.fog_add;
    return out;
}

// A texel of the library's layers at `uv` in `slot`, read over `dx`, `dy`: clear for a layer
// not in the array (a slot of -1, effects/vfx_library.blood `NO_SLOT`), as a layer never written is.
fn vfx_texel(uv: vec2<f32>, slot: i32, dx: vec2<f32>, dy: vec2<f32>) -> vec4<f32> {
    let texel = textureSampleGrad(vfx_layers, vfx_sampler, uv, max(slot, 0), dx, dy);
    return select(vec4<f32>(0.0), texel, slot >= 0);
}

// `vfx_texel` read at mip level `lod`.
fn vfx_texel_level(uv: vec2<f32>, slot: i32, lod: f32) -> vec4<f32> {
    let texel = textureSampleLevel(vfx_layers, vfx_sampler, uv, max(slot, 0), lod);
    return select(vec4<f32>(0.0), texel, slot >= 0);
}

// A frame cell's texel coordinates: `uv` (0..1 in the cell) kept off its edges by half a texel.
fn vfx_cell(n: i32, cols: f32, rows: f32, uv: vec2<f32>, texel: vec2<f32>) -> vec2<f32> {
    let c = vec2<f32>(f32(n % i32(cols)), f32(n / i32(cols)));
    return (c + clamp(uv, texel, vec2<f32>(1.0) - texel)) / vec2<f32>(cols, rows);
}

// How much light reaches the gas from `way` (in its frame: across, up, towards the eye), from
// its six-way lightmaps: right, top, left, bottom; front and back worked out from them.
fn vfx_six(way: vec3<f32>, r: f32, t: f32, l: f32, b: f32, front: f32, back: f32) -> f32 {
    return max(way.x, 0.0) * r + max(-way.x, 0.0) * l + max(way.y, 0.0) * t + max(-way.y, 0.0) * b
        + max(way.z, 0.0) * front + max(-way.z, 0.0) * back;
}

// The two frames of its book a sprite blends between and how far it is from the first to the
// second (wrapping in a looped book, held at the ends of another), and where they lie.
struct VfxFrames {
    n0: i32,
    n1: i32,
    t: f32,
    cols: f32,
    rows: f32,
    // The slots its A and B layers are in (-1: not in).
    a: i32,
    b: i32,
    motion: f32,
    // Water (a liquid book): A.b is its thickness, what its refraction bends by.
    liquid: bool,
};

fn vfx_book(uv_frame: vec4<f32>) -> u32 {
    return u32(uv_frame.w + 0.5);
}

fn vfx_frames(uv_frame: vec4<f32>) -> VfxFrames {
    // Its book, interpolated across the quad as a float (a constant, but not exactly: rounded, or
    // part of a sprite reads the book before it).
    let book = vfx_book(uv_frame);
    let b0 = vfx_tables.books[book * VFX_BOOK_ROWS];
    let b1 = vfx_tables.books[book * VFX_BOOK_ROWS + 1u];
    let b2 = vfx_tables.books[book * VFX_BOOK_ROWS + 2u];
    let frames = i32(max(b0.z, 1.0));
    let looped = (u32(b1.w + 0.5) & 1u) != 0u;
    let frame = uv_frame.z;
    var f: VfxFrames;
    f.n0 = i32(floor(frame));
    f.t = frame - floor(frame);
    if (looped) {
        f.n0 = ((f.n0 % frames) + frames) % frames;
        f.n1 = (f.n0 + 1) % frames;
    } else {
        if (f.n0 < 0) {
            f.t = 0.0;
        }
        f.n0 = clamp(f.n0, 0, frames - 1);
        f.n1 = min(f.n0 + 1, frames - 1);
        if (f.n0 == frames - 1) {
            f.t = 0.0;
        }
    }
    f.cols = max(b0.x, 1.0);
    f.rows = max(b0.y, 1.0);
    f.a = i32(b1.z);
    f.b = i32(b2.x);
    f.motion = b0.w;
    f.liquid = (u32(b1.w + 0.5) & 2u) != 0u;
    return f;
}

// Whether a sprite's book is water (a liquid book: `vfx_water` in vfx_draw.wgsl shades it).
fn vfx_liquid_book(uv_frame: vec4<f32>) -> bool {
    return (u32(vfx_tables.books[vfx_book(uv_frame) * VFX_BOOK_ROWS + 1u].w + 0.5) & 2u) != 0u;
}

// Half a texel of a cell, in the cell's own coordinates (what `vfx_cell` keeps off its edges).
fn vfx_cell_texel(f: VfxFrames) -> vec2<f32> {
    let size = vec2<f32>(textureDimensions(vfx_layers).xy);
    return vec2<f32>(0.5) * vec2<f32>(f.cols, f.rows) / size;
}

// What a sprite's flipbook shows at its fragment: its frames blended along their motion vectors,
// A (lit from the right, above, the left; opacity) and B (lit from below; the light its gas
// gives off; motion), and how much of it erosion keeps.
struct VfxTexels {
    a: vec4<f32>,
    c: vec4<f32>,
    keep: f32,
};

fn vfx_sprite_texels(uv_frame: vec4<f32>, erosion: f32) -> VfxTexels {
    let f = vfx_frames(uv_frame);
    // Derivatives of the cell's coordinates, taken before anything depends on what is read.
    let uv = uv_frame.xy;
    let to_atlas = vec2<f32>(1.0 / f.cols, 1.0 / f.rows);
    let dx = dpdx(uv) * to_atlas;
    let dy = dpdy(uv) * to_atlas;
    let texel = vfx_cell_texel(f);
    let t = f.t;

    var uv0 = uv;
    var uv1 = uv;
    if (VFX_MOTION) {
        let m0 = vfx_texel(vfx_cell(f.n0, f.cols, f.rows, uv, texel), f.b, dx, dy).ba;
        let m1 = vfx_texel(vfx_cell(f.n1, f.cols, f.rows, uv, texel), f.b, dx, dy).ba;
        uv0 = uv - (m0 * 2.0 - 1.0) * f.motion * t;
        uv1 = uv + (m1 * 2.0 - 1.0) * f.motion * (1.0 - t);
    }
    let a0 = vfx_texel(vfx_cell(f.n0, f.cols, f.rows, uv0, texel), f.a, dx, dy);
    let c0 = vfx_texel(vfx_cell(f.n0, f.cols, f.rows, uv0, texel), f.b, dx, dy);
    let a1 = vfx_texel(vfx_cell(f.n1, f.cols, f.rows, uv1, texel), f.a, dx, dy);
    let c1 = vfx_texel(vfx_cell(f.n1, f.cols, f.rows, uv1, texel), f.b, dx, dy);
    var out: VfxTexels;
    out.a = mix(a0, a1, t);
    out.c = mix(c0, c1, t);
    // Eaten away from its thinnest parts as it dies.
    out.keep = 1.0;
    if (erosion > 0.0) {
        out.keep = smoothstep(erosion, min(erosion + 0.25, 1.0) + 1e-3, out.a.a);
    }
    return out;
}

// ---- materials (ribbons and meshes) -------------------------------------------------------------

fn vfx_channel(texel: vec4<f32>, channel: f32) -> f32 {
    let c = u32(clamp(channel, 0.0, 3.0));
    return select(select(select(texel.r, texel.g, c == 1u), texel.b, c == 2u), texel.a, c == 3u);
}

struct Shaded {
    light: vec3<f32>,
    opacity: f32,
};

fn vfx_flags(m: VfxMaterial) -> u32 {
    return u32(max(m.shape.w, 0.0) + 0.5);
}

// A material's texture at `base` (its own coordinates, tiled), read over `dx`, `dy`, at
// `time`: (its main channel, pushed about by its second; the second).
fn vfx_value(m: VfxMaterial, base: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, time: f32) -> vec2<f32> {
    if ((vfx_flags(m) & VFX_PLAIN) != 0u) {
        return vec2<f32>(1.0);
    }
    let second = vfx_channel(vfx_texel(base + m.second.xy * time, i32(m.tiling.z), dx, dy), m.tiling.w);
    let main_uv = base + m.main.zw * time + vec2<f32>(second - 0.5) * m.second.z;
    let value = vfx_channel(vfx_texel(main_uv, i32(m.main.x), dx, dy), m.main.y);
    return vec2<f32>(value, second);
}

// A material's shape at `uv`: its edges across v, its fade `along`, its `rim`.
fn vfx_shape_share(m: VfxMaterial, uv: vec2<f32>, along: f32, rim: f32) -> f32 {
    var edge = 1.0;
    if (m.shape.x > 0.0) {
        edge = smoothstep(0.0, m.shape.x, 1.0 - abs(uv.y * 2.0 - 1.0));
    }
    if (m.light.z > 0.0) {
        // The light round a bright line: strong beside it, long faint skirts, nothing at the edges.
        let x = uv.y * 2.0 - 1.0;
        let left = max(1.0 - x * x, 0.0);
        edge = left * left / (1.0 + m.light.z * x * x);
    }
    var fade = 1.0;
    if (m.shape.y > 0.0) {
        fade = pow(clamp(1.0 - along, 0.0, 1.0), m.shape.y);
    }
    var rimmed = 1.0;
    if (m.shape.z > 0.0) {
        rimmed = pow(clamp(rim, 0.0, 1.0), m.shape.z);
    } else if (m.shape.z < 0.0) {
        rimmed = pow(clamp(1.0 - rim, 0.0, 1.0), -m.shape.z);
    }
    return edge * fade * rimmed;
}

// How much material `index` is there at `uv` (u along, v across 0..1), 0..1: `along` the share
// of the way along (0..1, for its fade along u), `rim` how edge-on it is seen (0 face on .. 1
// edge on), `alpha` the vertex's or instance's, `offset` added to its time.
fn vfx_amount(index: u32, uv: vec2<f32>, along: f32, rim: f32, alpha: f32, offset: f32) -> f32 {
    return vfx_read(index, uv, along, rim, alpha, offset).x;
}

// `vfx_amount`, and the main channel's value it was made from (what a lit material's relief is).
fn vfx_read(index: u32, uv: vec2<f32>, along: f32, rim: f32, alpha: f32, offset: f32) -> vec2<f32> {
    let m = vfx_tables.materials[min(index, VFX_MATERIALS - 1u)];
    let base = uv * m.tiling.xy;
    let read = vfx_value(m, base, dpdx(base), dpdy(base), scene.wind.z + offset);
    var amount = read.x * vfx_shape_share(m, uv, along, rim);
    // Eaten away: the threshold raised where the second channel is low.
    let threshold = m.look.w + m.second.w * (1.0 - read.y);
    if (threshold > 0.0) {
        amount = amount * smoothstep(threshold, threshold + 0.2, amount + threshold * 0.5);
    }
    return vec2<f32>(clamp(amount * alpha, 0.0, 1.0), read.x);
}

// Where a lit material (`VfxMaterial.lit`) is and how it is lit, from its vertex shader:
// its normal (the world's, unit, turned to the eye), where it is, the local lights' light and the
// way it comes from (`point_gathered`), and the sun's share past the shadow maps and clouds
// (`air_shadow`): those two found per vertex, the sky and how the sun and the lights fall on it
// per pixel.
struct VfxSurface {
    n: vec3<f32>,
    world: vec3<f32>,
    lamps: vec3<f32>,
    way: vec3<f32>,
    sun: f32,
};

// The light a surface of `albedo` facing `n` reflects: the sun through its shadows, the local
// lights, the sky by its normal (`sh_irradiance`): the sprites' own lighting (`fs_sprite`'s six
// ways) for a face with one normal.
fn vfx_lit_light(albedo: vec3<f32>, n: vec3<f32>, s: VfxSurface) -> vec3<f32> {
    let sun = scene.sun_color.rgb * s.sun * max(dot(n, scene.sun_dir.xyz), 0.0);
    var lamps = s.lamps * PI * 0.5;
    if (dot(s.way, s.way) > 1e-8) {
        lamps = s.lamps * PI * max(dot(n, normalize(s.way)), 0.0);
    }
    return albedo * (sun + lamps + sh_irradiance(n));
}

// `n` tilted by the slopes of `value` (a material's channel, its tiled coordinates `base`) at a
// point `world`: how far its height rises over a tile, `relief` of a tile for a whole of it. From
// the pixel's derivatives: per 2×2 pixels, and none where its tiles are seen edge on.
fn vfx_relief(n: vec3<f32>, value: f32, base: vec2<f32>, world: vec3<f32>, relief: f32) -> vec3<f32> {
    let bx = dpdx(base);
    let by = dpdy(base);
    let wx = dpdx(world);
    let wy = dpdy(world);
    let hx = dpdx(value);
    let hy = dpdy(value);
    let det = bx.x * by.y - bx.y * by.x;
    if (relief <= 0.0 || abs(det) < 1e-12) {
        return n;
    }
    // The pixel's steps undone into the tile's: the slope along u and v, and the world's way of each.
    let slope = vec2<f32>(by.y * hx - bx.y * hy, bx.x * hy - by.x * hx) / det;
    let tu = (by.y * wx - bx.y * wy) / det;
    let tv = (bx.x * wy - by.x * wx) / det;
    let along_u = tu - n * dot(tu, n);
    let along_v = tv - n * dot(tv, n);
    let lu = length(along_u);
    let lv = length(along_v);
    if (lu < 1e-8 || lv < 1e-8) {
        return n;
    }
    var tilt = (along_u / lu * slope.x + along_v / lv * slope.y) * relief;
    let steep = length(tilt);
    if (steep > 3.0) {
        tilt = tilt * (3.0 / steep);
    }
    return normalize(n - tilt);
}

// What material `index` shows (`vfx_amount`), its light and how much it hides, `color` the
// vertex's or instance's. A lit one (`VfxMaterial.lit`) is shaded as a surface where `surface`
// says, its colour its albedo; its ramp's light drawn as the share of it not lit.
fn vfx_material(index: u32, uv: vec2<f32>, along: f32, rim: f32, color: vec4<f32>, offset: f32, surface: VfxSurface) -> Shaded {
    let m = vfx_tables.materials[min(index, VFX_MATERIALS - 1u)];
    let read = vfx_read(index, uv, along, rim, color.a, offset);
    let amount = read.x;
    // (Out of any branch: derivatives are taken where every pixel of a quad takes them.)
    let n = vfx_relief(surface.n, read.y, uv * m.tiling.xy, surface.world, m.light.y);
    let lit = clamp(m.light.x, 0.0, 1.0);
    var out: Shaded;
    var glow = vec3<f32>(0.0);
    if ((vfx_flags(m) & VFX_PLAIN) != 0u) {
        glow = vfx_shown(vec3<f32>(1.0));
    } else {
        glow = vfx_ramp(m.look.x, amount);
    }
    out.light = glow * m.look.y * color.rgb * amount;
    if (lit > 0.0) {
        // Its hollows (where its channel is low) a little darker, as much as it has relief.
        let albedo = min(color.rgb, vec3<f32>(1.0)) * mix(1.0, 0.55 + 0.45 * read.y, min(m.light.y, 1.0));
        out.light = out.light * (1.0 - lit) + vfx_lit_light(albedo, n, surface) * amount * lit;
    }
    out.opacity = amount * clamp(m.look.z, 0.0, 1.0);
    return out;
}

// The lighting a lit material's vertex hands on (`VfxSurface`'s per-vertex part): the local
// lights' light (rgb) and the sun's share (a), and the way the lights come from. Nothing for a
// material that is not lit.
struct VfxLamps {
    light: vec4<f32>,
    way: vec3<f32>,
};

fn vfx_lamps(material: u32, world: vec3<f32>, depth: f32) -> VfxLamps {
    var out: VfxLamps;
    out.light = vec4<f32>(0.0);
    out.way = vec3<f32>(0.0);
    if (vfx_tables.materials[min(material, VFX_MATERIALS - 1u)].light.x > 0.0) {
        let local = point_gathered(world);
        out.light = vec4<f32>(local.light, air_shadow(world, depth));
        out.way = local.way;
    }
    return out;
}

// ---- ribbons ------------------------------------------------------------------------------------

struct RibbonIn {
    // xyz: the point; w: its whole width
    @location(0) position: vec4<f32>,
    // xyz: the way the line runs there; w: u
    @location(1) tangent: vec4<f32>,
    @location(2) color: vec4<f32>,
    // xyz: the plane it lies in (zero: facing the eye); w: its side, -1 or 1
    @location(3) normal: vec4<f32>,
    @location(4) material: u32,
};

struct RibbonOut {
    @builtin(position) clip: vec4<f32>,
    // x: u, y: v (0..1 across), z: its view depth, w: soft distance
    @location(0) uv: vec4<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) material: u32,
    @location(3) fog_keep: vec3<f32>,
    @location(4) fog_add: vec3<f32>,
    // A lit material's (`VfxSurface`): xyz the plane it lies in, or (facing the eye) the way
    // across it; w: 1 lying, 0 facing the eye
    @location(5) normal: vec4<f32>,
    @location(6) world: vec3<f32>,
    // The local lights' light and the sun's share (`vfx_lamps`), and the way the lights come from.
    @location(7) lamps: vec4<f32>,
    @location(8) lamp_way: vec3<f32>,
};

@vertex
fn vs_ribbon(in: RibbonIn) -> RibbonOut {
    var out: RibbonOut;
    let p = in.position.xyz;
    let t = in.tangent.xyz;
    let dir = select(vec3<f32>(1.0, 0.0, 0.0), normalize(t), dot(t, t) > 1e-12);
    let normal = in.normal.xyz;
    let lying = dot(normal, normal) > 1e-12;
    var across: vec3<f32>;
    if (lying) {
        across = cross(dir, normalize(normal));
    } else {
        across = cross(dir, normalize(view.eye.xyz - p));
    }
    across = select(vfx_camera_right(), normalize(across), dot(across, across) > 1e-10);
    // Never narrower than a pixel and a half: a finer line is drawn that wide and as much fainter, so
    // it stays a line however far off rather than breaking up into beads.
    let hair = 3.0 * view.viewport.w / max(view.viewport.y, 1.0) * max(-(view.view * vec4<f32>(p, 1.0)).z, 1e-3);
    let width = max(in.position.w, hair);
    let world = p + across * (in.normal.w * width * 0.5);
    out.clip = view.view_proj * vec4<f32>(world, 1.0);
    let depth = max(-(view.view * vec4<f32>(world, 1.0)).z, 1e-3);
    out.uv = vec4<f32>(in.tangent.w, in.normal.w * 0.5 + 0.5, depth, select(min(in.position.w, 1.0) * 0.4, 0.0, lying));
    out.color = vec4<f32>(in.color.rgb, in.color.a * in.position.w / width);
    out.material = in.material;
    out.fog_add = apply_fog(vec3<f32>(0.0), world);
    out.fog_keep = apply_fog(vec3<f32>(1.0), world) - out.fog_add;
    out.normal = select(vec4<f32>(across, 0.0), vec4<f32>(normalize(normal), 1.0), lying);
    out.world = world;
    let lamps = vfx_lamps(in.material, world, depth);
    out.lamps = lamps.light;
    out.lamp_way = lamps.way;
    return out;
}

// How a ribbon is lit, if its material is (`VfxSurface`): lying, its plane's normal turned to the
// eye; facing the eye, rounded across it as a tube is.
fn vfx_ribbon_surface(in: RibbonOut) -> VfxSurface {
    var s: VfxSurface;
    let to_eye = normalize(view.eye.xyz - in.world);
    if (in.normal.w > 0.5) {
        let n = normalize(in.normal.xyz);
        s.n = select(-n, n, dot(n, to_eye) >= 0.0);
    } else {
        let across = normalize(in.normal.xyz - to_eye * dot(in.normal.xyz, to_eye));
        let x = clamp(in.uv.y * 2.0 - 1.0, -1.0, 1.0);
        s.n = normalize(to_eye * sqrt(max(1.0 - x * x, 0.0)) + across * x);
    }
    s.world = in.world;
    s.lamps = in.lamps.rgb;
    s.sun = in.lamps.a;
    s.way = in.lamp_way;
    return s;
}

// ---- meshes -------------------------------------------------------------------------------------

struct MeshIn {
    @builtin(vertex_index) index: u32,
    @location(0) c0: vec4<f32>,
    @location(1) c1: vec4<f32>,
    @location(2) c2: vec4<f32>,
    @location(3) c3: vec4<f32>,
    @location(4) color: vec4<f32>,
    @location(5) params: vec4<f32>,
    @location(6) reveal: vec4<f32>,
    // x: shape, y: material
    @location(7) shape: vec2<u32>,
};

struct MeshOut {
    @builtin(position) clip: vec4<f32>,
    // x: u (as revealed), y: v, z: the share of the way along it, w: its time offset
    @location(0) uv: vec4<f32>,
    @location(1) color: vec4<f32>,
    // xyz: its normal; w: its view depth
    @location(2) normal: vec4<f32>,
    // xyz: the way to the eye; w: soft distance
    @location(3) to_eye: vec4<f32>,
    @location(4) @interpolate(flat) material: u32,
    @location(5) fog_keep: vec3<f32>,
    @location(6) fog_add: vec3<f32>,
    // A lit material's: the local lights' light and the sun's share (`vfx_lamps`), and the way the
    // lights come from.
    @location(7) lamps: vec4<f32>,
    @location(8) lamp_way: vec3<f32>,
    // x: how broken it is (0: whole), y: its seed, z: its shape
    @location(9) @interpolate(flat) torn: vec3<f32>,
};

// How a mesh is lit, if its material is (`VfxSurface`): by its own normal, turned to the eye (its
// inside lit as its inside).
fn vfx_mesh_surface(in: MeshOut) -> VfxSurface {
    var s: VfxSurface;
    let n = normalize(in.normal.xyz);
    s.n = select(-n, n, dot(n, in.to_eye.xyz) >= 0.0);
    s.world = view.eye.xyz - in.to_eye.xyz;
    s.lamps = in.lamps.rgb;
    s.sun = in.lamps.a;
    s.way = in.lamp_way;
    return s;
}

struct ShapePoint {
    p: vec3<f32>,
    n: vec3<f32>,
};

// Shape `shape` at (`u`, `v`) in its own space (data/vfx.blood `VfxShape`).
fn vfx_shape(shape: u32, u: f32, v: f32, k: vec4<f32>) -> ShapePoint {
    var s: ShapePoint;
    let up = vec3<f32>(0.0, 1.0, 0.0);
    if (shape == 0u || shape == 3u) {
        // A sphere, or its upper half.
        let theta = u * 2.0 * VFX_PI;
        let phi = v * select(VFX_PI, VFX_PI * 0.5, shape == 3u);
        s.p = vec3<f32>(sin(phi) * cos(theta), cos(phi), sin(phi) * sin(theta));
        s.n = s.p;
    } else if (shape == 1u) {
        let theta = u * 2.0 * VFX_PI + k.y * 2.0 * VFX_PI * v;
        let r = mix(1.0, k.x, v);
        s.p = vec3<f32>(r * cos(theta), v, r * sin(theta));
        s.n = normalize(vec3<f32>(cos(theta), 1.0 - k.x, sin(theta)));
    } else if (shape == 2u) {
        let theta = k.z + u * 2.0 * VFX_PI * k.x;
        let r = mix(k.y, 1.0, v);
        s.p = vec3<f32>(r * cos(theta), 0.0, r * sin(theta));
        s.n = up;
    } else if (shape == 4u) {
        let theta = u * 2.0 * VFX_PI * k.x;
        let r = mix(1.0, k.y, u);
        let height = clamp(k.z, 0.0, 1.0);
        s.p = vec3<f32>(r * cos(theta), u * (1.0 - height) + v * height, r * sin(theta));
        s.n = vec3<f32>(cos(theta), 0.0, sin(theta));
    } else if (shape == 5u) {
        let theta = u * 2.0 * VFX_PI;
        s.p = vec3<f32>(v * cos(theta), 0.0, v * sin(theta));
        s.n = up;
    } else {
        // A crescent: thickest at its middle, to points at its ends.
        let theta = k.z + u * 2.0 * VFX_PI * k.x;
        let thick = pow(max(sin(VFX_PI * u), 0.0), 0.6);
        let inner = 1.0 - (1.0 - k.y) * thick;
        let r = mix(inner, 1.0, v);
        s.p = vec3<f32>(r * cos(theta), 0.0, r * sin(theta));
        s.n = up;
    }
    return s;
}

// Where noise is read round shape `shape` at (`u`, `v`): whole round it, with no seam where u ends,
// and on a sphere none at its poles.
fn vfx_round(shape: f32, u: f32, v: f32) -> vec2<f32> {
    let round = vec2<f32>(cos(u * 2.0 * VFX_PI), sin(u * 2.0 * VFX_PI));
    if (shape == 0.0 || shape == 3.0) {
        let phi = v * select(VFX_PI, VFX_PI * 0.5, shape == 3.0);
        return sin(phi) * round + cos(phi) * vec2<f32>(1.7, -1.1);
    }
    return round;
}

// How much of a broken shape is left at (`u`, `v`): no blast's front is a drawn circle, nor a ball
// of glass. A band's crest wanders in and out of it and frays, its tail is long here and gone
// there, and stretches of it are missing; a wall (a tube) is torn along its top; a sphere is open
// where it is thin. More the more it is `torn.x` broken (0: whole .. 1: shreds).
fn vfx_torn(u: f32, v: f32, torn: vec3<f32>) -> f32 {
    let broken = torn.x;
    if (broken <= 0.0) {
        return 1.0;
    }
    let round = vfx_round(torn.z, u, v);
    let o = vec2<f32>(torn.y * 13.7, torn.y * 31.1);
    let broad = noise(round * 1.9 + o);
    let fine = noise(round * 5.0 + o * 1.7 + v * 0.8);
    if (torn.z == 0.0 || torn.z == 3.0) {
        return mix(1.0, smoothstep(-0.3, 0.4, 0.7 * broad + 0.35 * fine), broken);
    }
    let crest = 1.0 - broken * (0.34 + 0.3 * broad + 0.2 * fine);
    let tail = mix(1.0, 0.25 + 0.5 * (0.5 - 0.5 * broad) + 0.2 * fine, broken);
    let front = 1.0 - smoothstep(crest - 0.12, crest + 0.03, v);
    let behind = smoothstep(crest - tail, crest - 0.08, v);
    let gaps = smoothstep(-0.3, 0.4, 0.9 * (1.0 - broken) + 0.75 * broad + 0.25 * fine + 0.05);
    if (torn.z == 1.0) {
        return front * gaps;
    }
    return front * mix(1.0, behind, min(broken * 1.5, 1.0)) * gaps;
}

@vertex
fn vs_mesh(in: MeshIn) -> MeshOut {
    var out: MeshOut;
    let quad = in.index / 6u;
    let corner = in.index % 6u;
    // Two triangles a cell: (0,0) (1,0) (1,1), (0,0) (1,1) (0,1).
    let du = select(0.0, 1.0, corner == 1u || corner == 2u || corner == 4u);
    let dv = select(0.0, 1.0, corner == 2u || corner == 4u || corner == 5u);
    let i = f32(quad % VFX_MESH_COLUMNS) + du;
    let j = f32(quad / VFX_MESH_COLUMNS) + dv;
    let along = i / f32(VFX_MESH_COLUMNS);
    let v = j / f32(VFX_MESH_ROWS);
    let u = mix(in.reveal.x, in.reveal.y, along);
    var s = vfx_shape(in.shape.x, u, v, in.params);
    // What is broken is out of round as well (inwards alone: it never passes its radius).
    let broken = clamp(in.params.w, 0.0, 1.0);
    if (broken > 0.0) {
        let round = vfx_round(f32(in.shape.x), u, v);
        let lumps = 1.0 + noise(round * 1.4 + vec2<f32>(in.reveal.z * 7.3, in.reveal.z * 3.9));
        let wander = 1.0 - broken * select(0.12, 0.08, in.shape.x == 2u) * lumps;
        // A wall keeps its height: its foot stays on the ground.
        s.p = s.p * vec3<f32>(wander, select(wander, 1.0, in.shape.x == 1u), wander);
    }
    out.torn = vec3<f32>(broken, in.reveal.z, f32(in.shape.x));
    let transform = mat4x4<f32>(in.c0, in.c1, in.c2, in.c3);
    let world = (transform * vec4<f32>(s.p, 1.0)).xyz;
    let n = (transform * vec4<f32>(s.n, 0.0)).xyz;
    out.clip = view.view_proj * vec4<f32>(world, 1.0);
    let depth = max(-(view.view * vec4<f32>(world, 1.0)).z, 1e-3);
    out.uv = vec4<f32>(u, v, along, in.reveal.z);
    out.color = in.color;
    out.normal = vec4<f32>(select(vec3<f32>(0.0, 1.0, 0.0), normalize(n), dot(n, n) > 1e-12), depth);
    // What lies flat (a ring on the ground) is laid on what it lies on, never faded into it.
    let flat_shape = in.shape.x == 2u || in.shape.x == 5u || in.shape.x == 6u;
    out.to_eye = vec4<f32>(view.eye.xyz - world, select(0.3, 0.0, flat_shape));
    out.material = in.shape.y;
    out.fog_add = apply_fog(vec3<f32>(0.0), world);
    out.fog_keep = apply_fog(vec3<f32>(1.0), world) - out.fog_add;
    let lamps = vfx_lamps(in.shape.y, world, depth);
    out.lamps = lamps.light;
    out.lamp_way = lamps.way;
    return out;
}
