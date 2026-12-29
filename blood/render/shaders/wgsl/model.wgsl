// Baked models (`ig.model`): skinned on the GPU and physically shaded per material (or from
// the model's textures where a vertex is flagged TEXTURED), with SVG decals from the atlas and
// optional ink outlines (the inverted hull: back faces pushed out along the normal).

@group(1) @binding(0) var<uniform> draw: Draw;

// ---- a figure's own light (light/balance.blood) -------------------------------------------------
// What lights a figure besides the scene: the blows landing on it, and the rim and the soft key that
// set it off from its ground. It is light, thrown on the figure's own surface and sent back in its own
// colours, never a colour laid over it; what of it there is was measured against the scene's
// light on the CPU, so it is as strong by moonlight as at noon, to the eye.

const HITS: u32 = 3u;
const HIT_LANES: u32 = 7u;
const RIM_LANE: u32 = 21u;
const KEY_LANE: u32 = 22u;
const MOST_LANE: u32 = 23u;
// How far a blow's light runs on the way it drives, and back against it, in reaches across.
const HIT_ON: f32 = 1.7;
const HIT_BACK: f32 = 0.7;
// The heart of a blow, where it touches: how wide (a share of its reach), and how much brighter.
const HIT_HEART: f32 = 0.3;
const HIT_HEART_LIGHT: f32 = 1.6;
// The least a surface sends back of this light: black fur still catches it; and at the rim, where
// everything shines at a glancing look: skin, cloth and steel, and hair somewhat less (its strands
// turn every way at once: as bright as skin, a whole mane would turn silver).
const OWN_FLOOR: f32 = 0.07;
const SURFACE_SHEEN: f32 = 0.2;
const HAIR_SHEEN: f32 = 0.14;

fn own_lane(i: u32) -> f32 {
    return draw.recolor[i].w;
}

// The blows' light at `world` on a surface facing `n` (irradiance), falling from each contact out
// over the body: x as it falls there, y as the surface, turned to it or away, takes it.
fn hit_light(n: vec3<f32>, world: vec3<f32>) -> vec2<f32> {
    var light = vec2<f32>(0.0);
    for (var h = 0u; h < HITS; h = h + 1u) {
        let i = h * HIT_LANES;
        let strength = own_lane(i + 6u);
        if (strength <= 0.0) {
            continue;
        }
        let reach = own_lane(i + 3u);
        // What stands off the surface (fur, hair, cloth) is lit as the surface under it.
        let off = world - vec3<f32>(own_lane(i), own_lane(i + 1u), own_lane(i + 2u));
        let d = off - n * clamp(dot(off, n), 0.0, reach);
        let way = vec2<f32>(own_lane(i + 4u), own_lane(i + 5u));
        var along = 0.0;
        var turned = 1.0;
        if (way.x < 1.5) {
            let push = octahedral_decode(way);
            let on = dot(d, push);
            along = on * on * (1.0 - 1.0 / pow(select(HIT_BACK, HIT_ON, on > 0.0), 2.0));
            // Squared: the picture levels bright places off, and the body must keep its round under it.
            let facing = clamp(0.15 - 0.9 * dot(n, push), 0.0, 1.0);
            turned = facing * facing;
        }
        let r2 = (dot(d, d) - along) / (reach * reach);
        if (r2 >= 1.0) {
            continue;
        }
        let fall = (1.0 - r2) * (1.0 - r2);
        let heart = (1.0 - smoothstep(0.0, HIT_HEART * HIT_HEART, r2)) * HIT_HEART_LIGHT;
        light = light + strength * (fall + heart) * vec2<f32>(1.0, turned);
    }
    return light;
}

