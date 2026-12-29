// Instanced boxes and spheres (level geometry, props, projectiles), physically shaded. A box is
// drawn with a surface pattern its instance picks: by default (`Grid`) boxes large enough to be
// level geometry get a faint world-space metre grid and small ones stay clean; the dressed
// patterns (dress.wgsl: paving, masonry, planks, rock, lattice, plaster, tiles, thatch, matting)
// are laid out in the box's own frame (joints line up with its edges), shaded per face, the
// box's edges rounded and worn, and the whole weathered as its weathering says (dress.wgsl
// `weather`), with the decals over it (decals.wgsl). Entry points for the main pass, the AO
// prepass and the shadow pass.

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    // per instance
    @location(2) center: vec3<f32>,
    @location(3) half: vec3<f32>,
    @location(4) color: vec3<f32>,
    // roughness, metalness, emissive
    @location(5) material: vec3<f32>,
    @location(6) pattern: u32,
    // x: the pattern's unit in metres; y: wear 0..1
    @location(7) surface: vec2<f32>,
    // the weathering's index, the seed
    @location(8) codes: vec2<u32>,
    // the ground's height
    @location(9) ground: f32,
    // each face's baked (occlusion, sky) in 16 bits, faces −x, +x, −y, +y, −z, +z
    @location(10) light: vec3<u32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    // What is the instance's is flat, the same bits in every pixel: a layout is fitted to it
    // (dress.wgsl `Face`).
    @location(2) @interpolate(flat) color: vec3<f32>,
    @location(3) @interpolate(flat) material: vec3<f32>,
    // x: pattern; y: unit (m); z: wear; w: 0..1 how strongly to draw the grid
    @location(4) @interpolate(flat) surface: vec4<f32>,
    // The point relative to the box's centre, and the box's half extents (zero for spheres).
    @location(5) local: vec3<f32>,
    @location(6) @interpolate(flat) half: vec3<f32>,
    @location(7) @interpolate(flat) codes: vec2<u32>,
    @location(8) @interpolate(flat) ground: f32,
    // the face's baked occlusion and sky
    @location(9) light: vec2<f32>,
    // Its part in the handover (`handed_over`): 0 none, 1 drawn near.
    @location(10) @interpolate(flat) handover: u32,
    // 1: a lamp lit at every hour (data/instance.blood `Instance.always_lit`).
    @location(11) @interpolate(flat) always_lit: u32,
};

fn transform(v: VertexIn, half: vec3<f32>, surface: vec4<f32>, box_half: vec3<f32>) -> VertexOut {
    var out: VertexOut;
    let local = v.position * half;
    let world = v.center + local;
    out.clip = view.view_proj * vec4<f32>(world, 1.0);
    out.world = world;
    // Inverse-transpose of a diagonal scale is the reciprocal scale.
    out.normal = normalize(v.normal / half);
    out.color = v.color;
    out.material = v.material;
    out.surface = surface;
    out.local = local;
    out.half = box_half;
    out.codes = v.codes;
    out.ground = v.ground;
    out.light = face_light(v.light, v.normal);
    out.handover = 0u;
    out.always_lit = 0u;
    return out;
}

// The baked light of the face of a unit box with normal `n` (`Instance.light`).
fn face_light(light: vec3<u32>, n: vec3<f32>) -> vec2<f32> {
    let a = abs(n);
    var axis = 2u;
    if (a.x >= a.y && a.x >= a.z) {
        axis = 0u;
    } else if (a.y >= a.z) {
        axis = 1u;
    }
    let positive = select(0u, 1u, n[axis] > 0.0);
    let face = light[axis] >> (16u * positive);
    return vec2<f32>(f32(face & 255u), f32((face >> 8u) & 255u)) / 255.0;
}

// The pattern of an instance's pattern code, its handover bit and its bit for a lamp lit at
// every hour (data/instance.blood `near`, `always_lit`).
const PATTERN_BITS: u32 = 255u;
const PATTERN_NEAR: u32 = 256u;
const PATTERN_ALWAYS_LIT: u32 = 512u;

