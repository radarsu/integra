// The lens at `Fallback` (WebGL2: no compute, no storage): the grade's own exposure, unmetered,
// and the look evaluated per pixel.

fn exposure_correction() -> f32 {
    return 1.0;
}

fn local_exposure(light: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    return light;
}

fn look(sigmoid: vec3<f32>) -> vec3<f32> {
    return agx_look(sigmoid, post.grade.y);
}