// A figure's own light sent back to the eye by a surface of `base` at `world` facing `n`, `open` of the
// sky seen from there and `sheen` its shine at a glancing look: added to what the scene lights (`shade_surface`, `shade_hair`).
fn own_light(base: vec3<f32>, n: vec3<f32>, world: vec3<f32>, open: f32, sheen: f32) -> vec3<f32> {
    let rim = own_lane(RIM_LANE);
    let key = own_lane(KEY_LANE);
    let sent = (base + OWN_FLOOR * (1.0 - base)) / PI;
    var color = vec3<f32>(0.0);
    if (rim + key > 0.0) {
        let v = normalize(view.eye.xyz - world);
        let up = vec3<f32>(0.0, 1.0, 0.0);
        let sun = scene.sun_dir.xyz;
        // In the colours of the scene's own light: its key's and its sky's.
        let sky = scene.sun_color.rgb / PI + sh_irradiance(up);
        let tint = sky / max(dot(sky, vec3<f32>(0.2126, 0.7152, 0.0722)), 1e-6);
        // The rim comes from behind the figure, on the side the key light stands; the key from over
        // the eye's shoulder on that side.
        let behind = normalize(sun - v * (dot(sun, v) + 0.6) + up * 0.5);
        let before = normalize(sun + v * 0.9 + up * 0.5);
        let edge = 1.0 - clamp(dot(n, v), 0.0, 1.0);
        let caught = edge * edge * edge * smoothstep(-0.3, 0.7, dot(n, behind));
        let soft = clamp(dot(n, before) * 0.6 + 0.4, 0.0, 1.0);
        let shine = (base + sheen * (1.0 - base)) / PI;
        color = tint * (shine * (rim * caught) + sent * (key * soft * soft)) * open;
    }
    if (draw.flash.w > 0.0) {
        // Levelling off short of white, by its brightness, before the surface's turn shades it: its
        // colours and its relief stay under the hardest blow.
        let fell = hit_light(n, world);
        let lit = sent * draw.flash.rgb * fell.x;
        color = color + lit / (1.0 + brightest(lit) / max(own_lane(MOST_LANE), 1e-6)) * (fell.y / max(fell.x, 1e-6));
    }
    return color;
}

@group(2) @binding(0) var atlas: texture_2d<f32>;
@group(2) @binding(1) var atlas_sampler: sampler;
@group(2) @binding(2) var base_map: texture_2d<f32>;
@group(2) @binding(3) var normal_map: texture_2d<f32>;
@group(2) @binding(4) var orm_map: texture_2d<f32>;
@group(2) @binding(5) var surface_sampler: sampler;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(7) tangent: vec4<f32>,
    @location(8) uv: vec2<f32>,
    @location(2) joints: vec4<u32>,
    @location(3) weights: vec4<f32>,
    @location(4) decal_uv: vec2<f32>,
    @location(5) decal_fade: f32,
    @location(6) material: u32,
    @location(9) centre: vec3<f32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) decal_uv: vec2<f32>,
    @location(3) decal_fade: f32,
    @location(4) @interpolate(flat) material: u32,
    // xyz: tangent (or, without one, the bone's up axis: hair strands); w: bitangent sign
    @location(5) tangent: vec4<f32>,
    @location(6) uv: vec2<f32>,
};

fn bone(j: u32) -> SkinBone {
    let i = min(j, MAX_BONES - 1u) * 2u;
    return SkinBone(draw.bones[i], draw.bones[i + 1u]);
}

// A cloth vertex the simulation posed already (model space): only placed in the world.
fn posed_cloth(v: VertexIn) -> Skinned {
    var out: Skinned;
    out.position = (draw.model * vec4<f32>(v.position, 1.0)).xyz;
    out.normal = normalize((draw.model * vec4<f32>(v.normal, 0.0)).xyz);
    out.tangent = (draw.model * vec4<f32>(v.tangent.xyz, 0.0)).xyz;
    out.up = (draw.model * vec4<f32>(0.0, 1.0, 0.0, 0.0)).xyz;
    return out;
}

fn is_posed_cloth(v: VertexIn) -> bool {
    return (v.material & CLOTH) != 0u && draw.params.y > 0.5;
}

