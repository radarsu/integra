//! What the Rust survey crate finds walking the valleys of `../../survey/golden_tests.blood`, in the format of
//! `../../survey/testdata/golden.txt`: both walks, their news, the ground, every fault; numbers by their bits. `--survey`
//! writes one whole survey as JSON (`testdata/survey.json`), `--time` the milliseconds a survey takes.

use std::time::Instant;

use integra_survey::{Climb, Kind, Role, Rules, Site, Survey, Thing, Walked, Way, survey};
use integra_terrain::{Land, Recipe};

const OWN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../survey/testdata");

fn read(name: &str) -> String {
    let path = format!("{OWN}/{name}.json");
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

struct Valley {
    land: Land,
    kinds: Vec<Kind>,
    things: Vec<Thing>,
    road: Vec<[f32; 2]>,
    ways: Vec<Way>,
    woods: Vec<usize>,
}

fn made(name: &str, role: Role) -> Kind {
    let mark = role == Role::Mark;
    Kind {
        name: name.into(), role, hands: true, tree: false, solid: true, spans: mark, wet: false, rooted: false, accent: false, hangs: 0.05,
        sinks: 0.25,
    }
}

/// The valley of `seed` with its scatter, and along its path every twelfth of the way a shrine of three stones, a tower or
/// a milestone.
fn valley(seed: u64) -> Valley {
    let recipe = Recipe::from_json(&read("valley")).expect("the valley's recipe is sound");
    let land = Land::shape(&recipe, seed);
    let props = land.scatter(&[]);
    let mut kinds: Vec<Kind> = props
        .layers
        .iter()
        .map(|l| {
            let grows = !l.solid || l.canopy > 0.0;
            let (hangs, sinks) = if grows { (0.1, 0.5) } else { (0.5, 1.0) };
            Kind {
                name: l.name.clone(), role: Role::Common, hands: false, tree: l.canopy > 0.0 && l.height > 3.0,
                solid: l.solid, spans: false, wet: false, rooted: grows, accent: false, hangs, sinks,
            }
        })
        .collect();
    let mut things: Vec<Thing> = props
        .items
        .iter()
        .map(|p| Thing {
            kind: p.layer, at: [p.x, p.y, p.z], height: props.height(p), radius: props.radius(p),
            crown: props.layers[p.layer as usize].canopy * p.scale, place: None,
        })
        .collect();
    let first = kinds.len() as u16;
    kinds.extend([made("shrine", Role::Beat), made("tower", Role::Landmark), made("milestone", Role::Mark)]);
    let course = land.course.as_ref().expect("it has a course");
    let path = course.path.as_ref().expect("it has a path");
    for k in 1..12u32 {
        let ([x, z], _) = path.at(k as f32 / 12.0);
        let aside = (4.0 + 3.0 * (k % 4) as f32) * if k % 2 == 0 { 1.0 } else { -1.0 };
        let [height, radius] = [[1.1, 0.4], [14.0, 3.0], [1.2, 0.3]][(k % 3) as usize];
        for n in 0..if k % 3 == 0 { 3 } else { 1 } {
            let (x, z) = (x + aside, z + 2.0 * n as f32);
            let at = [x, land.surface_at(x, z).ground, z];
            let place = (k % 3 == 0).then_some(k);
            things.push(Thing { kind: first + (k % 3) as u16, at, height, radius, crown: 0.0, place });
        }
    }
    let river = course.river.as_ref().expect("it has a river");
    let trail = path.points.iter().map(|&[x, z]| [x, land.surface_at(x, z).ground, z]).collect();
    let bed = river.line.points.iter().zip(&river.surface).map(|(&[x, z], &y)| [x, y, z]).collect();
    let ways = vec![
        Way {
            name: "trail".into(), line: trail, width: 2.6, climbs: Climb { rise: 1.2, run: 8.0 }, cut: 0.6, beside: 6.3,
            clear: true, wades: Some(0.2),
        },
        Way {
            name: "river".into(), line: bed, width: 5.0, climbs: Climb { rise: 1.0, run: 8.0 }, cut: 1.5, beside: 7.5,
            clear: false, wades: None,
        },
    ];
    let road = (0..=200).map(|k| path.at(0.04 + 0.92 * k as f32 / 200.0).0).collect();
    let woods = ["grove", "forest"].iter().filter_map(|name| recipe.zone(name)).collect();
    Valley { land, kinds, things, road, ways, woods }
}

impl Valley {
    fn site(&self) -> Site<'_> {
        let Valley { land, kinds, things, road, ways, woods } = self;
        Site { land, kinds, things, road, ways, woods }
    }
}

fn hex(xs: &[f32]) -> String {
    xs.iter().map(|x| format!(" {:08x}", x.to_bits())).collect()
}

fn walked(of: &str, w: &Walked) {
    println!("{of} walked{}", hex(&[w.metres, w.seconds, w.landmark, w.planes, w.deep, w.openness[0], w.openness[1]]));
    println!("{of} quiet{}", hex(&[w.quiet.seconds, w.quiet.from, w.quiet.to]));
    println!("{of} unmet{}", hex(&[w.unmet.seconds, w.unmet.from, w.unmet.to]));
    for n in &w.news {
        println!("{of} news{} {} {}", hex(&[n.at, n.along]), n.what.as_deref().unwrap_or("-"), n.met);
    }
}

fn print(of: &str, s: &Survey) {
    walked(&format!("{of} there"), &s.there);
    walked(&format!("{of} back"), &s.back);
    let g = &s.ground;
    println!("{of} ground{}", hex(&[g.bare, g.emptiest, g.trees.unwrap_or(-1.0), g.shade.unwrap_or(-1.0), g.woods]));
    for f in &s.faults {
        println!("{of} fault {:?} {}{}", f.wrong, f.what, hex(&[f.at[0], f.at[1], f.by, f.length]));
    }
}

fn main() {
    let arg = std::env::args().nth(1);
    let rules: Rules = serde_json::from_str(&read("rules")).expect("the rules read");
    if arg.as_deref() == Some("--survey") {
        println!("{}", serde_json::to_string(&survey(&valley(1).site(), &rules)).expect("plain data"));
        return;
    }
    for seed in 1..=3 {
        let valley = valley(seed);
        if arg.as_deref() == Some("--time") {
            let start = Instant::now();
            (0..10).for_each(|_| drop(std::hint::black_box(survey(&valley.site(), &rules))));
            println!("valley {seed}: {:.2} ms, {} things", start.elapsed().as_secs_f64() * 100.0, valley.things.len());
            continue;
        }
        print(&format!("valley {seed}"), &survey(&valley.site(), &rules));
    }
}
