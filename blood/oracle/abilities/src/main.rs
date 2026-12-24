//! One hash per sweep over the game's own weapons and seeded inputs; `abilities/golden_tests.blood` repeats each.
use integra_abilities::*;
use integra_kernel::{EntityId, Random};
use integra_math::hash;
use serde_json::Value;
struct H(hash::Fnv64);
impl H {
    fn new() -> H { H(hash::Fnv64::new()) }
    fn f(&mut self, x: f32) { self.n(x.to_bits() as u64) }
    fn n(&mut self, x: u64) { self.0.write_u64(x) }
    fn o(&mut self, x: Option<u64>) { self.n(x.map_or(0, |x| x + 1)) }
    fn s(&mut self, s: &str) { self.n(s.len() as u64); for b in s.bytes() { self.n(b as u64) } }
    fn d(&mut self, d: Duration) { self.n(d.ticks as u64); self.o(d.tempo.map(|t| t as u64)) }
    fn a(&mut self, a: Anchor) { self.n(a.phase as u64); match a.at { Offset::From(d) => { self.n(0); self.d(d) } Offset::End(d) => { self.n(1); self.d(d) } Offset::Share(s) => { self.n(2); self.f(s) } } }
    fn ao(&mut self, a: Option<Anchor>) { match a { None => self.n(9), Some(a) => self.a(a) } }
    fn step(&mut self, s: Step) { self.n(s.hits as u64); self.n(s.closed as u64); self.n(s.cues as u64); self.o(s.entered.map(|e| e as u64)); self.o(s.released.map(|r| r as u64)); self.n(s.ended as u64) }
    fn t(&mut self, t: &Timeline) { for x in [t.started, t.entered, t.link, t.until, t.length as u64, t.charge as u64, t.count as u64, t.action as u64, t.phase as u64, t.flags as u64, t.buffered as u64, t.input as u64, t.tags as u64] { self.n(x) } }
    fn done(self, name: &str) { println!("{name} 0x{:016x}", self.0.finish()) }
}
#[derive(serde::Deserialize, Default, Clone, Debug)]
#[serde(default, deny_unknown_fields)]
struct Extra { impact: Option<u32>, slant: Option<Vec<f32>>, world: Option<Value> }
const WORDS: Vocabulary<'static> = Vocabulary {
    tags: &["striking", "armor", "charging", "releasing", "exposed", "planted", "rooted", "focus", "vertical", "blue", "thrown"],
    inputs: &["primary", "plunge"],
    tempos: &["startup", "gap", "window", "wind", "recover", "release", "least", "keep"],
};
/// Five channels rated and three set, as the game plays them.
struct Play([Option<(u32, u32)>; 8]);
impl Tempo for Play {
    fn ticks(&self, channel: u8, written: u32) -> u32 { match self.0[channel as usize] { None => written, Some((now, 0)) => now, Some((now, base)) => rate(written, now, base) } }
}
fn play(r: &mut Random) -> Play {
    Play(std::array::from_fn(|i| match (i, r.below(4)) { (_, 0) => None, (0..5, _) => Some((1 + r.below(60), 1 + r.below(40))), _ => Some((r.below(30), 0)) }))
}
fn odd() -> Value { serde_json::from_str(include_str!("../../../abilities/odd_moves.json")).unwrap() }
fn sets() -> Vec<Moveset<Extra>> {
    let mut out = vec![];
    for f in ["kusanagi", "cleaver"] {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(format!("/work/shinobi-society/data/skills/{f}.json")).unwrap()).unwrap();
        out.push(Moveset::parse(&v["moves"], &WORDS).unwrap());
    }
    out.push(Moveset::parse(&odd(), &WORDS).unwrap());
    out
}
fn branches(h: &mut H, b: &[Branch]) { let mut b = b.to_vec(); b.sort_by_key(|b| b.input); h.n(b.len() as u64); for b in b { h.n(b.input as u64); h.n(b.to as u64) } }
fn file(h: &mut H, s: &Moveset<Extra>, r: &mut Random) {
    branches(h, &s.openers); h.d(s.link);
    for m in &s.moves {
        h.s(&m.name); h.n(m.tags as u64);
        for p in &m.phases { h.s(&p.name); h.d(p.ticks); h.n(p.held as u64); h.n(p.tags as u64) }
        for x in &m.hits {
            h.a(x.at); h.ao(x.until); h.n(x.group as u64); h.n(x.tags as u64); h.f(x.knock.push); h.f(x.knock.side); h.f(x.knock.lift);
            let (k, a, b) = match x.shape { None => (0, 0.0, 0.0), Some(Shape::Sector { reach, spread }) => (1, reach, spread), Some(Shape::Disc { radius }) => (2, radius, 0.0), Some(Shape::Lane { length, half }) => (3, length, half), Some(Shape::Capsule { length, radius }) => (4, length, radius) };
            h.n(k); h.f(a); h.f(b);
            h.o(x.extra.impact.map(|i| i as u64)); for s in x.extra.slant.iter().flatten() { h.f(*s) } h.n(x.extra.world.is_some() as u64);
        }
        for c in &m.cues { h.a(c.at); h.s(&c.name) }
        h.ao(m.cancel); h.ao(m.buffer.from); h.n(m.buffer.near as u64); h.n(m.buffer.forfeit as u64);
        if let Some(c) = m.charge { h.n(c.phase as u64); h.d(c.full); h.d(c.least); h.d(c.keep) }
        branches(h, &m.then);
        for x in &m.holds { h.n(x.input as u64); h.o(x.phase.map(|p| p as u64)); h.d(x.after); h.n(x.to as u64) }
        if let Some(c) = &m.carry {
            h.f(c.travel);
            for _ in 0..40 { let (a, b, t) = (r.below(40), r.below(60), r.range(-3.0, 110.0)); h.f(c.share(a, b, t)); h.f(c.whole(a, b)) }
        }
        for _ in 0..8 { let p = play(r); h.o(m.startup(&p).map(|t| t as u64)); h.n(m.total(&p) as u64) }
    }
    for _ in 0..60 { let p = play(r); let inputs: Vec<u8> = (0..1 + r.below(5)).map(|_| r.below(2) as u8).collect(); for m in s.string(&inputs) { h.n(m as u64) } h.n(s.string_ticks(&inputs, &p) as u64) }
}
/// One actor at its moves for 400 ticks: pressing, holding, let go, broken off, its paces changing.
fn duel(h: &mut H, s: &Moveset<Extra>, r: &mut Random, counts: &mut [u32; 8]) {
    let mut t = Timeline::default();
    let mut p = play(r);
    let mut held = false;
    let start = r.below(5000) as u64;
    for now in start..start + 400 {
        if r.below(90) == 0 { p = play(r) }
        if held && r.below(12) == 0 { held = false }
        t.hold(held);
        let begin = |t: &mut Timeline, h: &mut H, input: u16| {
            let Some(id) = t.next(s, (input % 2) as u8, now) else { return };
            let step = t.begin(s, &p, id, input % 2, now, s.moves[id as usize].length(0, &p));
            h.step(step);
        };
        if r.below(7) == 0 {
            let input = r.below(2) as u16;
            let press = t.press(s, &p, now);
            h.n(press as u64); counts[press as usize] += 1;
            if press == Press::Begin { held = true; begin(&mut t, h, input) } else { t.keep(press, input) }
        }
        if let Some(input) = t.take(s, &p, now) { counts[4] += 1; held = true; begin(&mut t, h, input) }
        if let Some(to) = t.holding(s, &p, now) { counts[5] += 1; h.step(t.switch(s, &p, to, now, 1)) }
        if r.below(120) == 0 { t.stop(s, now, r.below(10)); counts[6] += 1 }
        h.n(t.left(now) as u64); h.n(t.elapsed(now) as u64); h.f(t.progress(now, 20)); h.n(t.remaining(s, &p, now) as u64);
        h.n(t.until(s, &p, now, 1)); h.n(t.until(s, &p, now, 6)); h.n(t.over_at(s, &p, now)); h.n(t.cancellable(s, &p, now) as u64); h.n(t.free(now) as u64);
        let step = t.advance(s, &p, now);
        counts[7] += step.hits.count_ones();
        h.step(step); h.t(&t);
    }
}
fn cooldowns(h: &mut H) {
    let mut r = Random::seeded(53);
    for _ in 0..3000 {
        let d = Definition { trigger: if r.below(2) == 0 { Trigger::Press } else { Trigger::Hold }, requires: r.below(4), forbids: r.below(3), target_any: r.below(3), target_all: r.below(4), cooldown_ticks: if r.below(9) == 0 { r.next_u64() as u32 } else { r.below(300) }, charges: r.below(5), duration_ticks: r.below(40), ammo: false };
        let mut c = r.below(1200) as u16;
        for _ in 0..4 {
            h.n(d.usable(c) as u64); h.n(d.wait(c).0 as u64); h.n(d.wait(c).1 as u64); h.n(d.coming(c) as u64); h.n(d.charges_left(c) as u64);
            if r.below(3) == 0 { d.give_back(&mut c) } else { d.recharge(&mut c) }
            h.n(c as u64);
        }
        let bits = r.below(16);
        h.n(d.accepts(bits) as u64); h.n(d.matches(bits) as u64); h.n(d.needs_target() as u64); h.n(sustain(100, 100 + r.below(60) as u64, &d) as u64);
        let (rate, tick) = (r.range(-1.0, 5.0), r.below(100000) as u64);
        h.n(cooldown_step(rate, tick) as u64); h.n(cooldown_step(rate, 0) as u64); h.n(cooldown_step(rate * 20000.0, tick) as u64);
        h.n(integra_abilities::rate(r.below(2000), r.below(300), r.below(300)) as u64);
        h.n(integra_abilities::rate(r.next_u64() as u32, r.next_u64() as u32, r.next_u64() as u32) as u64);
    }
}
fn struck(h: &mut H) {
    let mut r = Random::seeded(54);
    for _ in 0..300 { let mut s = Struck::default(); for _ in 0..40 { let (g, e) = (r.below(10) as u8, EntityId(r.below(11) as u64)); h.n(s.has(g, e) as u64); h.n(s.first(g, e) as u64) } h.n(s.len as u64) }
}
fn main() {
    let sets = sets();
    if std::env::args().nth(1).as_deref() == Some("bench") { return bench() }
    let mut r = Random::seeded(51);
    let mut h = H::new(); for s in &sets { file(&mut h, s, &mut r) } h.done("files");
    let mut counts = [0; 8];
    let mut r = Random::seeded(52);
    let mut h = H::new(); for k in 0..900 { duel(&mut h, &sets[k % 3], &mut r, &mut counts) } h.done("duels");
    println!("// begun, kept, lost, forfeit, taken, turned, stopped, hits {counts:?}");
    let mut h = H::new(); cooldowns(&mut h); h.done("cooldowns");
    let mut h = H::new(); struck(&mut h); h.done("struck");
}
/// What `abilities/bench_tests.blood` measures, the middle of several rounds.
fn bench() {
    let text = include_str!("../../../abilities/abilities_tests.blood").split("\"\"\"").nth(1).unwrap();
    let words = Vocabulary { tags: &["striking", "armor", "charging"], inputs: &["primary", "secondary"], tempos: &["startup", "gap", "window", "least"] };
    let s: &Moveset<Extra> = &Moveset::parse(&serde_json::from_str(text).unwrap(), &words).unwrap();
    let tempo = std::hint::black_box(Play(std::array::from_fn(|i| (i < 5).then_some((11, 12)))));
    let mut times: Vec<f64> = (0..2000).map(|_| {
        let at = std::time::Instant::now();
        let mut sum = 0u64;
        for k in 0..64u64 {
            let mut t = Timeline::default();
            for now in 0..100u64 {
                if (now + k) % 9 == 0 { t.keep(Press::Kept, 0) }
                if t.take(s, &tempo, now).is_some() && let Some(id) = t.next(s, 0, now) { t.begin(s, &tempo, id, 0, now, s.moves[id as usize].length(0, &tempo)); }
                sum = sum.wrapping_add(t.advance(s, &tempo, now).hits as u64 + t.over_at(s, &tempo, now));
            }
        }
        std::hint::black_box(sum);
        at.elapsed().as_secs_f64() * 1e6
    }).collect();
    times.sort_by(f64::total_cmp);
    println!("actors at their moves: {:.1} us the 6400 ticks (least {:.1})", times[1000], times[0]);
}
