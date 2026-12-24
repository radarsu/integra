// WGSL the engine's shaders do not all use, in functions both translators can write for WebGL2.
const TURN = 6.2831853;
const GRID = array<vec2<f32>, 4>(vec2(0.0), vec2(1.0, 0.5), vec2(-2.0, 1e-3), vec2(TURN));
const STEPS = array(1i, -2i, 30i, 4i, 5i);
struct Leaf { at: vec3<f32>, kind: u32 }
struct Tree { leaves: array<Leaf, 3>, spin: mat2x2<f32>, tall: bool }
var<private> count: i32 = 7;
var<private> kept: array<f32, 4>;

fn floats(a: f32, b: f32, c: f32) -> mat4x4<f32> {
    return mat4x4(
        vec4(a + b * c, (a + b) * c, a - (b - c), a - b - c),
        vec4(-a * -b, -(a + b), - -c, a / (b * b + 1.0) / 2.0),
        vec4(a % 1.5, (a * 3.0) % -0.7, -a % (b * b + 0.1), fract(a) + floor(b) + ceil(c)),
        vec4(trunc(a), round(b * 2.0), sign(c), saturate(a)),
    );
}
fn curves(a: f32, b: f32) -> mat4x4<f32> {
    let s = abs(a) + 0.1;
    return mat4x4(
        vec4(sin(a), cos(a), tan(a), asin(fract(a))),
        vec4(acos(fract(b)), atan(a), atan2(a, b + 3.0), sinh(fract(a))),
        vec4(cosh(fract(a)), tanh(a), asinh(a), acosh(s + 1.0)),
        vec4(atanh(fract(a) * 0.9), exp(fract(b)), log(s), pow(s, b)),
    );
}
fn more(a: vec3<f32>, b: vec3<f32>, t: f32) -> mat4x4<f32> {
    let n = normalize(a + vec3(0.01));
    return mat4x4(
        vec4(cross(a, b), dot(a, b)),
        vec4(reflect(a, n), length(b)),
        vec4(refract(n, normalize(b + 0.02), 0.7), distance(a, b)),
        vec4(faceForward(a, b, n), fma(a.x, b.y, t) + exp2(fract(t)) + log2(abs(t) + 1.0) + inverseSqrt(abs(t) + 1.0)),
    );
}
fn blends(a: vec4<f32>, b: vec4<f32>, t: f32) -> mat4x4<f32> {
    let held = clamp(a, min(b, b.yxwz), max(b, b.yxwz));
    return mat4x4(mix(a, b, t), mix(a, b, b), smoothstep(a, a + 1.0, b), held + step(a, b));
}
fn angles(a: f32) -> vec4<f32> { return vec4(degrees(a), radians(a), sqrt(abs(a)), abs(-a)); }
fn signed(a: i32, b: i32) -> vec4<i32> { return vec4(a / (b * 2 + 1), a % (b * 2 + 1), -a - -b, a * b - (a - b)); }
fn mixed_bits(a: f32, n: u32) -> vec4<u32> {
    let w = bitcast<u32>(a);
    return vec4((w << n) | (w >> (31u - n)), (w & 0xff00u) ^ (w << 3u), ~w, (w ^ (w >> 7u)) * 0x9E3779B9u);
}
fn signed_bits(a: f32, n: u32) -> vec4<i32> {
    let w = bitcast<i32>(a);
    return vec4(w >> n, w << n, ~w & 0xffff, abs(w >> 4u) | sign(w));
}
fn orders(a: vec3<f32>, b: vec3<f32>) -> vec4<bool> {
    let less = a < b;
    let far = a >= b.zyx;
    return vec4(all(less), any(far), all(less == far) || !less.x, any(less & far) != (less | far).y);
}
fn chosen(a: vec3<f32>, b: vec3<f32>, u: vec2<u32>, c: bool) -> vec4<f32> {
    return vec4(select(a, b, a < b), f32(select(u, u.yx, c).x) + select(0.5, 0.25, a.x > 0.0));
}
fn whole_choices(a: vec3<i32>, b: vec3<i32>, u: vec2<u32>) -> vec4<i32> {
    return vec4(clamp(a, b, b + 2), i32(dot(u, u.yx + 1u))) + vec4(min(a, b), dot(a, b)) + vec4(max(a, b), abs(a.x));
}
fn dots(a: vec4<i32>, b: vec4<i32>, u: vec3<u32>) -> vec4<i32> {
    return vec4(dot(a, b), dot(a.xy, b.zw), i32(dot(u, u)), dot(a.xyz, b.yzw));
}
fn unsigned(u: u32, v: u32) -> vec4<u32> { return vec4(u / (v + 1u), u % (v + 1u), u - v, u * v + 3u); }
fn conversions(a: f32, i: i32, u: u32, b: bool) -> mat4x4<f32> {
    return mat4x4(
        vec4(f32(i), f32(u), f32(b), f32(i32(a))),
        vec4(f32(u32(abs(a))), f32(bool(i)), f32(bool(a)), f32(u32(i + 5))),
        vec4<f32>(vec4<i32>(vec4(a, a * 2.0, a * 3.0, -a))),
        vec4<f32>(vec4<u32>(vec4(b, !b, true, false))),
    );
}
fn packs(a: vec2<f32>) -> vec4<u32> {
    return vec4(pack2x16snorm(a), pack2x16unorm(a), pack2x16float(a), 0u);
}
fn unpacks(a: f32, b: f32) -> vec4<f32> {
    let w = bitcast<u32>(a) ^ (bitcast<u32>(b) >> 5u);
    return vec4(unpack2x16snorm(w), unpack2x16unorm(w));
}
fn halves(a: vec2<f32>) -> vec2<f32> { return unpack2x16float(pack2x16float(a)); }
fn squares(m: mat3x3<f32>, n: mat3x3<f32>, v: vec3<f32>) -> mat3x3<f32> {
    let p = m * transpose(n) - n * 0.5;
    return mat3x3(p * v, v * p, p[1] + (2.0 * m)[2]) + m;
}
fn oblongs(m: mat3x2<f32>, n: mat2x4<f32>, v: vec2<f32>) -> mat3x4<f32> { return n * m + mat3x4(n * v, n[0], v.xyxy); }
fn turned(m: mat4x3<f32>) -> mat3x4<f32> { return transpose(m); }
fn sizes(a: mat2x2<f32>, b: mat3x3<f32>, c: mat4x4<f32>) -> vec3<f32> {
    return vec3(determinant(a), determinant(b), determinant(c));
}
fn picks(i: u32, j: i32, v: vec4<f32>) -> vec4<f32> {
    var w = v;
    w[i % 4u] += 1.0;
    w[(i + 1u) % 4u] = v[(j + 4) % 4];
    let g = GRID[i % 4u];
    return vec4(w[i % 3u], g.y, GRID[2].x, f32(STEPS[(j + 5) % 5])) + w.wzyx;
}
fn columns(i: u32, m: mat4x4<f32>) -> mat4x4<f32> {
    var n = m;
    n[i % 4u] = n[(i + 1u) % 4u] * 2.0;
    n[1][i % 4u] = 9.0;
    n[2].y = 1.0;
    return n;
}
fn structures(t: Tree, i: u32) -> Leaf {
    var u = t;
    u.leaves[i % 3u].at.y = 4.0;
    u.leaves[(i + 1u) % 3u] = Leaf(vec3(1.0, 2.0, 3.0), i);
    u.spin[1].x *= 2.0;
    let last = u.leaves[(i + 2u) % 3u];
    if u.tall && last.kind > 3u { return u.leaves[i % 3u]; }
    return Leaf(last.at + vec3(u.spin * vec2(1.0, 2.0), 0.0), u.leaves[1].kind + 1u);
}
fn same_trees(a: f32, k: u32) -> bool {
    var list = array<Leaf, 2>(Leaf(vec3(a), k), Leaf());
    let copy = list;
    list[1].kind = k;
    return copy[1].kind == list[1].kind && copy[0].at.x == a;
}
fn bump(p: ptr<function, f32>, by: f32) -> f32 { *p += by; return *p * 2.0; }
fn next() -> i32 { count += 3; return count; }
fn swap(p: ptr<function, vec2<f32>>) { let x = (*p).x; (*p).x = (*p).y; (*p).y = x; }
fn keep(i: u32, x: f32) -> f32 { kept[i % 4u] += x; return kept[(i + 1u) % 4u]; }
fn pointed(a: f32, b: f32) -> vec4<f32> {
    var x = a;
    var v = vec2(a, b);
    let p = &x;
    let r = x + bump(&x, b) * x - bump(p, x);
    swap(&v);
    *p = -*p;
    return vec4(r, x, v);
}
fn effects(a: i32, i: u32) -> vec4<f32> {
    let first = next() * 2 - next();
    var t = array<i32, 3>(1, 2, 3);
    t[u32(next()) % 3u] += next();
    let both = (a > 2 && next() > 14) || next() < 40;
    let k = keep(i, 1.5) + keep(i + 1u, 2.5) + keep(i + 2u, 3.5);
    return vec4(f32(first), f32(t[0] * 100 + t[1] * 10 + t[2]), select(k, -k, both), f32(count));
}
fn turns(n: i32, a: f32) -> vec4<f32> {
    var s = vec4(0.0);
    for (var i = 0; i < n; i++) {
        if i == 3 { continue; }
        s.x += a;
        for (var j = i; j > 0; j -= 2) { s.y += 1.0; if j == 5 { break; } }
    }
    var k = 0u;
    loop {
        if k > 20u { break; }
        if k % 3u == 1u { k += 2u; continue; }
        s.z += f32(k);
        continuing { k += 1u; s.w -= 0.5; }
    }
    loop {
        k -= 1u;
        if k == 9u { s.w += 100.0; }
        continuing { s.x += 0.25; break if k < 5u; }
    }
    while s.x > 1.0 { s.x *= 0.5; }
    return s;
}
fn switched(i: i32, u: u32) -> vec2<i32> {
    var r = 0;
    switch i {
        case -1: { r = 1; }
        case 0, 1, 2: { r = 2; if u > 5u { break; } r = 3; }
        case default, 7: { r = 4; }
        case 8: { return vec2(80, r); }
    }
    for (var k = 0; k < 6; k++) {
        switch u + u32(k) { case 4u: { continue; } case 6u, 9u: { r += 100; } default: { r += 1; } }
        r += 10;
    }
    return vec2(r, i);
}
fn shadowed(a: f32) -> f32 {
    let x = a;
    var out = 0.0;
    { let x = x * 2.0; out += x; { let x = x + 1.0; out += x; } }
    if a > 0.0 { let x = -a; out += x; } else if a < -1.0 { let x = 10.0; out += x; }
    return out + x;
}
fn zeroes(i: u32) -> vec4<f32> {
    var m: mat2x3<f32>;
    var t: array<vec2<i32>, 3>;
    var l: Leaf;
    return vec4(m[i % 2u].y, f32(t[i % 3u].x), l.at.z, f32(l.kind)) + vec4<f32>();
}
fn assigned(a: vec4<i32>, u: u32) -> vec4<i32> {
    var v = a;
    v.x += 5; v.y -= 1; v.z *= -3; v.w /= 2;
    v.x %= 4; v.y &= 0xff; v.z |= 1; v.w ^= 21;
    v.y <<= u % 5u; v.z >>= 1u; v.w++; v.x--;
    v = v * 2;
    v += vec4(1);
    return v;
}
fn precedence(a: i32, b: i32, u: u32) -> vec4<i32> {
    let shifted = (a << 2u) >> (u % 8u);
    return vec4((a + b) * (a - b), a - (b - 3) - (a + 1), (a | b) & (a ^ 7), (a * b) % 5 * 3 / 2 - shifted);
}
fn logic(a: bool, b: bool, c: bool) -> vec4<bool> {
    return vec4((a || b) && c, a && (b || !c), !(a && b) == c, (a != b) | (b & c));
}