@vertex
fn vs_box(v: VertexIn) -> VertexOut {
    let size = max(v.half.x, max(v.half.y, v.half.z));
    let pattern = v.pattern & PATTERN_BITS;
    let grid = select(0.0, smoothstep(1.2, 3.0, size), pattern == PATTERN_GRID);
    let surface = vec4<f32>(f32(pattern), v.surface.x, v.surface.y, grid);
    var out = transform(v, v.half, surface, v.half);
    out.handover = select(0u, 1u, (v.pattern & PATTERN_NEAR) != 0u);
    out.always_lit = select(0u, 1u, (v.pattern & PATTERN_ALWAYS_LIT) != 0u);
    return out;
}

@vertex
fn vs_sphere(v: VertexIn) -> VertexOut {
    // A sphere's radius is the instance's first half-extent; it is always plain and unweathered.
    var out = transform(v, vec3<f32>(v.half.x), vec4<f32>(1.0, 1.0, 0.0, 0.0), vec3<f32>(0.0));
    out.codes = vec2<u32>(0u);
    out.light = face_light(v.light, vec3<f32>(0.0, 1.0, 0.0));
    return out;
}

// Grid lines every metre plus a faint checker, in the plane facing the surface normal.
fn grid_shade(world: vec3<f32>, normal: vec3<f32>) -> f32 {
    let a = abs(normal);
    var uv: vec2<f32>;
    if (a.y >= a.x && a.y >= a.z) {
        uv = world.xz;
    } else if (a.x >= a.z) {
        uv = world.zy;
    } else {
        uv = world.xy;
    }
    let width = max(fwidth(uv), vec2<f32>(1e-4));
    let distance_px = abs(fract(uv - 0.5) - 0.5) / width;
    // Lines fade out where they would be thinner than a pixel apart (no moiré in the distance).
    let fade = 1.0 - smoothstep(0.08, 0.3, max(width.x, width.y));
    let line = (1.0 - min(min(distance_px.x, distance_px.y), 1.0)) * fade;
    let cell = floor(uv.x) + floor(uv.y);
    let checker = (cell - 2.0 * floor(cell * 0.5)) * fade;
    return 1.0 - 0.05 * checker - 0.18 * line;
}

// ---- box faces ----------------------------------------------------------------------------------

// The face of a box a fragment is on (dress.wgsl `Face`): `uv` runs along `t` from the face's
// corner and along `b` from the face's top (sides) or its -z edge (top and bottom), in metres;
// boards run along the box's longer horizontal side.
fn box_face(normal: vec3<f32>, local: vec3<f32>, half: vec3<f32>, world: vec3<f32>) -> Face {
    var f: Face;
    let a = abs(normal);
    if (a.y >= a.x && a.y >= a.z) {
        f.t = vec3<f32>(1.0, 0.0, 0.0);
        f.b = vec3<f32>(0.0, 0.0, 1.0);
        f.n = vec3<f32>(0.0, sign(normal.y), 0.0);
        f.uv = local.xz + half.xz;
        f.size = half.xz * 2.0;
        f.up = sign(normal.y);
    } else if (a.x >= a.z) {
        f.t = vec3<f32>(0.0, 0.0, 1.0);
        f.b = vec3<f32>(0.0, -1.0, 0.0);
        f.n = vec3<f32>(sign(normal.x), 0.0, 0.0);
        f.uv = vec2<f32>(local.z + half.z, half.y - local.y);
        f.size = half.zy * 2.0;
        f.up = 0.0;
    } else {
        f.t = vec3<f32>(1.0, 0.0, 0.0);
        f.b = vec3<f32>(0.0, -1.0, 0.0);
        f.n = vec3<f32>(0.0, 0.0, sign(normal.z));
        f.uv = vec2<f32>(local.x + half.x, half.y - local.y);
        f.size = half.xy * 2.0;
        f.up = 0.0;
    }
    f.plane = vec2<f32>(dot(world, f.t), dot(world, f.b));
    // Boards run along the longer horizontal side: along t where t is that side.
    let along_x = half.x >= half.z;
    f.along_t = select(f.t.z != 0.0, f.t.x != 0.0, along_x);
    f.boxed = true;
    return f;
}

