// Hair cards (appended to model.wgsl): strips textured with strands (alpha: coverage; normal:
// strand cylinders across the card; ORM: occlusion, roughness, highlight shift, transmission),
// drawn from both sides with alpha to coverage under MSAA (dithered alpha test without it).
// Vertex data: decal_uv = (along 0 root .. 1 tip, depth 0 scalp .. 1 outermost), decal_fade =
// random per lock.
//
// Shading (shared with strands.wgsl) is Marschner's, after Karis' real-time fit: a white
// reflection (R) shifted towards the root, a coloured one (TRT) shifted towards the tip, light
// through the fibres from behind (TT) and a tinted scatter through the volume, with a deep-opacity
// stand-in (how far out in the volume a point is, and how much hair the light crosses to reach
// it) shading the inside of the mass, and a little per-strand jitter of the highlight.

// Interleaved gradient noise (Jimenez): a well-spread per-pixel threshold.
fn hair_noise(p: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

// Coverage from strand alpha: what mip averaging takes away at a distance is given back (thin
// strands would otherwise fade to nothing), then sharpened to a crisp edge one pixel wide
// (alpha to coverage antialiases it).
fn hair_coverage(uv: vec2<f32>, raw: f32) -> f32 {
    let texel = uv * vec2<f32>(textureDimensions(base_map, 0));
    let dx = dpdx(texel);
    let dy = dpdy(texel);
    let lod = max(surface_finest(), 0.5 * log2(max(max(dot(dx, dx), dot(dy, dy)), 1e-8)));
    let a = raw * (1.0 + lod * 0.3);
    return clamp((a - 0.45) / max(fwidth(a), 1e-4) + 0.5, 0.0, 1.0);
}

struct HairSurface {
    // Linear albedo of a single fibre's colour.
    base: vec3<f32>,
    // The hair volume's normal (soft diffuse, ambient, rim).
    n: vec3<f32>,
    geometric: vec3<f32>,
    // Along the fibre, root to tip.
    strand: vec3<f32>,
    roughness: f32,
    // Per-fibre jitter of the cuticle tilt (radians): breaks the highlight into strands without
    // breaking its band apart.
    shift: f32,
    transmission: f32,
    // Ambient occlusion from the hair over this point (0 buried .. 1 outermost).
    occlusion: f32,
    sparkle: f32,
    rim: f32,
    // How far out in the hair's volume (0 under all of it .. 1 nothing over it): the deep-opacity
    // stand-in that shades the inside of the mass and darkens light reaching it through the hair.
    exposure: f32,
};

// Normalised Gaussian.
fn hair_gauss(width: f32, x: f32) -> f32 {
    return exp(-0.5 * x * x / (width * width)) / (2.5066283 * width);
}

// Schlick's Fresnel for a fibre (n = 1.55).
fn hair_fresnel(cos_theta: f32) -> f32 {
    let f0 = 0.04652;
    let x = 1.0 - clamp(cos_theta, 0.0, 1.0);
    return f0 + (1.0 - f0) * x * x * x * x * x;
}

// Light through the hair before it reaches this point: the deep-opacity stand-in. Light from
// outside the volume crosses the hair over the point (none at the surface); light grazing the
// volume crosses more of it.
fn hair_self_shadow(s: HairSurface, l: vec3<f32>) -> f32 {
    let n_l = dot(s.n, l);
    let path = (1.0 - s.exposure) / max(n_l * 0.6 + 0.55, 0.2);
    return exp(-2.4 * path);
}

// A fibre lit from `l` (Marschner, after Karis' real-time fit): R, the white reflection off the
// cuticle, shifted towards the root; TRT, the light that went in and back out, coloured by the
// fibre and shifted towards the tip; TT, the light through the fibre from behind; and the light
// scattered on through the volume (a soft, tinted diffuse). Per unit irradiance.
fn hair_bsdf(s: HairSurface, v: vec3<f32>, l: vec3<f32>, self_shadow: f32) -> vec3<f32> {
    let t = s.strand;
    let sin_l = clamp(dot(t, l), -1.0, 1.0);
    let sin_v = clamp(dot(t, v), -1.0, 1.0);
    let cos_d = cos(0.5 * abs(asin(sin_v) - asin(sin_l)));
    let lp = l - t * sin_l;
    let vp = v - t * sin_v;
    let cos_phi = dot(lp, vp) * inverseSqrt(max(dot(lp, lp) * dot(vp, vp), 1e-6));
    let cos_half_phi = sqrt(clamp(0.5 + 0.5 * cos_phi, 0.0, 1.0));
    let v_l = dot(v, l);

    let rough = clamp(s.roughness, 0.18, 1.0);
    let b = rough * rough;
    let tilt = 0.06 + s.shift;
    let h = sin_l + sin_v;

    // R: shifted by twice the cuticle tilt towards the root.
    let r_m = hair_gauss(max(b * 1.4142 * cos_half_phi, 0.03), h + 2.0 * tilt);
    let r = r_m * 0.25 * cos_half_phi * hair_fresnel(sqrt(clamp(0.5 + 0.5 * v_l, 0.0, 1.0)));

    // TRT: coloured, wider, shifted the other way.
    let trt_m = hair_gauss(b * 2.0, h - 3.0 * tilt);
    let f = hair_fresnel(cos_d * 0.5);
    let trt_n = exp(17.0 * cos_phi - 16.78);
    let tint = pow(max(s.base, vec3<f32>(1e-4)), vec3<f32>(0.8 / max(cos_d, 0.2)));
    let trt = trt_m * trt_n * (1.0 - f) * (1.0 - f) * f * tint;

    // TT: through the fibre, towards the eye when the light is behind.
    let tt_m = hair_gauss(b * 0.5, h - tilt);
    let tt_n = exp(-3.65 * cos_phi - 3.98);
    let tt_tint = pow(max(s.base, vec3<f32>(1e-4)), vec3<f32>(0.5 / max(cos_d, 0.2)));
    let tt = tt_m * tt_n * tt_tint * s.transmission;

    // Multiple scattering through the volume: wrapped, tinted towards the hair's own colour.
    let n_l = dot(s.n, l);
    let wrap = clamp((n_l + 1.0) * 0.25, 0.0, 1.0);
    let kajiya = sqrt(max(1.0 - sin_l * sin_l, 0.0));
    let diffuse = s.base * (mix(wrap, kajiya * 0.5, 0.3) * (1.0 / PI) * 2.0);

    let spec = (mix(vec3<f32>(1.0), sqrt(s.base) * 2.0, 0.25) * r * s.sparkle * 1.3 + trt * 6.0) * self_shadow;
    return diffuse * mix(self_shadow, 1.0, 0.25) + spec + tt * 2.0 * mix(self_shadow, 1.0, 0.5);
}

fn hair_light(s: HairSurface, v: vec3<f32>, l: vec3<f32>, radiance: vec3<f32>, shadow: f32) -> vec3<f32> {
    return hair_bsdf(s, v, l, hair_self_shadow(s, l) * shadow) * radiance;
}

fn shade_hair(s: HairSurface, world: vec3<f32>, ao: f32, sun_shadow_amount: f32) -> vec3<f32> {
    let v = normalize(view.eye.xyz - world);
    var color = hair_light(s, v, scene.sun_dir.xyz, scene.sun_color.rgb, sun_shadow_amount);
    let count = i32(scene.zenith.w);
    for (var i = 0; i < 3; i = i + 1) {
        if (i < count) {
            color = color + hair_light(s, v, scene.light_dir[i].xyz, scene.light_color[i].rgb, 1.0);
        }
    }
    let occlusion = s.occlusion * ao;
    // The lamps and effects near, as one light from the way most of it comes (`Gathered`): the fibre's own
    // shine and what goes through it, so that black fur beside a lamp is seen by its gloss; what comes
    // from every side at once only tints it. Most lamps cast no shadow, so what the hair grows on stands
    // in the way here: past it, a lamp behind lights only the strands at its edge.
    let lamps = point_gathered_on(world, s.geometric);
    let one_way = clamp(length(lamps.way), 0.0, 1.0);
    if (one_way > 0.01) {
        let l = lamps.way / one_way;
        let past = smoothstep(-0.35, 0.45, dot(s.geometric, l));
        color = color + hair_light(s, v, l, lamps.light * (PI * one_way * past), ao);
    }
    color = color + s.base * lamps.light * ((1.0 - one_way) * 0.5 * occlusion);
    let irradiance = ambient_light(probe_at(world, s.n), s.n);
    color = color + s.base * irradiance * occlusion;
    // Sky along the strands: a dim, stretched reflection.
    let r = reflect(-v, s.n);
    let t_r = dot(s.strand, r);
    color = color + env_specular(r, 0.6) * 0.03 * sqrt(max(1.0 - t_r * t_r, 0.0)) * occlusion;
    // Rim: sky and sun light caught by the strands along the silhouette.
    let n_v = clamp(abs(dot(s.n, v)), 1e-4, 1.0);
    let fresnel = pow(1.0 - n_v, 3.0);
    let rim_light = irradiance * 0.6 + scene.sun_color.rgb * 0.15 * sun_shadow_amount;
    color = color + s.base * rim_light * fresnel * s.rim * scene.params.z * occlusion;
    return color;
}

struct HairShaded {
    color: vec4<f32>,
    coverage: f32,
};

fn hair_fragment(in: VertexOut) -> HairShaded {
    // Every texture is sampled and every derivative taken in uniform control flow.
    let footprint = surface_footprint(in.uv);
    let tex_base = textureSampleGrad(base_map, surface_sampler, in.uv, footprint[0], footprint[1]);
    let tex_normal = mapped_normal(textureSampleGrad(normal_map, surface_sampler, in.uv, footprint[0], footprint[1]));
    let tex_orm = textureSampleGrad(orm_map, surface_sampler, in.uv, footprint[0], footprint[1]);
    let coverage = hair_coverage(in.uv, tex_base.a);

    let m = in.material & 0xffu;
    let along = in.decal_uv.x;
    let depth_layer = in.decal_uv.y;
    let random = in.decal_fade;

    // Bent normal (towards the hair's volume) for soft shading; no flip on back faces: both sides
    // of a card belong to the same volume.
    let geometric = normalize(in.normal);
    let t_raw = in.tangent.xyz - geometric * dot(geometric, in.tangent.xyz);
    let strand = t_raw / max(length(t_raw), 1e-4);
    let across = cross(geometric, strand) * select(1.0, in.tangent.w, in.tangent.w != 0.0);

    var s: HairSurface;
    s.base = tex_base.rgb * draw.recolor[min(m, 23u)].rgb;
    s.n = normalize(geometric * max(tex_normal.z, 0.3) + across * tex_normal.y);
    s.geometric = geometric;
    s.strand = strand;
    s.roughness = tex_orm.g;
    s.shift = (tex_orm.b - 0.5) * 0.05 + (random - 0.5) * 0.03;
    s.transmission = tex_orm.a;
    // Strands behind strands, inner layers, and roots are in each other's shade.
    s.occlusion = tex_orm.r * mix(0.55, 1.0, depth_layer) * mix(0.75, 1.0, smoothstep(0.0, 0.2, along));
    s.sparkle = mix(0.9, 1.1, random);
    s.rim = material(m, 3u).y;
    s.exposure = mix(0.45, 1.0, depth_layer) * mix(0.6, 1.0, smoothstep(0.0, 0.2, along));
    // The scalp cap (depth 0) is the bottom of the hair: deep in its shade, it shows only in
    // the gaps between locks or strands, as depth rather than as a shine of its own.
    let cap = 1.0 - smoothstep(0.0, 0.05, depth_layer);
    s.base = s.base * mix(1.0, 0.55, cap);
    s.exposure = s.exposure * mix(1.0, 0.2, cap);
    s.occlusion = s.occlusion * mix(1.0, 0.6, cap);

    let depth = -(view.view * vec4<f32>(in.world, 1.0)).z;
    let ao = screen_ao(in.clip.xy, depth);
    let shadow = sun_shadow(in.world, geometric, depth);
    let color = shade_hair(s, in.world, ao, shadow) + own_light(s.base, geometric, in.world, s.occlusion * ao, HAIR_SHEEN);
    var out: HairShaded;
    out.color = encode_hdr(apply_fog(color, in.world));
    out.coverage = coverage;
    return out;
}

@fragment
fn fs_hair(in: VertexOut) -> @location(0) vec4<f32> {
    let shaded = hair_fragment(in);
    // A little noise spreads the few coverage levels of 4× MSAA into a finer dither.
    let alpha = clamp(shaded.coverage + (hair_noise(in.clip.xy) - 0.5) * 0.2, 0.0, 1.0);
    if (alpha <= 0.0 || model_dissolved(in.clip.xy)) {
        discard;
    }
    return vec4<f32>(shaded.color.rgb, alpha);
}

@fragment
fn fs_hair_dithered(in: VertexOut) -> @location(0) vec4<f32> {
    let shaded = hair_fragment(in);
    if (shaded.coverage < hair_noise(in.clip.xy) * 0.9 + 0.05 || model_dissolved(in.clip.xy)) {
        discard;
    }
    return vec4<f32>(shaded.color.rgb, 1.0);
}

fn hair_cut_out(in: DepthOut, threshold: f32) {
    let alpha = textureSampleLevel(base_map, surface_sampler, in.uv, surface_finest()).a;
    if (alpha < threshold || model_dissolved(in.clip.xy)) {
        discard;
    }
}

@fragment
fn fs_hair_prepass(in: DepthOut) -> @location(0) vec4<f32> {
    hair_cut_out(in, 0.5);
    return prepass_output(normalize(in.normal), in.world);
}

@fragment
fn fs_hair_shadow(in: DepthOut) {
    // Dithered: thin strands cast a partial, filtered shadow instead of none.
    hair_cut_out(in, hair_noise(in.clip.xy) * 0.6 + 0.2);
}