fn skin(v: VertexIn) -> Skinned {
    if (is_posed_cloth(v)) {
        return posed_cloth(v);
    }
    let s = skin_centre(bone(v.joints.x), bone(v.joints.y), bone(v.joints.z), bone(v.joints.w), v.weights,
        v.position, v.centre);
    return skinned_world(draw.model, s, v.normal, v.tangent.xyz);
}

@vertex
fn vs_model(v: VertexIn, @builtin(vertex_index) index: u32) -> VertexOut {
    let s = skinned(v, index);
    var out: VertexOut;
    out.clip = view.view_proj * vec4<f32>(s.position, 1.0);
    out.world = s.position;
    out.normal = s.normal;
    out.decal_uv = v.decal_uv;
    out.decal_fade = v.decal_fade;
    out.material = v.material;
    let has_tangent = dot(v.tangent.xyz, v.tangent.xyz) > 0.01;
    // Unit, however the instance is scaled: its length is part of the frame.
    let tangent = s.tangent * inverseSqrt(max(dot(s.tangent, s.tangent), 1e-12));
    out.tangent = select(vec4<f32>(s.up, 0.0), vec4<f32>(tangent, v.tangent.w), has_tangent);
    out.uv = v.uv;
    return out;
}

// The finest level of the model's surface maps its draws sample (`draw.params.x` less one), counted
// from the first level the maps are bound from (meshes/model_maps.blood `ModelSurface`: the whole
// levels of what it shows are left out of the views it binds, the fraction left is kept here): 0, all
// of them; above it while levels the GPU was given lately fade in, or fade out before they go.
fn surface_finest() -> f32 {
    return max(draw.params.x - 1.0, 0.0);
}

// The footprint of a pixel on the model's surface maps, for `textureSampleGrad`: the derivatives of
// `uv` with the surface bias (`view.wind.w`, log2) applied first, then, where it is narrower than
// a texel of the finest level drawn (`surface_finest`), widened to it, so neither the level the GPU
// picks nor anisotropic filtering's probes along the footprint sample a finer one. A GPU filtering
// anisotropically picks the level by the footprint's narrow side, and two long steps going almost
// the same way make a narrow footprint too: so it is the ellipse the two steps span (in texels)
// that is widened, along its own axes, and not each step (after das-engine's `no_finer`). Wide
// enough already, the derivatives are left as they are.
fn surface_footprint(uv: vec2<f32>) -> mat2x2<f32> {
    let size = vec2<f32>(textureDimensions(base_map, 0));
    let bias = exp2(view.wind.w);
    let dx = dpdx(uv) * bias;
    let dy = dpdy(uv) * bias;
    let tx = dx * size;
    let ty = dy * size;
    let least = exp2(surface_finest());
    let xx = tx.x * tx.x + ty.x * ty.x;
    let yy = tx.y * tx.y + ty.y * ty.y;
    let xy = tx.x * tx.y + ty.x * ty.y;
    let middle = (xx + yy) * 0.5;
    let apart = sqrt((xx - yy) * (xx - yy) * 0.25 + xy * xy);
    // Of the two ways to say where the long axis points, the one that is not almost nothing.
    let long = select(vec2<f32>(xy, middle + apart - xx), vec2<f32>(middle + apart - yy, xy), xx > yy);
    let way = select(vec2<f32>(1.0, 0.0), long / max(length(long), 1e-30), dot(long, long) > 1e-30);
    let wide = sqrt(max(middle + apart, least * least));
    let narrow = sqrt(max(middle - apart, least * least));
    let wide_enough = middle - apart >= least * least;
    return mat2x2<f32>(
        select(way * wide / size, dx, wide_enough),
        select(vec2<f32>(-way.y, way.x) * narrow / size, dy, wide_enough),
    );
}

fn material(m: u32, i: u32) -> vec4<f32> {
    return draw.materials[min(m, 23u) * 4u + i];
}

