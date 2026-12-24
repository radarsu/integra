//! One hash per sweep; `structures/structures_tests.blood` repeats each.
use integra_kernel::Random;
use integra_kernel::math::{Aabb, Vec3};
use integra_math::hash::Fnv64;
use integra_structures::*;
const MATERIALS: &str = r#"{"note": "what things are made of",
    "wood": {"name": "Wood", "health": 40, "color": [0.5, 0.4, 0.3], "pattern": "planks", "scale": 1, "burn": 2.5, "ruin_height": 0.4},
    "stone": {"name": "Stone", "health": 200.5, "color": [0.4, 0.4, 0.4], "roughness": 0.9, "pattern": "masonry", "scale": 0.6, "ruin_height": 0.9},
    "cloth": {"name": "Cloth", "health": 5, "color": [0.9, 0.1, 0.1], "pattern": "cloth", "scale": 0.2}}"#;
const HUT: &str = r#"{"name": "Hut", "note": "four walls", "decay_ticks": 900, "pieces": [
    {"name": "north", "min": [-2.1, 0, 1.8], "max": [2.1, 2.5, 2.05], "material": "wood"},
    {"name": "south", "min": [-2.1, 0, -2.05], "max": [2.1, 2.5, -1.8], "material": "stone", "rests_on": ["foundation"]},
    {"name": "roof", "min": [-2.4, 2.5, -2.3], "max": [2.4, 2.9, 2.3], "material": "wood", "rests_on": ["north", "south"], "ruin": "vanish"},
    {"name": "flag", "min": [-0.1, 2.9, -0.1], "max": [0.1, 4.0, 0.1], "material": "cloth", "rests_on": ["roof"]}]}"#;
fn f(h: &mut Fnv64, x: f32) { h.write_u64(x.to_bits() as u64) }
fn b(h: &mut Fnv64, b: Aabb) { for v in [b.min, b.max] { for x in v.into_array() { f(h, x) } } }
fn main() {
    let materials = load_materials(MATERIALS).unwrap();
    let mut hut = parse("hut.json", HUT, &materials, "stone").unwrap();
    let mut r = Random::seeded(1);
    hut.pieces[3].hull = Hull::cut(hut.pieces[3].bounds, &[Plane::through(Vec3::new(0.0, 2.9, 0.0), Vec3::new(0.3, 1.0, 0.0))]).unwrap();
    let mut h = Fnv64::new();
    h.write_u64(hut.stable);
    for k in 0..20_000u32 {
        hut.placed = k % 3 == 0;
        let (x, y, z) = (r.range(-500.0, 500.0), r.range(-5.0, 50.0), r.range(-500.0, 500.0));
        let s = Frame { origin: Vec3::new(x, y, z), base: y - r.range(-0.5, 3.0), facing: k };
        for i in 0..5 {
            b(&mut h, piece_bounds(&hut, i, &s));
            let hull = piece_hull(&hut, i, &s);
            b(&mut h, hull.bounds);
            for c in hull.cuts() { for x in c.normal.into_array() { f(&mut h, x) } f(&mut h, c.offset) }
            match ruin_bounds(&hut, i, &s, &materials) { None => h.write_u64(1), Some(left) => b(&mut h, left) }
        }
        f(&mut h, forward(k).x);
    }
    println!("places 0x{:016x}", h.finish());
    let mut h = Fnv64::new();
    let mut kept = Fnv64::new();
    for _ in 0..3000 {
        let count = 1 + r.below(120);
        let mut heap = hut.clone(); heap.pieces.clear();
        let mut states = vec![];
        for i in 0..count {
            let supports = if i == 0 || r.below(6) == 0 { 0 } else { 1 + r.below(3) };
            let mut rests_on = vec![];
            for _ in 0..supports { let s = r.below(i) as usize; if !rests_on.contains(&s) { rests_on.push(s) } }
            heap.pieces.push(PieceData { name: String::new(), bounds: Aabb::default(), hull: Hull::boxed(Aabb::default()), material: 0, rests_on, ruin: Ruin::Heap });
            let dice = r.below(10);
            let flags = if dice < 2 { PieceState::BROKEN } else if dice == 2 { 0 } else { PieceState::PRESENT };
            states.push(PieceState { index: i, flags, health: if flags == PieceState::BROKEN { 0.0 } else { 10.0 }, max: 10.0 });
        }
        for s in &mut states { h.write_u64(damage(s, r.range(-2.0, 13.0)) as u64) }
        for i in collapse(&heap, &mut states) { h.write_u64(i as u64) }
        for s in &states { f(&mut h, s.health); for x in [s.index, s.flags, s.health.to_bits(), s.max.to_bits()] { kept.write(&x.to_le_bytes()) } }
    }
    println!("states 0x{:016x}", kept.finish());
    println!("falls 0x{:016x}", h.finish());
}
