// The functions of `short.wgsl` without the built-in ones that GLSL ES 3.00 lacks.
fn ones(w: u32) -> u32 { var n = 0u; for (var i = 0u; i < 32u; i++) { n += (w >> i) & 1u; } return n; }
fn reversed(w: u32) -> u32 {
    var r = 0u;
    for (var i = 0u; i < 32u; i++) { r |= ((w >> i) & 1u) << (31u - i); }
    return r;
}
fn high(w: u32) -> u32 {
    var r = 0xffffffffu;
    for (var i = 0u; i < 32u; i++) { if ((w >> i) & 1u) == 1u { r = i; } }
    return r;
}
fn low(w: u32) -> u32 { for (var i = 0u; i < 32u; i++) { if ((w >> i) & 1u) == 1u { return i; } } return 0xffffffffu; }
fn above(w: u32) -> u32 { let h = high(w); return select(31u - h, 32u, h == 0xffffffffu); }
fn below(w: u32) -> u32 { return min(low(w), 32u); }
fn high_signed(w: i32) -> i32 { return i32(high(u32(select(w, ~w, w < 0)))); }
fn counts(a: f32, b: i32) -> vec4<u32> {
    let w = bitcast<u32>(a);
    return vec4(ones(w), reversed(w), ones(u32(b)), reversed(u32(b)));
}
fn chosen_wholes(i: vec3<i32>, u: vec4<u32>, a: vec2<f32>, c: bool) -> vec4<i32> {
    let y = vec3(select(i.x, -i.x, i.x > 2), select(i.y, -i.y, i.y > 2), select(i.z, -i.z, i.z > 2));
    return vec4(y, i32(select(u.z, u.w, u.z > u.x))) + select(1, 5, a.x > a.y && a.y > a.x && c);
}
fn ends(a: f32, n: u32) -> vec4<u32> {
    let w = (bitcast<u32>(a) >> n) & 0xfffffff0u;
    return vec4(above(w), below(w), high(w), low(w));
}
fn signed_ends(a: f32, n: u32) -> vec4<i32> {
    let w = bitcast<i32>(a) >> (n * 2u);
    let u = u32(w);
    return vec4(i32(above(u)), i32(below(u)), high_signed(w), i32(low(u)));
}
fn many_ends(a: vec2<f32>, n: u32) -> vec4<i32> {
    let x = bitcast<i32>(a.x) >> (n * 2u);
    let y = bitcast<i32>(a.y) >> (n * 2u);
    let signs = vec2(high_signed(x) + i32(ones(u32(x))), high_signed(y) + i32(ones(u32(y))));
    return vec4(signs, i32(above(u32(x))), i32(above(u32(y))));
}
fn nothing() -> vec4<u32> { return vec4(32u, 32u, 0xffffffffu, 0xffffffffu); }
fn mask(offset: u32, width: u32) -> u32 {
    var m = 0u;
    for (var i = 0u; i < width; i++) { if offset + i < 32u { m |= 1u << (offset + i); } }
    return m;
}
fn parts(a: f32, from_bit: u32, width: u32) -> vec4<i32> {
    let u = bitcast<u32>(a);
    let o = min(from_bit * 3u, 32u);
    let c = min(width, 32u - o);
    var plain = 0u;
    if c > 0u { plain = (u & mask(o, c)) >> o; }
    var signed_part = i32(plain);
    if c > 0u && ((plain >> (c - 1u)) & 1u) == 1u { signed_part -= i32(1u << c); }
    var first = u;
    if c > 0u { first = (u & ~mask(o, c)) | ((0x5a5au << o) & mask(o, c)); }
    let d = min(width * 3u, 32u - from_bit);
    let second = (u & ~mask(from_bit, d)) | ((0xffffu << from_bit) & mask(from_bit, d));
    return vec4(signed_part, i32(plain), i32(first), i32(second));
}
fn power(i: i32) -> f32 {
    var p = 1.0;
    for (var k = 0; k < abs(i); k++) { p *= 2.0; }
    return select(p, 1.0 / p, i < 0);
}
fn scaled(a: vec2<f32>, i: vec2<i32>) -> vec3<f32> {
    return vec3(a.x * power(i.x * 9), a.y * power(i.y * 9), a.x * power(i.y));
}
fn byte(x: f32) -> u32 { return u32(floor(0.5 + 255.0 * clamp(x, 0.0, 1.0))); }
fn signed_byte(x: f32) -> u32 { return u32(i32(floor(0.5 + 127.0 * clamp(x, -1.0, 1.0)))) & 255u; }
fn bytes(a: vec4<f32>) -> vec2<u32> {
    return vec2(byte(a.x) | (byte(a.y) << 8u) | (byte(a.z) << 16u) | (byte(a.w) << 24u),
        signed_byte(a.x) | (signed_byte(a.y) << 8u) | (signed_byte(a.z) << 16u) | (signed_byte(a.w) << 24u));
}
fn wide(w: u32, i: u32) -> f32 { return f32(i32(w << (24u - i * 8u)) >> 24u); }
fn unbytes(a: f32) -> mat2x4<f32> {
    let w = bitcast<u32>(a);
    let u = vec4(f32(w & 255u), f32((w >> 8u) & 255u), f32((w >> 16u) & 255u), f32(w >> 24u));
    return mat2x4(u / 255.0, max(vec4(wide(w, 0u), wide(w, 1u), wide(w, 2u), wide(w, 3u)) / 127.0, vec4(-1.0)));
}
