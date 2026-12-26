// A surface's shadows as a disc of light casts them (`Settings::soft_shadows`, `High`): sharp where
// a post meets the ground, widening with the distance to what is in the way (Fernando's
// percentage-closer soft shadows). A few texels round the point say how far its casters are, then
// a disc as wide as the sun's own blur at that distance is compared, each tap against the plane
// the surface lies in, so a wide disc neither shades a slope with itself nor lifts a shadow off its
// foot. Where the sun's blur is finer than the map's texels show, the tent every other lookup takes
// (`tent_shadow`) is as soft and fades an edge more evenly.

const BLOCKER_TAPS: i32 = 8;
const SOFT_TAPS: i32 = 14;
// What the disc is wider than, in texels of the cascade's map (the tent blurs as far), and at most.
const SOFT_LEAST: f32 = 1.9;
const SOFT_MOST: f32 = 14.0;
// The furthest casters are looked for, metres towards the sun: a wider search only blurs what the
// map cannot resolve.
const SOFT_SEARCH: f32 = 14.0;

// Tap `i` of `count` spread evenly over a unit disc (Vogel's spiral), turned by `turn`.
fn disc_tap(i: i32, count: i32, turn: f32) -> vec2<f32> {
    let r = sqrt((f32(i) + 0.5) / f32(count));
    let a = f32(i) * 2.39996323 + turn;
    return vec2<f32>(cos(a), sin(a)) * r;
}

fn surface_shadow(c: i32, base: vec2<f32>, depth: f32, n: vec3<f32>) -> f32 {
    // The disc's radius for a metre between the caster and the surface.
    let widen = scene.detail.x / scene.texel[c];
    if (SOFT_SEARCH * widen <= SOFT_LEAST) {
        return tent_shadow(base, depth);
    }
    let texel = scene.shadow.x;
    let m = scene.cascades[c];
    let across = vec3<f32>(m[0][0], m[1][0], m[2][0]);
    let up = vec3<f32>(m[0][1], m[1][1], m[2][1]);
    let away = vec3<f32>(m[0][2], m[1][2], m[2][2]);
    // The map's depth for a metre towards the sun, and for a texel across the plane of the
    // surface (at most a steep slope's: a grazing one would lean the disc off everything).
    let metre = max(length(away), 1e-6);
    let lean = dot(n, away) / metre;
    let lie = vec2<f32>(dot(n, across) / max(length(across), 1e-6), -dot(n, up) / max(length(up), 1e-6));
    let slope = clamp(-lie / select(min(lean, -0.15), max(lean, 0.15), lean > 0.0), vec2<f32>(-2.5), vec2<f32>(2.5))
        * scene.texel[c] * metre;
    // Under temporal anti-aliasing the disc turns from texel to texel and frame to frame.
    var turn = 0.0;
    if (scene.detail.w > 0.0) {
        let at = floor(base / texel * 2.0) + scene.detail.w * vec2<f32>(47.0, 17.0);
        turn = 6.2831853 * fract(52.9829189 * fract(dot(at, vec2<f32>(0.06711056, 0.00583715))));
    }
    let search = min(SOFT_SEARCH * widen, SOFT_MOST);
    let size = vec2<f32>(textureDimensions(shadow_map));
    var blocked = 0.0;
    var found = 0.0;
    for (var i = 0; i < BLOCKER_TAPS; i = i + 1) {
        let o = disc_tap(i, BLOCKER_TAPS, turn) * search;
        let seen = textureLoad(shadow_map, vec2<i32>((base + o * texel) * size), 0);
        let own = depth + dot(slope, o);
        if (seen < own - 0.02 * metre) {
            blocked = blocked + (own - seen);
            found = found + 1.0;
        }
    }
    // (Nothing found: not near the edge of anything, but for a caster thinner than the taps lie apart.)
    let radius = min(blocked / max(found, 1.0) / metre * widen, SOFT_MOST);
    if (radius <= SOFT_LEAST) {
        return tent_shadow(base, depth);
    }
    var sum = 0.0;
    for (var i = 0; i < SOFT_TAPS; i = i + 1) {
        let o = disc_tap(i, SOFT_TAPS, turn) * radius;
        let at = base + o * texel;
        sum = sum + textureSampleCompareLevel(shadow_map, shadow_sampler, at, depth + dot(slope, o));
    }
    return sum / f32(SOFT_TAPS);
}