// Whether the instance's fragment at `pixel` is left out, `params.z` of it dissolved
// (`ModelInstance.dissolve`) through the ordered dither a static mesh dissolves through: every
// pass leaves out the same share (its shadow, its depth and its hair with it), so a figure fading
// in fills in evenly.
fn model_dissolved(pixel: vec2<f32>) -> bool {
    return dissolved(pixel, draw.params.z);
}

@fragment
fn fs_model(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let m = in.material & 0xffu;
    let decal = (in.material >> 8u) & 0xffu;
    let textured = (in.material & TEXTURED) != 0u && draw.params.x > 0.5;
    let m0 = material(m, 0u);
    let m2 = material(m, 2u);
    let m3 = material(m, 3u);

    // Every texture is sampled unconditionally (derivatives need uniform control flow), then chosen.
    let footprint = surface_footprint(in.uv);
    let tex_base = textureSampleGrad(base_map, surface_sampler, in.uv, footprint[0], footprint[1]);
    let tex_normal = mapped_normal(textureSampleGrad(normal_map, surface_sampler, in.uv, footprint[0], footprint[1]));
    let tex_orm = textureSampleGrad(orm_map, surface_sampler, in.uv, footprint[0], footprint[1]);
    // Once its finest level is there, what goes on below it.
    let map_size = vec2<f32>(textureDimensions(base_map, 0));
    let laid = map_laid(in.uv, map_size, in.world) + vec2<f32>(surface_finest(), 0.0);
    let relief = select(0.0, finer_relief(tex_orm.g, tex_orm.b, tex_orm.a), (in.material & FINE) != 0u);
    let finer = finer_than_map(in.uv * map_size, laid, tex_normal, tex_orm.g, relief);
    let rect = draw.decals[min(decal, 7u)];
    let duv = clamp(in.decal_uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let texel = textureSample(atlas, atlas_sampler, mix(rect.xy, rect.zw, duv));

    var geometric = normalize(in.normal);
    if (!front) {
        geometric = -geometric;
    }
    // Normal mapping in the frame the map was baked in (ig.mesh's tangents.blood): the vertices'
    // normals and tangents as interpolated, never made unit or square again here.
    var n = geometric;
    let t = in.tangent.xyz - geometric * dot(geometric, in.tangent.xyz);
    let t_len = length(t);
    if (textured && t_len > 1e-4 && in.tangent.w != 0.0) {
        let across = select(-in.normal, in.normal, front);
        let b = cross(across, in.tangent.xyz) * in.tangent.w;
        n = normalize(in.tangent.xyz * finer.n.x + b * finer.n.y + across * max(finer.n.z, 0.05));
    }
    // Strands follow the tangent (for untextured vertices: the bone's up axis along the
    // surface). Where that is ill-defined (the surface faces along it) strand highlights fade
    // to ordinary ones.
    let strand = t / max(t_len, 1e-4);
    let strand_weight = smoothstep(0.15, 0.45, t_len);

    var base = select(m0.rgb, tex_base.rgb * draw.recolor[min(m, 23u)].rgb, textured);
    if (textured && (in.material & DETAIL) != 0u) {
        base = m0.rgb * tex_base.rgb * DETAIL_RANGE;
    }
    base = base * select(1.0, finer.tone, textured);
    if ((textured && tex_base.a < 0.5) || model_dissolved(in.clip.xy)) {
        discard;
    }
    // Decal over the base: premultiplied alpha, over = src + dst * (1 - a).
    let inside = all(in.decal_uv >= vec2<f32>(0.0)) && all(in.decal_uv <= vec2<f32>(1.0));
    let amount = select(0.0, clamp(in.decal_fade, 0.0, 1.0), decal != 255u && inside);
    base = mix(base, texel.rgb + base * (1.0 - texel.a), amount);

    let rough_in = select(m0.w, finer.roughness, textured);
    let roughness = specular_aa(n, rough_in);
    var s: Surface;
    s.base = base;
    s.n = n;
    s.geometric = geometric;
    s.strand = strand;
    // Decals (eyes, emblems) are printed on: a little smoother than what they sit on.
    s.roughness = mix(roughness, min(roughness, 0.45), amount * texel.a);
    s.metalness = select(m2.x, tex_orm.b, textured);
    s.subsurface = select(m2.y, tex_orm.a, textured);
    s.sheen = m2.z;
    s.anisotropy = m2.w * (1.0 - amount * texel.a) * strand_weight;
    s.occlusion = select(1.0, tex_orm.r, textured);
    s.emissive = base * m3.x;
    s.rim = m3.y;
    s.coat = m3.z;
    s.coat_roughness = m3.w;
    // Out in the rain: soaked a little darker, and glistening.
    s = soaked(s, in.world, 0.3);

    let depth = -(view.view * vec4<f32>(in.world, 1.0)).z;
    let hidden = surface_occlusion(in.clip.xy, depth);
    let ao = hidden.x;
    let shadow = sun_shadow(in.world, geometric, depth) * hidden.y;
    let color = shade_surface(s, in.world, ao, shadow) + own_light(s.base, n, in.world, s.occlusion * ao, SURFACE_SHEEN);
    return encode_hdr(apply_fog(color, in.world));
}

// Prepass (view normal and depth for ambient occlusion) and shadow casting share this: only
// textured cut-outs need the fragment stage.
struct DepthOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) @interpolate(flat) material: u32,
};

