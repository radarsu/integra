//! What the Rust engine's interface says (taffy, resvg and `integra_ui`), for the golden tests of `ui`:
//! `oracle-ui` prints one hash per sweep, `oracle-ui trace <sweep>` one hash per case, `oracle-ui flex <n>`
//! one tree of boxes, `oracle-ui made <n>` one random document; `tree` says what a document is, `frames`
//! hashes what it draws, and `bench` what that costs. Of pictures, `digest` writes hashes of what resvg makes of the
//! game's and of those made for the tests, `pixels` one of them, and `pictures` says what they cost.
mod bench;
mod document;
mod flex;
mod icons;
mod made;
use integra_math::hash::Fnv64;

pub struct H(pub Fnv64);
impl H {
    pub fn new() -> H { H(Fnv64::new()) }
    pub fn n(&mut self, x: u64) { self.0.write_u64(x) }
    pub fn f(&mut self, x: f32) { self.n((x + 0.0).to_bits() as u64) }
}

type Sweep = (&'static str, usize, fn(usize) -> u64);
const SWEEPS: [Sweep; 2] = [("flex", 20_000, |n| flex::case(n, false)), ("made", 600, made::case)];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        [] => for (name, cases, of) in SWEEPS {
            let mut h = H::new();
            for n in 0..cases { h.n(of(n)) }
            println!("{name} {:#018x}", h.0.finish());
        },
        ["trace", sweep] => {
            let (_, cases, of) = SWEEPS.into_iter().find(|s| s.0 == sweep).expect("a sweep");
            for n in 0..cases { println!("{n} {}", of(n)) }
        }
        ["tree", path] => println!("{}", integra_ui::doc::tree(path, &document::files).unwrap()),
        ["frames", path, count] => {
            let count = count.parse().unwrap();
            let (mut h, mut run) = (H::new(), document::load(path, count / 4));
            for n in 0..count { h.n(document::case(&mut run, n)) }
            println!("{:#018x}", h.0.finish());
        }
        ["digest", data, made, out] => icons::digest(data, made, out),
        ["pixels", svg, w, h, out] => icons::pixels(svg, w.parse().unwrap(), h.parse().unwrap(), out),
        ["pictures", data, rounds] => icons::cost(data, rounds.parse().unwrap()),
        ["bench", hud, folder] => bench::run(hud, folder),
        ["flex", n] => flex::show(n.parse().unwrap()),
        ["made", n] => made::show(n.parse().unwrap()),
        _ => panic!("no such thing to say"),
    }
}
