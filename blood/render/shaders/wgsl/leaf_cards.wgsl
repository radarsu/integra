// Leaf cards (foliage's `Shading.Foliage` cards): what each kind shows, broad leaves, needles
// and a blade, as a shape's coverage, shading and tone at a point of the card. A card shows one
// of LEAF_VARIANTS shapes of its kind (blades have one shape), picked by the whole-number offset
// its coordinates carry: few enough to bake each shape once with its mipmaps (base/baked.blood), so
// the passes that need no more than a card's outline (shadows, the prepass) read it from the
// bake, while the scene's draws trace it exactly. In the static mesh module and the bake's.

// The shapes of each kind (base/baked.blood `LEAF_VARIANTS`).
const LEAF_VARIANTS: i32 = 16;

// The brightest shading a shape has: what the bake's shading is a share of.
const LEAF_SHADE_MOST: f32 = 1.25;

// The bake's layer of a card's shape: broad leaves' variants, needles', then the blade.
fn card_layer(params: vec3<f32>) -> i32 {
    if (params.z > 1.5) {
        return 2 * LEAF_VARIANTS;
    }
    return select(0, LEAF_VARIANTS, params.z > 0.5) + card_variant(params.xy);
}

// Which of its kind's shapes a card shows, from the whole-number offset of its coordinates.
fn card_variant(xy: vec2<f32>) -> i32 {
    return min(i32(hash2(vec2<i32>(floor(xy)) + vec2<i32>(0, 7919)) * f32(LEAF_VARIANTS)), LEAF_VARIANTS - 1);
}

// What the shape of bake layer `layer` shows at `uv` (0..1 over the card), `blur` the pixel's
// size on the card: x coverage 0..1, y shading, z a random per leaf.
fn card_shape(layer: i32, uv: vec2<f32>, blur: f32) -> vec3<f32> {
    if (layer >= 2 * LEAF_VARIANTS) {
        return blade(uv, 0, blur);
    }
    let variant = layer % LEAF_VARIANTS;
    if (layer >= LEAF_VARIANTS) {
        return needles(uv, variant, blur);
    }
    return broad_leaves(uv, variant, blur);
}

// Coverage of a shape whose signed distance (negative inside) is `d`, over a pixel of size `px`
// (both in card units): a one-pixel ramp, so edges stay crisp at any distance.
fn cover(d: f32, px: f32) -> f32 {
    return clamp(0.5 - d / max(px, 1e-4), 0.0, 1.0);
}

// What a leaf card shows at `uv`: x coverage 0..1, y shading (midribs, overlaps), z a random
// per leaf (colour variation). `seed` varies the card; `blur` is the pixel's size on the card.
// Far away, where single leaves are smaller than a pixel, the card fills in to the outline of the
// whole cluster, so distant crowns stay as full as near ones without blurring into halos.
fn broad_leaves(uv: vec2<f32>, seed: i32, blur: f32) -> vec3<f32> {
    var coverage = 0.0;
    var shade = 1.0;
    var tone = 0.0;
    // Past a few pixels per leaf, leaves swell to close the gaps between them.
    let grow = clamp((blur - 0.012) * 1.2, 0.0, 0.3);
    let count = 7 + i32(hash2(vec2<i32>(seed, 77)) * 3.0);
    // The twig the leaves grow on, curving a little.
    let bend = (hash2(vec2<i32>(seed, 78)) - 0.5) * 0.12;
    for (var i = 0; i < count; i = i + 1) {
        let h1 = hash2(vec2<i32>(seed, i));
        let h2 = hash2(vec2<i32>(seed + 101, i));
        let h3 = hash2(vec2<i32>(seed + 211, i));
        let last = i == count - 1;
        let side = select(-1.0, 1.0, (i & 1) == 0);
        let rank = (f32(i) + 0.3 + 0.4 * h1) / f32(count);
        let y0 = select(0.08 + 0.7 * rank, 0.74, last);
        let at = vec2<f32>(0.5 + bend * y0 * y0, y0);
        // Leaves fan out from the twig, the last one carries on from its tip.
        let angle = select(side * (0.5 + 0.75 * h2), (h2 - 0.5) * 0.35, last);
        let dir = vec2<f32>(sin(angle), cos(angle));
        let local = uv - at;
        let x = dot(local, dir);
        let y = dot(local, vec2<f32>(dir.y, -dir.x));
        let len = select(0.2 + 0.12 * h3, 0.24, last) * (1.0 - 0.25 * rank * select(1.0, 0.0, last));
        let stalk = 0.035;
        let t = clamp((x - stalk) / len, 0.0, 1.0);
        // An ovate blade with a drawn-out tip: widest a third of the way along.
        let width = len * (0.3 + 0.12 * h1);
        // (At the tip, t = 1, the sine of PI rounded to f32 is a hair below zero, whose power is NaN.)
        let profile = pow(max(sin(PI * pow(t, 0.75)), 0.0), 0.8);
        let half_width = width * profile + grow;
        let d = max(abs(y) - half_width, max(stalk - x - grow, x - stalk - len - grow * 0.5));
        let c = cover(d, blur);
        // The leaf stalk joining it to the twig.
        let petiole = cover(max(abs(y) - 0.006, max(-x, x - stalk - 0.01)), blur) * (1.0 - c);
        if (c > 0.02) {
            // Later leaves lie over earlier ones: darker along the midrib and towards the base,
            // each leaf turned to the light its own way.
            let rib = 1.0 - smoothstep(0.0, 0.01 + blur, abs(y));
            let own = (0.78 + 0.34 * h2) * (1.0 - 0.18 * rib) * (0.86 + 0.14 * t);
            shade = mix(shade, own, c);
            tone = mix(tone, h3, c);
        }
        coverage = max(coverage, max(c, petiole * 0.9));
    }
    // The twig itself.
    let twig = cover(abs(uv.x - 0.5 - bend * uv.y * uv.y) - 0.007, blur) * step(uv.y, 0.78) * step(0.0, uv.y);
    if (twig > coverage) {
        shade = mix(shade, 0.45, twig);
    }
    coverage = max(coverage, twig);
    return vec3<f32>(coverage, shade, tone);
}

