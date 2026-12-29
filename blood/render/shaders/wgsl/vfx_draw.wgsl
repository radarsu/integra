// The VFX as the scene draws them (effects/vfx_draw.blood), with the other soft sprites
// (base/soft_order.blood): after vfx.wgsl.
//
// Everything is laid over the scene premultiplied, as the particles are: the light it gives off
// screens over what is behind it (`s + d·(1 - s)` in the stored range, so stacked fire burns
// towards white without overflowing it), what it reflects is laid over it as much as it is there.

// The light a dense liquid keeps of its own: nothing beside a day's, but by night it still shows its
// colour, as blood must, and not a black hole in the picture.
const DENSE_FLOOR: f32 = 0.1;

// A liquid book's frame shaded as water, as it is seen: mostly clear. What draws it is what it does to
// light: it bends what is behind it (its refraction, a distorting copy of each sprite the effect draws
// beside it at `High`, bending by its thickness), mirrors the sky above or the ground's light below
// by its normal (A.rg, in the frame: across, up, towards the eye) with a fresnel, so its edges, seen
// at a grazing angle, shine; glints the sun (or the moon) and the lamps near it; and is white where it
// is broken into foam (B.r), lit as a surface. Its body hides only a little of what is behind it, as
// much as it is thick (A.b), tinted by the sprite's colour: a thin sheet is nearly clear, a deep one
// greener. The sky, the shadow and the lamps are there as much as the sprite is `lit`.
//
// As `dense` as the sprite says its liquid is (look.y: a liquid gives off no light), it turns from
// clear water into one that hides what is behind it (blood, mud): its body stands wherever there is
// any of it, shaded as a surface in its colour, darker where it is thick, and what breaks up is drops
// of itself, not foam. Its skin is duller than water's, mirroring and glinting a third as much, and
// light carries inside it, so it keeps its colour in the shade.
fn vfx_water(in: SpriteOut, texels: VfxTexels) -> vec4<f32> {
    let opacity = texels.a.a * texels.keep * in.look.w;
    let nxy = texels.a.xy * 2.0 - 1.0;
    let n = vec3<f32>(nxy, sqrt(max(1.0 - dot(nxy, nxy), 0.0)));
    let thick = texels.a.b;
    let dense = clamp(in.look.y, 0.0, 1.0);
    let eye = vec3<f32>(0.0, 0.0, 1.0);
    let fresnel = 0.02 + 0.98 * pow(1.0 - clamp(n.z, 0.0, 1.0), 5.0);
    let sun_way = normalize(in.sun.xyz + vec3<f32>(0.0, 0.0, 1e-5));
    let sun = scene.sun_color.rgb * in.sun.w;
    let facing = max(dot(n, sun_way), 0.0);
    // Glints: a sharp one and a soft sheen round it, from the sun and from the lamps.
    let nh = max(dot(n, normalize(sun_way + eye)), 0.0);
    var glint = sun * (pow(nh, 600.0) * 24.0 + pow(nh, 60.0) * 0.8);
    let lamp_way = in.local_way.xyz;
    let lamps = in.local_light.rgb * PI;
    if (dot(lamp_way, lamp_way) > 1e-8) {
        let lh = max(dot(n, normalize(normalize(lamp_way) + eye)), 0.0);
        glint = glint + lamps * (pow(lh, 300.0) * 12.0 + pow(lh, 30.0) * 0.6);
    }
    // What it mirrors: the sky above or the ground's light below, by where its reflection points
    // (the sky's radiance near the horizon is well over its mean: what a moonlit night shows on
    // water too, so its edges still catch the eye in the dark).
    let up = clamp(n.z * n.y + 0.5, 0.0, 1.0);
    let sky = mix(in.sky_down, in.sky_up, up) * (2.5 / PI) + lamps * 0.08;
    let mirrored = (sky * fresnel + glint * max(fresnel, 0.06)) * opacity * (1.0 - 0.65 * dense);
    let around = (in.sky_up + in.sky_down) * 0.5 + lamps * 0.5;
    let body_alpha = opacity * mix(0.06 + 0.34 * thick * thick, clamp(0.55 + thick * 1.5, 0.0, 1.0), dense);
    let body_light = sun * mix(0.1 + 0.2 * facing, 0.2 + 0.5 * facing, dense) + around * (1.0 + 0.8 * dense) + DENSE_FLOOR * dense;
    let body = in.tint_lit.rgb * body_light * mix(thick, 1.2 - 0.7 * thick, dense);
    let foam = clamp(texels.c.r * opacity, 0.0, 1.0) * (1.0 - dense);
    let foam_light = (sun * (0.4 + 0.6 * facing) + around * 1.3) * 0.9;
    let light = (body * body_alpha + mirrored) * (1.0 - foam) + foam_light * foam;
    let alpha = foam + (1.0 - foam) * body_alpha;
    let cover = soft_fade(in.clip.xy, in.local_way.w, in.local_light.w);
    return vfx_out(light, alpha, cover, in.fog_keep, in.fog_add);
}