// A box face's distances to its edges (dress.wgsl `arris`): to the one at -t, +t, -b, +b.
fn box_edges(f: Face, local: vec3<f32>, half: vec3<f32>) -> vec4<f32> {
    let at = dot(local, f.t);
    let ab = dot(local, f.b);
    let ht = dot(half, abs(f.t));
    let hb = dot(half, abs(f.b));
    return vec4<f32>(ht + at, ht - at, hb + ab, hb - ab);
}

// ---- entry points -------------------------------------------------------------------------------

@fragment
fn fs_scene(in: VertexOut) -> @location(0) vec4<f32> {
    if (handed_over(in.clip.xy, in.world, in.handover)) {
        discard;
    }
    let geometric = normalize(in.normal);
    // Derivatives first, in uniform control flow.
    let grid = grid_shade(in.world, geometric);
    let fw = fwidth(in.world);
    // An output pixel's, under temporal anti-aliasing (`view.wind.w`, light/temporal.blood).
    let footprint = max(max(fw.x, fw.y), fw.z) * exp2(view.wind.w) + 1e-5;
    let pattern = u32(in.surface.x + 0.5);

    var base = in.color * mix(1.0, grid, in.surface.w);
    var n = geometric;
    var occlusion = 1.0;
    var roughness_in = in.material.x;
    var glow = 1.0;
    let dressed = pattern >= PATTERN_DRESSED_FIRST && pattern <= PATTERN_DRESSED_LAST;
    if ((dressed || in.codes.x != 0u) && in.half.x > 0.0) {
        let half = in.half;
        let unit = max(in.surface.y, 0.02);
        let entry = weatherings.entries[min(in.codes.x, 255u)];
        let age = aging(entry, in.surface.z, in.codes.y);
        let face = box_face(geometric, in.local, half, in.world);
        var d: Dressing;
        d.tone = vec3<f32>(1.0);
        d.occlusion = 1.0;
        d.glow = 1.0;
        d.bevel = 1.0;
        if (dressed) {
            d = dress(pattern, face, unit, age.wear, footprint, in.world);
        }
        let a = arris(face, box_edges(face, in.local, half), age.wear, entry.a.y, d.bevel, footprint);
        n = arris_normal(face, a, d.tilt);
        let below = select(1.0e4, face.uv.y, face.up == 0.0);
        let w = weather(entry, age, base * d.tone, face, geometric, in.world, in.world.y - in.ground, a.z, below, footprint);
        base = w.base;
        n = normalize(n + w.lean);
        occlusion = d.occlusion * w.occlusion;
        roughness_in = clamp(roughness_in + d.roughness + w.roughness, 0.04, 1.0);
        glow = d.glow;
    }
    // Plain boxes get the grain, dressed ones only its wear. (What glows is a light, not a thing.)
    if (in.material.z <= 0.0) {
        let grain = surface_grain(in.local, n, roughness_in, footprint, select(1.0, 0.0, dressed));
        base = base * grain.tone;
        n = grain.n;
        roughness_in = grain.roughness;
    }
    let decal = decals_on(base, roughness_in, n, geometric, in.world, footprint);
    base = decal.base;
    roughness_in = decal.roughness;
    n = decal.n;
    occlusion = occlusion * decal.occlusion * in.light.x * sky_occlusion(in.light.y, in.world, geometric);
    let roughness = specular_aa(n, roughness_in);
    var s: Surface;
    s.base = base;
    s.n = n;
    s.geometric = geometric;
    s.strand = vec3<f32>(0.0, 1.0, 0.0);
    s.roughness = roughness;
    s.metalness = in.material.y;
    s.subsurface = 0.0;
    s.sheen = 0.0;
    s.anisotropy = 0.0;
    s.occlusion = occlusion;
    // A weathered box is dressing (a town's lamp, a lit screen): it glows as the hour says.
    let e = in.color * in.material.z;
    s.emissive = select(e, glow_now(in.color, in.material.z, in.always_lit != 0u), in.codes.x != 0u) * glow + decal.emit;
    s.rim = 0.0;
    // Rain and snow on it, unless it glows (an orb, a lantern's flame).
    let lit_up = select(1.0, 0.0, in.material.z > 0.0);
    s = weathered(s, in.world, lit_up, lit_up);
    let depth = -(view.view * vec4<f32>(in.world, 1.0)).z;
    let hidden = surface_occlusion(in.clip.xy, depth);
    let ao = hidden.x;
    let shadow = sun_shadow(in.world, geometric, depth) * hidden.y;
    let color = shade_surface(s, in.world, ao, shadow);
    return encode_hdr(apply_fog(color, in.world));
}