// A spray of needles (fir, spruce, pine): a twig up the middle, side shoots angled towards the
// tip, every one of them bristling with needles that lean forwards. Far away it fills in to the
// spray's feathery outline.
fn needles(uv: vec2<f32>, seed: i32, blur: f32) -> vec3<f32> {
    let p = vec2<f32>(uv.x - 0.5, uv.y);
    // The nearest shoot: its distance along, out from it, and how far its needles reach.
    var best = 1e3;
    var along = 0.0;
    var out = 0.0;
    var reach = 0.1;
    var tone = 0.0;
    var shoot_t = 0.0;
    // The main twig first, then side shoots in pairs.
    for (var i = -1; i < 8; i = i + 1) {
        var origin = vec2<f32>(0.0, 0.0);
        var dir = vec2<f32>(0.0, 1.0);
        var len = 0.94;
        var r = 0.085;
        var h = hash2(vec2<i32>(seed, 50));
        if (i >= 0) {
            h = hash2(vec2<i32>(seed, i));
            let pair = f32(i / 2);
            let side = select(-1.0, 1.0, (i & 1) == 0);
            let angle = 0.72 + 0.28 * h;
            dir = vec2<f32>(side * sin(angle), cos(angle));
            origin = vec2<f32>(0.0, 0.06 + 0.17 * pair + 0.05 * h);
            r = 0.07 - 0.008 * pair;
            // Shorter towards the tip, and never past the card's edge.
            len = min((0.46 - 0.07 * pair) * (0.75 + 0.35 * hash2(vec2<i32>(seed + 17, i))), (0.47 - r) / sin(angle));
        }
        let local = p - origin;
        let t = clamp(dot(local, dir), 0.0, len);
        let s = length(local - dir * t);
        // Needles shorten towards a shoot's tip.
        let here = r * (1.0 - 0.45 * t / len);
        let d = s - here;
        if (d < best) {
            best = d;
            along = dot(local, dir);
            out = dot(local, vec2<f32>(dir.y, -dir.x));
            reach = here;
            tone = h;
            shoot_t = t / len;
        }
    }
    let envelope = cover(best, blur);
    // Far away the spray's outline swells by about a pixel, so a crown of cards a few pixels
    // across stays solid instead of fading to a haze.
    let solid = cover(best - max(blur - 0.15, 0.0) * 0.8, blur);
    // Needles: thin lines leaning towards the tip, alternating sides.
    let spacing = 0.016;
    let lean = 0.9;
    let u = along - abs(out) * lean + select(0.0, spacing * 0.5, out > 0.0);
    let phase = fract(u / spacing) - 0.5;
    let needle = cover(abs(phase) * spacing * 0.75 - 0.0045, blur);
    let detail = needle * envelope;
    // From about a needle per pixel on, the needles merge into the spray.
    let merge = smoothstep(0.15, 0.6, blur / spacing);
    let shoot = cover(abs(out) - 0.005, blur) * step(along, reach * 4.0 + 1.0) * envelope;
    let coverage = max(mix(detail, solid, merge), shoot);
    // Darker in towards the shoot and in the middle of the spray, lighter needle tips.
    let depth = clamp(abs(out) / max(reach, 1e-3), 0.0, 1.0);
    // Merged, the gaps between needles darken the spray as a whole.
    let shade = (0.62 + 0.38 * mix(depth, 0.45, merge)) * (0.85 + 0.15 * shoot_t) * mix(1.0, 0.8, shoot) * (1.0 - 0.15 * merge);
    return vec3<f32>(coverage, shade, tone);
}

// One blade (a reed, a leaf of grass) filling the card: widest low down, tapering to a point,
// a darker crease along the middle. Blades are thin: far away they keep about a pixel's width.
fn blade(uv: vec2<f32>, seed: i32, blur: f32) -> vec3<f32> {
    let x = abs(uv.x - 0.5) * 2.0;
    let half_width = (1.0 - pow(uv.y, 3.0)) * (0.8 + 0.2 * (1.0 - uv.y));
    let coverage = cover(x - half_width, blur * 2.0) * step(uv.y, 1.0);
    let shade = 0.78 + 0.22 * smoothstep(0.0, 0.7, x) + 0.12 * uv.y;
    // Narrower than a pixel: the whole (thin) card stands for the blade.
    let thin = select(0.0, 0.7, half_width > 0.08 && blur > 0.4);
    return vec3<f32>(max(coverage, thin), shade, hash2(vec2<i32>(seed, 7)));
}
