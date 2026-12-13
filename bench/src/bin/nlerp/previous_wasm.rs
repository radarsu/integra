// The previous production portable kernel (what WASM ran before the split lerp): lerp as
// a + (±b − a)·t, pairwise sums, the guard before the division. Frozen as the baseline.
use integra_model::Quat;

#[inline(always)]
fn normalizable(square: u32) -> bool {
    const LOW: u32 = 0x2b8c_bcce;
    square.wrapping_sub(LOW) < f32::INFINITY.to_bits() - LOW
}

#[inline]
pub fn previous(a: Quat, o: Quat, t: f32) -> Quat {
    let sign = ((a.x * o.x + a.z * o.z) + (a.y * o.y + a.w * o.w)).to_bits() & 0x8000_0000;
    let lerp = |a: f32, b: f32| a + (f32::from_bits(b.to_bits() ^ sign) - a) * t;
    let [x, y, z, w] = [lerp(a.x, o.x), lerp(a.y, o.y), lerp(a.z, o.z), lerp(a.w, o.w)];
    let square = (x * x + z * z) + (y * y + w * w);
    if !normalizable(square.to_bits()) {
        return Quat::IDENTITY;
    }
    let l = square.sqrt();
    Quat { x: x / l, y: y / l, z: z / l, w: w / l }
}
