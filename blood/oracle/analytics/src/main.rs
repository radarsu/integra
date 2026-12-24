use integra_analytics::*;
use integra_math::{hash::Fnv64, random::Rng};
// Text with everything JSON escapes, and what it does not.
const LETTERS: [&str; 16] = ["a", "Z", "9", " ", "-", "\"", "\\", "/", "\n", "\t", "\u{8}", "\u{1}", "\u{7f}", "é", "忍", "🔥"];
const PROPS: [&str; 4] = [r#"{}"#, r#"{"from":"village-1","to":"territory-1-2"}"#, r#"{"client_t":1794700799000,"fps_p10":58.25,"list":[1,-2,null,true],"nested":{"a":"é\n","b":0.5}}"#, r#"{"big":18446744073709551615,"less":-9223372036854775808}"#];
fn text(r: &mut Rng) -> String { (0..r.below(12)).map(|_| LETTERS[r.below(16) as usize]).collect() }
fn main() {
    let mut r = Rng::seeded(29);
    let mut h = Fnv64::new();
    for _ in 0..100_000 { h.write(day(r.next_u64() % 253_402_300_800_000).as_bytes()) }
    println!("days 0x{:016x}", h.finish());
    let mut h = Fnv64::new();
    for _ in 0..20_000 {
        let src = [Source::Server, Source::Rules, Source::Client, Source::Mined][r.below(4) as usize];
        let mut e = Event::new(src, text(&mut r));
        e.t = r.next_u64() % 253_402_300_800_000;
        if r.below(2) == 0 { e.account = Some(r.next_u64()) }
        if r.below(2) == 0 { e.character = Some(r.next_u64() >> 40) }
        if r.below(2) == 0 { e.partition = Some(text(&mut r).into()) }
        if r.below(2) == 0 { e.device = Some(text(&mut r)) }
        if r.below(2) == 0 { e.page = Some(text(&mut r)) }
        e.props = match r.below(3) {
            0 => Props::None,
            1 => Props::Named([&[][..], &["coins", "step"], &["a", "b", "c", "d", "e", "f"]][r.below(3) as usize], std::array::from_fn(|_| r.next_u64() as i64)),
            _ => Props::Json(serde_json::from_str(PROPS[r.below(4) as usize]).unwrap()),
        };
        h.write(e.line("abc", "node \"a\"").as_bytes());
    }
    println!("lines 0x{:016x}", h.finish());
}