@fragment
fn fs_scene_prepass(in: VertexOut) -> @location(0) vec4<f32> {
    if (handed_over(in.clip.xy, in.world, in.handover)) {
        discard;
    }
    return prepass_output(normalize(in.normal), in.world);
}

// ---- glass ------------------------------------------------------------------------------------
// A pane of window glass (data/instance.blood `Instance.glass`): drawn in the glass pass, after everything
// opaque and the water, blended over what is behind it (premultiplied: the light the pane adds,
// and how much of what is behind it it hides) and writing no depth. A pane is thin and has two
// faces, each reflecting by Fresnel (f0 0.04, the split-sum's rough falloff), so it reflects
// 2F / (1 + F) of what it faces, from 8% head on to a mirror at a grazing angle, and lets the rest
// through, a little less by its own green along the slant of the view through it. It is drawn
// as old drawn glass is: faint waves across it bending what it reflects, each pane its own; dust
// and grime gathered into its frame and its foot, smudges, and rain streaks down it as far as
// its weathering says (wear, streaks), scattering the light that falls on them and dulling the
// reflection there. What it reflects: the sun and the lamps as sharp glints, and the world round
// it as the probes see it (a room's dim light from inside, a lane's walls) where they see little
// sky that way, else the sky and its clouds over a skyline of roofs across the way.

// How much brighter a pane's reflection of the world round it is drawn than its reflectance.
const GLASS_REFLECTION: f32 = 1.35;

// What a pane at `world` with its face open to the sky reflects in direction `r` (unit): the sky
// and its clouds above a ragged line of roofs across the way, and under it the walls and the
// street, which no picture of ours holds: dim, lit by the sky (and the sun, on those turned to it),
// hazed with distance.
fn glass_surroundings(world: vec3<f32>, r: vec3<f32>, roughness: f32) -> vec3<f32> {
    let flat_r = normalize(r.xz + vec2<f32>(1e-4, 0.0));
    let ridges = fbm(flat_r * 2.6 + world.xz * 0.013 + vec2<f32>(5.1, 2.3), 3) * 0.5 + 0.5;
    let eaves = fbm(flat_r * 19.0 + world.xz * 0.05, 2) * 0.5 + 0.5;
    let skyline = 0.06 + 0.3 * ridges * ridges + 0.03 * eaves;
    let soft = 0.006 + roughness * 0.2;
    let walls = 1.0 - smoothstep(skyline - soft, skyline + soft, r.y);
    let up = normalize(vec3<f32>(r.x, max(r.y, 0.02), r.z));
    var color = mix(sky_with_clouds(up, false, 3), sh_irradiance(up), smoothstep(0.05, 0.75, roughness));
    if (walls > 0.0) {
        let sun = scene.sun_dir.xyz;
        let facing = clamp(-dot(flat_r, normalize(sun.xz + vec2<f32>(1e-4, 0.0))), 0.0, 1.0);
        // Plaster and timber across the way, darker towards the street, a band of shadow under
        // their eaves.
        let street = smoothstep(skyline, -0.25, r.y);
        let under_eaves = smoothstep(skyline - 0.06, skyline - 0.01, r.y) * (1.0 - smoothstep(skyline - 0.01, skyline, r.y));
        let albedo = mix(vec3<f32>(0.3, 0.27, 0.23), vec3<f32>(0.11, 0.1, 0.09), street) * (1.0 - 0.6 * under_eaves);
        let lit = sh_irradiance(vec3<f32>(-flat_r.x, 0.0, -flat_r.y)) + scene.sun_color.rgb * max(sun.y, 0.0) * facing * 0.35;
        let across = apply_fog(albedo * lit, world + r * 14.0);
        color = mix(color, across, walls);
    }
    return color;
}

