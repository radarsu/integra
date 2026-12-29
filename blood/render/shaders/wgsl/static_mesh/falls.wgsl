// Static meshes' waterfalls (`Shading.Fall`, meshes/static_mesh.blood), after static_mesh.wgsl in the
// static mesh module (shaders/tier.blood), whose vertex, surface and lighting they use.

// ---- falls ----------------------------------------------------------------------------------
// A waterfall (`Shading.Fall`). Its pattern lives in metres across the sheet and seconds the
// water has fallen (`flight`), less the clock: each parcel of water keeps its features as it
// falls, so they pour down at the water's own speed, drawn out into streaks as it quickens: ropes
// (where the water runs thick and where thin across the sheet, slow to change as it falls),
// packets (white water falling down the ropes, their heads brightest) and fine fibres drawn
// through all of it, crisp up close. Besides, clumps that keep their size in metres however fast
// the water falls (a flow of two phases, each carrying its pattern down at the water's speed
// there and starting again faded out), so the sheet near its foot breaks into clumps rather than
// smearing into streaks. The sheet leaves its lip as dark, glassy water, whitens within its first
// second of falling, opens between its ropes and frays into fibres at its edges (which wander
// more than its middle) the further it falls (sooner the less full it runs), and thins out at its
// foot, where the foot's churn and mist take over. White water is lit
// as the thick, scattering stuff it is: from either side, the key light glowing through it from
// behind, the sky all round; glassy water mirrors the sky. No light of its own: silver under the
// moon, never a glowing toy.

// Seconds the water falls before it starts to whiten, and by when it is white through.
const FALL_GLASSY: vec2<f32> = vec2<f32>(0.12, 0.7);
// The ropes' pattern units per metre across and per second fallen; the packets'.
const FALL_ROPES: vec2<f32> = vec2<f32>(1.15, 0.32);
const FALL_PACKETS: vec2<f32> = vec2<f32>(1.9, 3.6);
// The fibres white water is drawn out into (the horsetail of Kegon's and Nachi's sheets): two
// scales of thin ridges, pattern units per metre across and per second fallen.
const FALL_FIBRES: vec4<f32> = vec4<f32>(17.0, 0.5, 33.0, 1.0);
// The clumps and drops white water breaks into: pattern units per metre across and per second.
const FALL_CLUMPS: vec2<f32> = vec2<f32>(5.5, 22.0);
// Clumps that keep their size as they fall: pattern units per metre across and per metre fallen,
// carried down by a flow whose two phases each cycle in `FALL_FLOW` seconds; the water's speed off
// its lip (metres a second, a fall's usual `speed`).
const FALL_COMETS: vec2<f32> = vec2<f32>(3.6, 0.45);
const FALL_FLOW: f32 = 0.7;
const FALL_LEAVE: f32 = 1.5;
// The veil of spray: how slowly its pattern falls (a share of the water's), its most cover, and
// how far down it starts and is full (shares of the drop).
const FALL_VEIL: vec4<f32> = vec4<f32>(0.3, 0.22, 0.08, 0.6);
// Where the sheet starts to thin out into its foot, and how much of it is left at the foot.
const FALL_FOOT: vec2<f32> = vec2<f32>(0.8, 0.3);
// White water's albedo in its tails and at its packets' heads.
const FALL_WHITE: vec2<f32> = vec2<f32>(0.62, 0.9);

// A pixel's size in a pattern's units, from how far its coordinates move across a pixel (each
// taken by `fwidth` at the top of `fs_fall`, where control flow is uniform: WGSL takes a
// derivative nowhere else, and a browser's WebGPU refuses the whole module if one is).
fn fall_footprint(d: vec2<f32>) -> f32 {
    return max(length(d), 1e-4);
}

// A soft step from `edge - width` to `edge + width`, widened by `blur` (a pixel's worth): holes
// and frayed edges that average out with distance rather than shimmer.
fn fall_step(edge: f32, width: f32, blur: f32, x: f32) -> f32 {
    let w = width + blur;
    return smoothstep(edge - w, edge + w, x);
}

