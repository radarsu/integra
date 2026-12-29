// The irradiance probes at `Fallback`: none (light/probes.blood), so surfaces keep their own occlusion.
// Follows common.wgsl.

fn probe_cover(world: vec3<f32>, n: vec3<f32>) -> f32 {
    return 0.0;
}

fn probe_at(world: vec3<f32>, n: vec3<f32>) -> ProbeLight {
    var p: ProbeLight;
    return p;
}