@vertex
fn vs_model_depth(v: VertexIn, @builtin(vertex_index) index: u32) -> DepthOut {
    let s = skinned(v, index);
    var out: DepthOut;
    out.clip = view.view_proj * vec4<f32>(s.position, 1.0);
    out.world = s.position;
    out.normal = s.normal;
    out.uv = v.uv;
    out.material = v.material;
    return out;
}

fn cut_out(in: DepthOut) {
    let alpha = textureSampleLevel(base_map, surface_sampler, in.uv, surface_finest()).a;
    if (((in.material & TEXTURED) != 0u && draw.params.x > 0.5 && alpha < 0.5) || model_dissolved(in.clip.xy)) {
        discard;
    }
}

@fragment
fn fs_model_prepass(in: DepthOut) -> @location(0) vec4<f32> {
    cut_out(in);
    return prepass_output(normalize(in.normal), in.world);
}

@fragment
fn fs_model_shadow(in: DepthOut) {
    cut_out(in);
}

struct OutlineOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) @interpolate(flat) material: u32,
    @location(2) uv: vec2<f32>,
};

@vertex
fn vs_outline(v: VertexIn, @builtin(vertex_index) index: u32) -> OutlineOut {
    let s = skinned(v, index);
    let clip = view.view_proj * vec4<f32>(s.position, 1.0);
    // World size of one pixel at this depth; the line is `viewport.z` pixels (times the
    // material's width), but never thicker than 1.2 cm, so distant characters are not blobs.
    let pixel = 2.0 * max(clip.w, 0.01) * view.viewport.w / view.viewport.y;
    let width = min(view.viewport.z * pixel, 0.012) * material(v.material & 0xffu, 1u).w;
    let pushed = s.position + s.normal * width;
    var out: OutlineOut;
    out.clip = view.view_proj * vec4<f32>(pushed, 1.0);
    out.world = pushed;
    out.material = v.material;
    out.uv = v.uv;
    return out;
}

@fragment
fn fs_outline(in: OutlineOut) -> @location(0) vec4<f32> {
    let alpha = textureSampleLevel(base_map, surface_sampler, in.uv, surface_finest()).a;
    if (((in.material & TEXTURED) != 0u && draw.params.x > 0.5 && alpha < 0.5) || model_dissolved(in.clip.xy)) {
        discard;
    }
    let ink = material(in.material & 0xffu, 1u).rgb;
    // Ink catches a little of the sky so it is not a hole in the image.
    let color = ink * (sh_irradiance(vec3<f32>(0.0, 1.0, 0.0)) * 0.5 + scene.sun_color.rgb * 0.05);
    return encode_hdr(apply_fog(color, in.world));
}