// White water's light: the key light from either side (wrapped: light goes into it from any
// side and comes out everywhere), glowing through it towards the eye from behind, the sky all
// round it, and the lamps.
fn fall_white_light(s: Surface, world: vec3<f32>, v: vec3<f32>, shadow: f32) -> vec3<f32> {
    let l = scene.sun_dir.xyz;
    let n_l = dot(s.n, l);
    let wrap = clamp(abs(n_l) * 0.6 + 0.4, 0.0, 1.0);
    let through = phase_hg(dot(-v, l), 0.6) * 2.2 * clamp(0.3 - n_l, 0.0, 1.0);
    let sun = scene.sun_color.rgb * shadow * (wrap / PI + through);
    var sky = (sh_irradiance(s.n) + sh_irradiance(-s.n)) * 0.5;
    if (air_drawn()) {
        sky = sky * cloud_ambient(world);
    }
    return s.base * (sun + sky) + point_lights(s, world, v);
}

@fragment
fn fs_fall(in: MeshOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if (mesh_gone(in)) {
        discard;
    }
    // Which of its layers: the sheet (0: `fallen`), the veil of spray off its front (1: -1 less
    // it), the wet rock behind it (2: -3 less it); and how far down it.
    let z = in.params.z;
    let layer = select(select(2.0, 1.0, z > -2.5), 0.0, z > -0.5);
    let fallen = clamp(select(select(-3.0 - z, -1.0 - z, z > -2.5), z, z > -0.5), 0.0, 1.0);
    let flight = in.params.y;
    let across = in.params.x;
    let flow = clamp(in.material.x, 0.0, 1.0);
    let inner = clamp(in.material.y, 0.0, 1.0);
    // Its own phase, from where it stands, so falls alike do not pour in step.
    let phase = fract(dot(in.anchor.xz, vec2<f32>(0.0131, 0.0173))) * 61.0;
    let down = flight - scene.wind.z + phase;
    // Each parcel wanders across as it falls, more the further it has fallen and most at the
    // sheet's edges: strands that weave rather than run ruler-straight, an edge that breaks up.
    let edge = 1.0 - inner;
    let wander = fbm_d(vec2<f32>(across * 0.22 + 3.0, down * 0.55 + flight * 0.9), 2, 0.0).x
        * (0.15 + 1.1 * fallen) * (1.0 + 1.6 * edge * edge);
    let u = across + wander;
    // The water's speed there and how far it has fallen, in metres.
    let speed = FALL_LEAVE + 9.81 * flight;
    let metres = flight * (FALL_LEAVE + 4.905 * flight);
    // Every derivative the shader takes, here, before any branch: how far across, along the fall
    // and down it a pixel spans (`down` moves with `flight`: the clock and the phase are the
    // whole fall's). Each pattern's footprint is these scaled by its own frequencies.
    let d_u = fwidth(u);
    let d_across = fwidth(across);
    let d_flight = fwidth(flight);
    let d_metres = fwidth(metres);
    let d_speed = fwidth(speed);

    let geometric = normalize(select(-in.normal, in.normal, front));
    let v = normalize(view.eye.xyz - in.world);
    let depth = view_depth(in.world);
    let shadow = sun_shadow(in.world, geometric, depth);
    let side = normalize(cross(geometric, vec3<f32>(0.0, 1.0, 0.0)) + vec3<f32>(1e-4, 0.0, 0.0));

    var light = vec3<f32>(0.0);
    var alpha = 0.0;
    if (layer < 0.5) {
        let rp = vec2<f32>(u, down) * FALL_ROPES + vec2<f32>(0.0, u * 0.07);
        let rf = fall_footprint(vec2<f32>(d_u, d_flight) * FALL_ROPES);
        let ropes = fbm_d(rp, 4, rf);
        let pp = vec2<f32>(u, down) * FALL_PACKETS;
        let pf = fall_footprint(vec2<f32>(d_u, d_flight) * FALL_PACKETS);
        let packets = fbm_d(pp + vec2<f32>(17.0, 3.0), 3, pf);
        let cp = vec2<f32>(u, down) * FALL_CLUMPS;
        let cf = fall_footprint(vec2<f32>(d_u, d_flight) * FALL_CLUMPS);
        let clumps = fbm_d(cp + vec2<f32>(23.0, 61.0), 2, cf);
        // The horsetail's fibres: two scales of thin ridges down the sheet, each where its noise
        // crosses zero, faded to their mean where a pixel is as wide as they are.
        let fp1 = vec2<f32>(u * FALL_FIBRES.x, down * FALL_FIBRES.y);
        let fp2 = vec2<f32>(u * FALL_FIBRES.z + 13.0, down * FALL_FIBRES.w + 5.0);
        let ff1 = fall_footprint(vec2<f32>(d_u * FALL_FIBRES.x, d_flight * FALL_FIBRES.y));
        let ff2 = fall_footprint(vec2<f32>(d_u * FALL_FIBRES.z, d_flight * FALL_FIBRES.w));
        let r1 = mix(pow(1.0 - min(abs(noise_d(fp1).x) * 2.4, 1.0), 3.0), 0.28, clamp(ff1 * 1.5 - 0.3, 0.0, 1.0));
        let r2 = mix(pow(1.0 - min(abs(noise_d(fp2).x) * 2.4, 1.0), 3.0), 0.28, clamp(ff2 * 1.5 - 0.3, 0.0, 1.0));
        let fibres = max(r1, r2 * 0.85);
        // Clumps of white water that keep their size as they fall (metres fallen, not seconds),
        // carried down at the water's own speed there by two phases of a flow, each cycling every
        // `FALL_FLOW` seconds and faded out as it starts again.
        var comets = 0.0;
        var cometf = 0.0;
        for (var k = 0; k < 2; k = k + 1) {
            let cycle = scene.wind.z / FALL_FLOW + f32(k) * 0.5 + phase;
            let t = fract(cycle);
            let q = vec2<f32>(u * FALL_COMETS.x + floor(cycle) * 7.31, (metres - speed * t * FALL_FLOW) * FALL_COMETS.y);
            cometf = fall_footprint(vec2<f32>(d_u * FALL_COMETS.x, (d_metres + t * FALL_FLOW * d_speed) * FALL_COMETS.y));
            comets = comets + fbm_d(q + vec2<f32>(f32(k) * 31.0, 0.0), 2, cometf).x * (1.0 - abs(2.0 * t - 1.0));
        }
        let body = ropes.x * 1.0 + packets.x * 0.55 + comets * 0.7 + clumps.x * 0.3;
        let blur = (rf + pf + cf + cometf) * 0.2;
        // Aerated as it falls: the packets first, the whole sheet within a second.
        let white = smoothstep(FALL_GLASSY.x, FALL_GLASSY.y, flight + packets.x * 0.5 + ropes.x * 0.25);
        // Opening between the ropes the further it falls, sooner the thinner it runs; frayed into
        // fibres at its edges, more so lower down.
        let open = smoothstep(0.0, 1.0, fallen) * mix(1.15, 0.45, flow) * smoothstep(FALL_GLASSY.x, FALL_GLASSY.y + 0.6, flight);
        let cover = fall_step(-0.55 + open, 0.06, blur, body);
        let fray = fall_step(0.45 + fallen * 0.3, 0.06, blur, inner + body * 0.6 + (fibres - 0.3) * 0.8 * edge);
        let foot = 1.0 - smoothstep(FALL_FOOT.x, 1.0, fallen) * (1.0 - FALL_FOOT.y);
        // Dense where the ropes run full and its clumps fall, clear between; the fibres drawn
        // through it all, thin where they part.
        let thick = mix(0.12, 1.0, smoothstep(-0.15, 0.4, body)) * mix(0.5, 1.0, fibres);
        // Its very edge never shows as a line: the frayed fibres fade into nothing before it.
        alpha = mix(0.8, thick, white) * cover * fray * foot * smoothstep(0.0, 0.3, inner);
        // Ridged along its ropes: the normal turns with them across the sheet.
        let ridge = (ropes.y * FALL_ROPES.x * 0.3 + packets.y * FALL_PACKETS.x * 0.1) * mix(0.25, 0.6, white)
            + (fibres - 0.3) * 0.25 * white;
        let n = normalize(geometric + side * ridge);
        let heads = smoothstep(0.05, 0.55, packets.x * 0.8 + comets * 0.8 + clumps.x * 0.4);
        let albedo = mix(FALL_WHITE.x, FALL_WHITE.y, heads) * mix(0.72, 1.0, fibres);
        var s = base_surface(vec3<f32>(albedo), n, geometric, 0.6, 1.0);
        let whitewater = fall_white_light(s, in.world, v, shadow);
        // Glassy water: its own dark body and the sky and the key light mirrored off it.
        let n_v = clamp(abs(dot(n, v)), 1e-3, 1.0);
        let fresnel = 0.02 + 0.98 * pow(1.0 - n_v, 5.0);
        let r = reflect(-v, n);
        let l = scene.sun_dir.xyz;
        let h = normalize(l + v);
        let a = 0.012;
        let n_l = clamp(dot(n, l), 0.0, 1.0);
        let glint = d_ggx(clamp(dot(n, h), 0.0, 1.0), a) * v_smith(n_v, n_l, a) * n_l * 0.04;
        let mirrored = env_specular(normalize(vec3<f32>(r.x, abs(r.y) * 0.5 + 0.05, r.z)), 0.05);
        let glassy = in.color * (sh_irradiance(n) + scene.sun_color.rgb * shadow * 0.2) + mirrored * fresnel
            + scene.sun_color.rgb * glint * shadow;
        light = mix(glassy, whitewater, white);
    } else if (layer < 1.5) {
        // Spray standing off the sheet's front: soft, white, drifting down slower than the water.
        let slow = flight * FALL_VEIL.x - scene.wind.z * FALL_VEIL.x * 0.8 + phase;
        let bp = vec2<f32>(across * 0.8, slow * 2.4);
        let bf = fall_footprint(vec2<f32>(d_across * 0.8, d_flight * FALL_VEIL.x * 2.4));
        let blobs = fbm_d(bp + vec2<f32>(5.0, 9.0), 4, bf).x;
        let gather = smoothstep(FALL_VEIL.z, FALL_VEIL.w, fallen) * (0.55 + 0.45 * flow);
        alpha = FALL_VEIL.y * gather * fall_step(0.08, 0.22, bf * 0.3, blobs) * smoothstep(0.0, 1.0, inner + blobs * 0.5 - 0.15)
            * (1.0 - smoothstep(0.92, 1.0, fallen) * 0.5) * smoothstep(0.0, 0.3, inner);
        let s = base_surface(vec3<f32>(0.85), geometric, geometric, 0.8, 1.0);
        light = fall_white_light(s, in.world, v, shadow);
    } else {
        // The wet rock: darkened and glossy, trickles scrolling down it, most near the fall.
        let tp = vec2<f32>(across * 4.0, down * 0.8);
        let tf = fall_footprint(vec2<f32>(d_across * 4.0, d_flight * 0.8));
        let trickle = fall_step(0.35, 0.1, tf * 0.3, fbm_d(tp, 2, tf).x) * 0.6;
        alpha = (0.5 + trickle * 0.35) * smoothstep(0.0, 0.6, inner) * (1.0 - smoothstep(0.92, 1.0, fallen));
        let n_v = clamp(abs(dot(geometric, v)), 1e-3, 1.0);
        let fresnel = 0.04 + 0.96 * pow(1.0 - n_v, 5.0);
        let r = reflect(-v, geometric);
        let s = base_surface(vec3<f32>(0.7), geometric, geometric, 0.6, 1.0);
        light = env_specular(r, 0.2) * fresnel * 0.6 + fall_white_light(s, in.world, v, shadow) * trickle;
    }
    if (alpha < 0.002) {
        discard;
    }
    // Premultiplied: the light it adds, over what shows of what is behind (1 - alpha), and the
    // air in front of it as the water's own does.
    let added = light * alpha;
    let air = apply_fog(vec3<f32>(0.0), in.world);
    let out = apply_fog(added, in.world) - air * (1.0 - alpha);
    return vec4<f32>(encode_hdr(max(out, vec3<f32>(0.0))).rgb, alpha);
}
