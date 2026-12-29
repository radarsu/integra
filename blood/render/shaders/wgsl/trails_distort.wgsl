// A trail bending what is behind it (data/trails.blood `TrailSpec.distortion`,
// effects/soft_targets.blood): air pressed out of the blade's way, thickest along the middle of its
// body and running out to nothing on every side, whose slopes push the eye's ray. After trails.wgsl,
// vfx_distort.wgsl and the scene depth's reader.

// The steepest it is taken to be, a rise a metre: a body seen along its plane is squeezed into a
// few pixels, and would throw what is behind it across the picture.
const TRAIL_STEEPEST: f32 = 1.0;

@fragment
fn fs_distort_trail(in: TrailOut) -> @location(0) vec4<f32> {
    let look = trail_looks.looks[in.which.x];
    let across = trail_across(in.sheet.x, in.sheet.w);
    // The lens (4a(1 - a))², and its slope by how the place across it changes from pixel to pixel:
    // a slope taken from the heights of neighbouring pixels would step every second one.
    let lens = 4.0 * across * (1.0 - across);
    let rise = 2.0 * lens * 4.0 * (1.0 - 2.0 * across);
    let shown = smoothstep(0.0, 0.25, in.sheet.w) * (1.0 - in.sheet.w) * clamp(in.show.x, 0.0, 1.0);
    let slope = vec2<f32>(dpdx(in.sheet.x), dpdy(in.sheet.x)) * (rise * shown);
    // Pixels a metre there, as `vfx_push` takes it.
    let ppm = view.viewport.y / (2.0 * view.viewport.w * max(in.show.y, 0.05));
    let held = slope / (1.0 + length(slope) * ppm / TRAIL_STEEPEST);
    return vfx_push(in.clip, held, look.more.x, in.show.y, vfx_distort_fade(in.clip.xy, in.show.y, 0.3), false);
}
