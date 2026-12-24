//! Static meshes' packed vertices.
use super::*;

pub fn vertices(count: usize) -> Vec<MeshVertex> {
    let mut r = Lcg(7);
    (0..count)
        .map(|_| MeshVertex {
            params: [r.signed() * 4.0, r.unit(), r.unit()],
            occlusion: r.unit(),
            sway: r.unit() * 1.5,
            ..MeshVertex::new(
                [r.signed() * 50.0, r.signed() * 5.0, r.signed() * 50.0],
                [r.signed(), r.signed(), r.signed()],
                [r.unit() * 1.1, r.unit(), r.unit()],
            )
        })
        .collect()
}

pub fn run() {
    let list = vertices(5000);
    let mut h = H::new();
    for v in &list {
        h.bytes(bytemuck::bytes_of(&crate::packed::vertex(v)));
    }
    h.done("vertex");
    let (textured, decode) = crate::packed::textured(&list);
    let mut h = H::new();
    h.bytes(bytemuck::cast_slice(&textured));
    h.bytes(bytemuck::bytes_of(&decode));
    h.done("textured");
    let mut out = Vec::new();
    crate::packed::merged_vertices(&list, &mut out);
    let mut h = H::new();
    h.bytes(&out);
    h.done("merged");
    let mut streams: [Vec<u8>; 4] = Default::default();
    crate::packed::plain_streams(&list, &mut streams);
    let mut h = H::new();
    for s in &streams {
        h.bytes(s);
    }
    h.done("streams");
    let mut h = H::new();
    let mut r = Lcg(9);
    for v in &list {
        let built = BuiltVertex {
            position: v.position,
            normal: v.normal,
            color: v.color,
            u: r.signed() * 20.0,
            rise: r.unit() * 6.0,
            height: r.unit() * 6.0,
            ends: std::array::from_fn(|_| r.unit() * 3.0),
            unit: r.unit(),
            emissive: r.unit(),
            ground: r.signed(),
            dressing: r.next(),
            seed: r.next(),
            light: r.next(),
        };
        h.bytes(bytemuck::bytes_of(&crate::packed::built(&built)));
    }
    h.done("built");
    let mut h = H::new();
    for i in 0..200_000u32 {
        h.bytes(&crate::packed::half(f32::from_bits(i.wrapping_mul(21_477))).to_le_bytes());
    }
    h.done("half");
}