@fragment
fn fs_glass(in: VertexOut) -> @location(0) vec4<f32> {
    if (handed_over(in.clip.xy, in.world, in.handover)) {
        discard;
    }
    let geometric = normalize(in.normal);
    let half = max(in.half, vec3<f32>(1e-4));
    // The pane's thin axis, and the face this fragment is on: one of its two broad ones, or an
    // edge (seen only where its frame does not hide it).
    var thin = 2u;
    if (half.x <= half.y && half.x <= half.z) {
        thin = 0u;
    } else if (half.y <= half.z) {
        thin = 1u;
    }
    let broad = abs(geometric[thin]) > 0.5;
    // Its plane: across it and up it (or along it, on a pane lying down), metres from its
    // centre, and how far to its nearest edge and its foot.
    let t_axis = select(0u, 2u, thin == 0u);
    let b_axis = select(1u, 2u, thin == 1u);
    let at = vec2<f32>(in.local[t_axis], in.local[b_axis]);
    let size = vec2<f32>(half[t_axis], half[b_axis]);
    let edge = min(size.x - abs(at.x), size.y - abs(at.y));
    let foot = at.y + size.y;
    let seed = in.codes.y;
    let own = vec2<f32>(seed_hash(seed, 11u), seed_hash(seed, 12u)) * 37.0;
    let plane = vec2<f32>(dot(in.world, vec3<f32>(geometric.z, 0.0, -geometric.x)), in.world.y);

    // Faint waves of drawn glass, running across the pane, each its own. (The axes picked by
    // comparison, not written through a dynamic index: D3D's FXC cannot write a vector's
    // component chosen at run time, "array reference cannot be used as an l-value".)
    let axes = vec3<u32>(0u, 1u, 2u);
    let tangent = select(vec3<f32>(0.0), vec3<f32>(1.0), axes == vec3<u32>(t_axis));
    let bitangent = select(vec3<f32>(0.0), vec3<f32>(1.0), axes == vec3<u32>(b_axis));
    let waves = noise_d(vec2<f32>(at.x * 1.6, at.y * 9.0) + own).yz * vec2<f32>(1.6, 9.0);
    let ripple = 0.0025 + 0.002 * seed_hash(seed, 13u);
    let n = normalize(geometric + (tangent * waves.x + bitangent * waves.y) * ripple * select(0.0, 1.0, broad));

    // Dust and grime: gathered into the frame's corners and along its foot, smudged, and (on
    // the side out in the weather) streaked by rain running down it.
    let entry = weatherings.entries[min(in.codes.x, 255u)];
    let dusty = entry.a.x;
    let streaky = entry.c.x;
    let smudges = smoothstep(0.15, 0.75, fbm(plane * 5.0 + own, 3) * 0.5 + 0.5);
    let runs = smoothstep(0.55, 0.9, fbm(vec2<f32>(plane.x * 34.0, plane.y * 1.2) + own, 2) * 0.5 + 0.5)
        * smoothstep(size.y * 2.0, 0.0, foot + 0.3) * sky_exposure(in.world, geometric);
    let gathered = exp(-edge / 0.03) * 0.7 + exp(-foot / 0.06) * 0.5;
    let grime = clamp(dusty * (gathered + smudges * 0.25) + streaky * runs * 0.35, 0.0, 0.85);
    let roughness = specular_aa(n, clamp(in.material.x + grime * 0.45, 0.02, 1.0));

    let v = normalize(view.eye.xyz - in.world);
    let n_v = clamp(abs(dot(n, v)), 1e-3, 1.0);
    let f = env_brdf(vec3<f32>(0.04), roughness, n_v).x;
    let pane = 2.0 * f / (1.0 + f);
    // Through it: its own green along the slant of the view (Snell's, n 1.52), as its colour
    // says at the pane's own thickness.
    let sin_t = sqrt(max(1.0 - n_v * n_v, 0.0)) / 1.52;
    let slant = 1.0 / sqrt(max(1.0 - sin_t * sin_t, 0.05));
    let tint = pow(clamp(in.color, vec3<f32>(0.05), vec3<f32>(1.0)), vec3<f32>(slant));
    let through = dot(tint, vec3<f32>(0.2126, 0.7152, 0.0722));

    let depth = -(view.view * vec4<f32>(in.world, 1.0)).z;
    let shadow = sun_shadow(in.world, geometric, depth);
    var s: Surface;
    s.base = vec3<f32>(0.0);
    s.n = n;
    s.geometric = geometric;
    s.strand = vec3<f32>(0.0, 1.0, 0.0);
    s.roughness = roughness;
    s.metalness = 0.0;
    s.subsurface = 0.0;
    s.sheen = 0.0;
    s.anisotropy = 0.0;
    s.occlusion = 1.0;
    s.emissive = vec3<f32>(0.0);
    s.rim = 0.0;
    s.coat = 0.0;
    s.coat_roughness = 0.5;
    // Glints of the sun and the lamps, off both faces.
    let glints = (direct_light(s, v, scene.sun_dir.xyz, scene.sun_color.rgb, shadow) + point_lights(s, in.world, v))
        * (2.0 / (1.0 + f));
    // What it faces, as the probes see it that way where they see little sky, else the sky
    // over the roofs.
    let r = reflect(-v, n);
    let probe = probe_at(in.world, geometric);
    let seen = ambient_light(probe, r);
    let luma = vec3<f32>(0.2126, 0.7152, 0.0722);
    // (A lane between walls still shows its skyline; a room, from inside, only itself.)
    let openness = select(1.0, smoothstep(0.08, 0.6, dot(seen, luma) / max(dot(sh_irradiance(r), luma), 1e-4)), probe.cover > 0.0);
    var surroundings = seen;
    if (openness > 0.02) {
        surroundings = mix(seen, glass_surroundings(in.world, r, roughness), openness);
    }
    let horizon = clamp(1.0 + dot(r, geometric), 0.0, 1.0);
    // (Lifted a little over the pane's own reflectance, as the eye reads a pane by what it
    // reflects against a room lit for the eye adapted to the street.)
    var added = surroundings * pane * GLASS_REFLECTION * horizon + glints;
    var alpha = 1.0 - (1.0 - pane) * through;
    // The dust's own light: what falls on it from the room and the sky, and the sun.
    let dust = vec3<f32>(0.42, 0.39, 0.34) * (ambient_light(probe, geometric)
        + scene.sun_color.rgb * clamp(dot(geometric, scene.sun_dir.xyz), 0.0, 1.0) * shadow / PI);
    added = mix(added, dust, grime);
    alpha = alpha + grime * (1.0 - alpha) * 0.8;
    if (!broad) {
        // An edge: the green of the glass seen through its length.
        added = in.color * in.color * 0.04 * sh_irradiance(geometric);
        alpha = 0.85;
    }
    // The air in front: what is behind is fogged already, so only the light this pane adds, and
    // the air's own in proportion to what it hides, go on top.
    let air = apply_fog(vec3<f32>(0.0), in.world);
    let out = apply_fog(added, in.world) - air * (1.0 - alpha);
    return vec4<f32>(encode_hdr(max(out, vec3<f32>(0.0))).rgb, clamp(alpha, 0.0, 1.0));
}

// Shadow casters: position only.
@vertex
fn vs_box_shadow(v: VertexIn) -> @builtin(position) vec4<f32> {
    return view.view_proj * vec4<f32>(v.center + v.position * v.half, 1.0);
}

@vertex
fn vs_sphere_shadow(v: VertexIn) -> @builtin(position) vec4<f32> {
    return view.view_proj * vec4<f32>(v.center + v.position * v.half.x, 1.0);
}