@fragment
fn fs_sprite(in: SpriteOut) -> @location(0) vec4<f32> {
    let texels = vfx_sprite_texels(in.uv_frame, in.look.z);
    if (vfx_liquid_book(in.uv_frame)) {
        return vfx_water(in, texels);
    }
    let a = texels.a;
    let c = texels.c;
    let keep = texels.keep;
    let opacity = a.a * keep * in.look.w;
    let glow_amount = pow(c.g, 2.2) * keep;

    // Lit from the six ways by the sun, the local lights and the sky.
    var reflected = vec3<f32>(0.0);
    if (in.tint_lit.a > 0.0) {
        let baked = pow(vec4<f32>(a.rgb, c.r), vec4<f32>(2.2));
        let front = dot(baked, vec4<f32>(0.25));
        // Light scatters about inside gas: some of what falls on one side of it comes out of every
        // other, more the thinner it is. So its shaded folds are dim rather than black, and its thin
        // edges as bright as the light round them, never a dark rim.
        let thin = 1.0 - a.a;
        let six = mix(baked, vec4<f32>(front * 1.08), 0.22 + 0.5 * thin);
        let r = six.x;
        let tp = six.y;
        let l = six.z;
        let b = six.w;
        // Light through it from behind: as much as it is thin, and as much as it is smoke that
        // light reaches at all (its lightmaps' mean). A flame has opacity but dark lightmaps: it
        // is not lit as smoke from behind.
        let back = (1.0 - a.a * 0.85) * front;
        let sun_way = normalize(in.sun.xyz + vec3<f32>(0.0, 0.0, 1e-5));
        // Towards the light, its thin parts shine: light bent only a little on its way through.
        let past = max(-sun_way.z, 0.0);
        let shine = front * thin * past * past * past * 1.8;
        var light = scene.sun_color.rgb * in.sun.w * (vfx_six(sun_way, r, tp, l, b, front, back) + shine);
        let way = in.local_way.xyz;
        if (dot(way, way) > 1e-8) {
            light = light + in.local_light.rgb * PI * vfx_six(normalize(way), r, tp, l, b, front, back);
        } else {
            light = light + in.local_light.rgb * PI * front;
        }
        light = light + in.sky_up * (tp * 0.7 + front * 0.3) + in.sky_down * (b * 0.7 + front * 0.3);
        reflected = in.tint_lit.rgb * light * in.tint_lit.a;
    }
    let glow = vfx_ramp(in.look.x, glow_amount) * in.look.y * in.look.w;
    let cover = soft_fade(in.clip.xy, in.local_way.w, in.local_light.w);
    return vfx_out(reflected * opacity + glow, opacity, cover, in.fog_keep, in.fog_add);
}

@fragment
fn fs_ribbon(in: RibbonOut) -> @location(0) vec4<f32> {
    // Along a ribbon its colour's alpha fades it (a wake's tail): its u is in the material's own
    // units, so its fade along is the vertex's.
    let s = vfx_material(in.material, in.uv.xy, 0.0, 1.0, in.color, 0.0, vfx_ribbon_surface(in));
    let cover = soft_fade(in.clip.xy, in.uv.z, in.uv.w);
    return vfx_out(s.light, s.opacity, cover, in.fog_keep, in.fog_add);
}

@fragment
fn fs_mesh(in: MeshOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal.xyz);
    let to_eye = normalize(in.to_eye.xyz);
    let facing = dot(n, to_eye);
    let m = vfx_tables.materials[min(in.material, VFX_MATERIALS - 1u)];
    let color = vec4<f32>(in.color.rgb, in.color.a * vfx_torn(in.uv.x, in.uv.y, in.torn));
    let s = vfx_material(in.material, in.uv.xy, in.uv.z, 1.0 - abs(facing), color, in.uv.w, vfx_mesh_surface(in));
    // A one-sided material shows only the side turned towards the eye.
    var cover = soft_fade(in.clip.xy, in.normal.w, in.to_eye.w);
    if ((vfx_flags(m) & VFX_ONE_SIDED) != 0u && facing < 0.0) {
        cover = 0.0;
    }
    return vfx_out(s.light, s.opacity, cover, in.fog_keep, in.fog_add);
}
