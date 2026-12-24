// What GLSL ES 3.00 has no function for, called; `long.wgsl` has the same functions, spelled out.
fn counts(a: f32, b: i32) -> vec4<u32> {
    let w = bitcast<u32>(a);
    return vec4(countOneBits(w), reverseBits(w), u32(countOneBits(b)), u32(reverseBits(b)));
}
fn chosen_wholes(i: vec3<i32>, u: vec4<u32>, a: vec2<f32>, c: bool) -> vec4<i32> {
    let w = select(vec2(false), vec2(true, c), a > a.yx);
    return vec4(select(i, -i, i > vec3(2)), i32(select(u, u.yxwz, u > u.zwxy).z)) + select(1, 5, all(w));
}
fn ends(a: f32, n: u32) -> vec4<u32> {
    let w = (bitcast<u32>(a) >> n) & 0xfffffff0u;
    return vec4(countLeadingZeros(w), countTrailingZeros(w), firstLeadingBit(w), firstTrailingBit(w));
}
fn signed_ends(a: f32, n: u32) -> vec4<i32> {
    let w = bitcast<i32>(a) >> (n * 2u);
    return vec4(countLeadingZeros(w), countTrailingZeros(w), firstLeadingBit(w), firstTrailingBit(w));
}
fn many_ends(a: vec2<f32>, n: u32) -> vec4<i32> {
    let w = bitcast<vec2<i32>>(a) >> vec2(n * 2u);
    return vec4(firstLeadingBit(w), countLeadingZeros(w)) + vec4(vec2<i32>(countOneBits(bitcast<vec2<u32>>(w))), 0, 0);
}
fn nothing() -> vec4<u32> {
    let x = zero();
    return vec4(countLeadingZeros(x), countTrailingZeros(x), firstLeadingBit(x), firstTrailingBit(x));
}
fn parts(a: f32, from_bit: u32, width: u32) -> vec4<i32> {
    let w = bitcast<i32>(a);
    let u = bitcast<u32>(a);
    return vec4(extractBits(w, from_bit * 3u, width), i32(extractBits(u, from_bit * 3u, width)),
        insertBits(w, 0x5a5a, from_bit * 3u, width), i32(insertBits(u, 0xffffu, from_bit, width * 3u)));
}
fn scaled(a: vec2<f32>, i: vec2<i32>) -> vec3<f32> { return vec3(ldexp(a, i * 9), ldexp(a.x, i.y)); }
fn bytes(a: vec4<f32>) -> vec2<u32> { return vec2(pack4x8unorm(a), pack4x8snorm(a)); }
fn unbytes(a: f32) -> mat2x4<f32> { let w = bitcast<u32>(a); return mat2x4(unpack4x8unorm(w), unpack4x8snorm(w)); }
fn zero() -> u32 { return 0u; }
