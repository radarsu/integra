//! The engine's own book composed on the engine's own valley: what holds on any land, checked by
//! measuring what stands rather than by asking the composer.

use std::sync::LazyLock;

use integra_math::plane;
use integra_terrain::num::{max, min};
use integra_terrain::{Clearing, Grid, Land, Props, Recipe};
use serde_json::{Value, json};

use crate::*;

const BOOK: &str = include_str!("../tests/book.json");

/// A road's land and everything a scene of it is made of.
struct Valley {
    land: Land,
    growth: Props,
    road: Vec<[f32; 2]>,
    reserved: Vec<Clearing>,
}

/// The road's width in every test, metres.
const WIDTH: f32 = 4.6;

impl Valley {
    fn new(seed: u64) -> Valley {
        Valley::with(seed, 1.0)
    }

    /// The valley on a grid of so many metres.
    fn with(seed: u64, cell: f32) -> Valley {
        let patch = json!({ "cell": cell });
        let recipe =
            Recipe::patched(include_str!("../tests/valley.json"), &patch).expect("the valley's recipe is sound");
        let land = Land::shape(&recipe, seed);
        let line = land.course.as_ref().and_then(|c| c.path.clone()).expect("a path is laid");
        let at = |s: f32| line.at(s).0;
        let landings = &recipe.shape.path.as_ref().expect("it has a path").landings;
        let reserved: Vec<Clearing> =
            landings.iter().map(|&[s, radius]| Clearing { x: at(s)[0], z: at(s)[1], radius }).collect();
        let road = (0..=180).map(|k| at(0.08 + 0.84 * k as f32 / 180.0)).collect();
        let growth = land.scatter(&reserved);
        Valley { land, growth, road, reserved }
    }

    fn scene(&self) -> Scene<'_> {
        let Valley { land, growth, road, reserved } = self;
        Scene { land, growth, road, width: WIDTH, reserved, words: &[] }
    }

    fn told(&self, book: &Book, seed: u64) -> Composition {
        compose(&self.scene(), book, seed)
    }
}

static VALLEYS: LazyLock<[Valley; 2]> = LazyLock::new(|| [1, 2].map(Valley::new));

fn book() -> Book {
    Book::from_json(BOOK).expect("the test book reads")
}

/// The test book with `change` made to its JSON.
fn changed(change: impl FnOnce(&mut Value)) -> Result<Book, String> {
    let mut value: Value = serde_json::from_str(BOOK).expect("JSON");
    change(&mut value);
    Book::from_value(value)
}

/// Every telling the measuring tests look at: each valley, a dozen seeds.
fn tellings() -> impl Iterator<Item = (&'static Valley, Composition)> {
    let book = book();
    VALLEYS.iter().flat_map(move |v| {
        let book = book.clone();
        (0..12).map(move |seed| (v, v.told(&book, seed)))
    })
}

/// The rectangle a thing stands on, as points `step` metres apart or closer, its corners among them.
fn foot(book: &Book, thing: &Thing, step: f32) -> Vec<[f32; 2]> {
    let [w, _, d] = book.things[&thing.name].size.map(|v| v * thing.scale);
    let f = thing.front();
    let [nx, nz] = [w, d].map(|v| (v / step).ceil().max(2.0) as i32);
    let mut out = Vec::new();
    for i in 0..=nx {
        for j in 0..=nz {
            let (u, v) = ((i as f32 / nx as f32 - 0.5) * w, (j as f32 / nz as f32 - 0.5) * d);
            out.push([thing.at[0] + f[1] * u + f[0] * v, thing.at[2] - f[0] * u + f[1] * v]);
        }
    }
    out
}

/// Whether `p` lies on a thing's rectangle, `within` metres inside its edge.
fn covers(book: &Book, thing: &Thing, p: [f32; 2], within: f32) -> bool {
    let [w, _, d] = book.things[&thing.name].size.map(|v| v * thing.scale);
    let (f, q) = (thing.front(), [p[0] - thing.at[0], p[1] - thing.at[2]]);
    let (u, v) = (q[0] * f[1] - q[1] * f[0], q[0] * f[0] + q[1] * f[1]);
    u.abs() < w * 0.5 - within && v.abs() < d * 0.5 - within
}

fn part<'b>(book: &'b Book, what: &Composition, thing: &Thing) -> &'b Part {
    let piece = &book.pieces[book.piece(&what.places[thing.place].piece).expect("of the book")];
    piece.parts.iter().find(|p| p.name == thing.part).expect("of its piece")
}

#[test]
fn a_road_is_told_one_tale_of_all_kinds_of_places() {
    let book = book();
    let mut tales = std::collections::BTreeSet::new();
    for (v, what) in tellings() {
        let tale = what.tale.as_ref().expect("a tale is told");
        let tale = book.tales.iter().find(|t| t.name == *tale).expect("of the book");
        tales.insert(tale.name.clone());
        let mut uses = std::collections::BTreeMap::<&str, u32>::new();
        for p in &what.places {
            assert!(tale.pieces.contains_key(&p.piece), "{} is no piece of {}", p.piece, tale.name);
            assert!(!p.why.is_empty(), "{} stands for no reason", p.piece);
            *uses.entry(&p.piece).or_default() += 1;
        }
        for (piece, &n) in &uses {
            assert!(n <= book.pieces[book.piece(piece).unwrap()].most, "{piece} stands {n} times");
        }
        assert!(what.places.windows(2).all(|w| w[0].along <= w[1].along), "in the order of the road");
        let of = |beat: Beat| what.places.iter().filter(|p| p.beat == beat).count();
        // A landmark on the road's very side is a beat of its own.
        let passed = what.places.iter().filter(|p| p.beat == Beat::Wayside || p.beat == Beat::Landmark && p.off < 30.0);
        assert!(of(Beat::Landmark) >= 1 && passed.count() >= 2, "{:?}", what.places);
        assert!(of(Beat::Hidden) + of(Beat::Natural) >= 2, "{:?}", what.places);
        // What stands and what is left out is the tale, each once.
        let mut named: Vec<&str> = uses.keys().copied().chain(what.missed.iter().map(|m| m.piece.as_str())).collect();
        named.sort_unstable();
        assert_eq!(named, tale.pieces.keys().map(String::as_str).collect::<Vec<_>>());
        assert!(what.called > 0.0 && what.called <= 1.0);
        let length: f32 = v.road.windows(2).map(|w| plane::distance(w[0], w[1])).sum();
        assert!(what.places.iter().all(|p| p.along <= length + 1.0));
    }
    assert!(tales.len() > 1, "always {tales:?}");
}

#[test]
fn nothing_stands_in_the_road_the_water_what_is_reserved_or_another_thing() {
    let book = book();
    for (v, what) in tellings() {
        for (k, t) in what.things.iter().enumerate() {
            let body = &book.things[&t.name];
            let part = part(&book, &what, t);
            let said = || format!("{} of {} at {:?}", t.name, what.places[t.place].piece, t.at);
            let mut low = f32::MAX;
            for p in foot(&book, t, 0.6) {
                let s = v.land.surface_at(p[0], p[1]);
                low = low.min(s.ground);
                assert_eq!(s.on_water(), part.floats, "{} is wet, or aground", said());
                let off = trail::distance(&v.road, p);
                assert!(body.spans || off > WIDTH * 0.5 - 0.3, "{} is {off} m from the road's middle", said());
                for c in &v.reserved {
                    assert!(plane::distance([c.x, c.z], p) > c.radius - 0.3, "{} is on reserved ground", said());
                }
                for (o, other) in what.things.iter().enumerate() {
                    assert!(o == k || !covers(&book, other, p, 0.05), "{} is in {}", said(), other.name);
                }
                for trail in &what.trails {
                    let off = trail::distance(&trail.through, p);
                    assert!(off > trail.width * 0.5 - 0.3, "{} is in the trail to {}", said(), trail.place);
                }
            }
            if !part.floats {
                assert!(
                    (t.at[1] - low).abs() < 0.15,
                    "{} is {} m over the lowest of its ground",
                    said(),
                    t.at[1] - low
                );
            }
            if body.square {
                assert!((t.turn * 4.0).fract() == 0.0, "{} is turned {}", said(), t.turn);
            }
            assert!((0.0..1.0).contains(&t.turn));
        }
    }
}

#[test]
fn places_keep_to_ground_of_their_own_within_their_band_of_the_road() {
    let book = book();
    for (_, what) in tellings() {
        for (k, p) in what.places.iter().enumerate() {
            let piece = &book.pieces[book.piece(&p.piece).unwrap()];
            let [near, far] = piece.site.road;
            assert!(p.off >= near - 2.1 && p.off <= far + 2.1, "{} is {} m off the road", p.piece, p.off);
            for q in &what.places[k + 1..] {
                let apart = plane::distance([p.at[0], p.at[2]], [q.at[0], q.at[2]]);
                assert!(apart >= p.radius + q.radius, "{} and {} are {apart} m apart", p.piece, q.piece);
            }
        }
    }
}

#[test]
fn a_trail_is_dry_gentle_and_leads_from_the_road_to_its_place() {
    let book = book();
    let mut seen = 0;
    for (v, what) in tellings() {
        for t in &what.trails {
            seen += 1;
            let (place, way) = (&what.places[t.place], &book.ways[&t.way]);
            let (first, last) = (t.through[0], *t.through.last().unwrap());
            let forks =
                what.trails.iter().filter(|o| o.place != t.place).any(|o| trail::distance(&o.through, first) < 0.1);
            let off = trail::distance(&v.road, first);
            assert!(off < 0.5 || forks, "the trail to {} begins {off} m off the road", place.piece);
            assert!(plane::distance(last, [place.at[0], place.at[2]]) <= place.radius + 0.1);
            // As a foot rounds a corner, not as a grid does.
            let turns = t.through.windows(3).filter(|w| {
                let (a, b, c) = (plane::distance(w[0], w[1]), plane::distance(w[1], w[2]), plane::distance(w[0], w[2]));
                c * c < (a * a + b * b) * 0.6
            });
            assert_eq!(turns.count(), 0, "the trail to {} turns back on itself: {:?}", place.piece, t.through);
            let steepest = trail::steepest(&v.land.ground, &t.through);
            assert!(steepest <= way.grade * 1.5, "the trail to {} climbs {steepest}", place.piece);
            for p in trail::paced(&t.through, 0.5) {
                assert!(!v.land.surface_at(p[0], p[1]).on_water(), "the trail to {} is wet", place.piece);
                for c in &v.reserved {
                    assert!(plane::distance([c.x, c.z], p) >= c.radius - 0.5, "it crosses what is reserved");
                }
            }
        }
        // A piece that asks for a trail has it.
        for (k, p) in what.places.iter().enumerate() {
            let asks = book.pieces[book.piece(&p.piece).unwrap()].trail.is_some();
            assert_eq!(asks, what.trails.iter().any(|t| t.place == k), "{}", p.piece);
        }
    }
    assert!(seen > 10, "only {seen} trails were laid");
}

/// The test book with `part` of its forgotten shrine made of arches, a thing that spans what it stands
/// over, laid as `lay` says.
fn arched(lay: Value) -> Result<Book, String> {
    changed(|b| {
        b["things"]["arch"] = json!({ "size": [4, 3.6, 0.6], "spans": true });
        b["pieces"][10]["parts"][1] =
            json!({ "name": "arches", "things": { "arch": 1 }, "lay": lay, "count": [1, 9], "faces": "row" });
    })
}

#[test]
fn a_trails_gates_stand_over_it_across_its_way() {
    let book = arched(json!({ "over": { "every": 4 } })).unwrap();
    let mut gates = 0;
    for (v, seed) in VALLEYS.iter().flat_map(|v| (0..12).map(move |s| (v, s))) {
        let what = v.told(&book, seed);
        for t in what.things.iter().filter(|t| t.name == "arch") {
            gates += 1;
            let way = &what.trails.iter().find(|w| w.place == t.place).expect("its piece's trail").through;
            let (at, f) = ([t.at[0], t.at[2]], t.front());
            let off = trail::distance(way, at);
            assert!(off < 0.5, "an arch stands {off} m beside its trail");
            let nearest = way.windows(2).min_by(|a, b| trail::distance(a, at).total_cmp(&trail::distance(b, at)));
            let [a, b] = nearest.expect("a trail") else { unreachable!() };
            let along = ((b[0] - a[0]) * f[0] + (b[1] - a[1]) * f[1]) / plane::distance(*a, *b);
            assert!(along < -0.7, "an arch faces who comes up: {along}");
        }
    }
    assert!(gates > 10, "only {gates} arches");
}

/// What wades stands on the bed of water no deeper than it may, whatever else floats beside it.
#[test]
fn what_wades_stands_on_the_bed() {
    let book = changed(|b| {
        b["things"]["arch"] = json!({ "size": [4, 3.6, 0.6], "wades": 1.5 });
        b["pieces"][6]["parts"][1]["things"] = json!({ "arch": 1, "boat": 1 });
    })
    .unwrap();
    let mut waded = 0;
    for (v, seed) in VALLEYS.iter().flat_map(|v| (0..24).map(move |s| (v, s))) {
        for t in v.told(&book, seed).things.iter().filter(|t| t.name == "arch") {
            waded += 1;
            for p in foot(&book, t, 0.6) {
                let s = v.land.surface_at(p[0], p[1]);
                let water = s.water.expect("it stands in water");
                assert!(s.ground > t.at[1] - 0.15 && water - t.at[1] <= 1.65, "in {} m of it", water - t.at[1]);
            }
        }
    }
    assert!(waded > 0, "nothing waded");
}

/// A thing that says how far the ground may rise under it is set down nowhere steeper.
#[test]
fn what_is_set_down_level_is() {
    let rises = |sinks: Value| {
        let book = changed(|b| b["things"]["kiln"]["sinks"] = sinks).unwrap();
        let mut most = 0.0f32;
        for (v, seed) in VALLEYS.iter().flat_map(|v| (0..16).map(move |s| (v, s))) {
            for t in v.told(&book, seed).things.iter().filter(|t| t.name == "kiln") {
                for p in foot(&book, t, 0.3) {
                    most = most.max(v.land.surface_at(p[0], p[1]).ground - t.at[1]);
                }
            }
        }
        most
    };
    let (free, held) = (rises(Value::Null), rises(json!(0.2)));
    assert!(held > 0.0 && held < 0.25, "{held}");
    assert!(free > 0.3, "{free}: a quarter of its height is more");
}

/// Landmarks are added until they call along as much of the road as they should, or there are as many
/// as there may be.
#[test]
fn landmarks_are_added_until_they_call() {
    let told = |calling: f32| {
        let book = changed(|b| {
            b["pace"]["calling"] = json!(calling);
            b["pace"]["landmarks"] = json!([1, 3]);
        })
        .unwrap();
        let (mut landmarks, mut called) = (0, 0.0);
        for (v, seed) in VALLEYS.iter().flat_map(|v| (0..8).map(move |s| (v, s))) {
            let what = v.told(&book, seed);
            landmarks += what.places.iter().filter(|p| p.beat == Beat::Landmark).count();
            called += what.called;
        }
        (landmarks, called / 16.0)
    };
    let (few, many) = (told(0.0), told(1.0));
    assert_eq!(few.0, 16, "one a road is enough where none need call");
    assert!(many.0 > 24 && many.1 > few.1 + 0.05, "{few:?} {many:?}");
}

/// The quiet between one place and the next is filled where the road is quiet too long.
#[test]
fn a_silence_is_filled() {
    let gaps = |quiet: f32| {
        let book = changed(|b| b["pace"]["quiet"] = json!(quiet)).unwrap();
        let mut longest = 0.0;
        for (v, seed) in VALLEYS.iter().flat_map(|v| (0..8).map(move |s| (v, s))) {
            let what = v.told(&book, seed);
            let near: Vec<f32> = what.places.iter().filter(|p| p.off < 30.0).map(|p| p.along).collect();
            longest += near.windows(2).map(|w| w[1] - w[0]).fold(0.0, f32::max) / 16.0;
        }
        longest
    };
    let (kept, left) = (gaps(9.0), gaps(500.0));
    assert!(kept < left, "at most {kept} m between two places on average, {left} where none are filled");
}

/// A landmark is seen, by a ray over the land alone, from about as much of the road as is said.
#[test]
fn a_landmark_is_in_sight_of_the_road_before_it() {
    let book = book();
    for (v, what) in tellings() {
        for p in what.places.iter().filter(|p| p.beat == Beat::Landmark) {
            let asked = book.pieces[book.piece(&p.piece).unwrap()].site.seen.unwrap();
            let said = p.why.iter().find_map(|w| if let Reason::Seen(v) = w { Some(*v) } else { None }).expect("seen");
            assert!(said >= asked.share);
            let top = [p.at[0], p.at[1] + asked.height * 0.85, p.at[2]];
            let (mut all, mut sees, mut along) = (0u32, 0u32, 0.0);
            for w in v.road.windows(2) {
                along += plane::distance(w[0], w[1]);
                if !(asked.before[0]..=asked.before[1]).contains(&(along - p.along).abs()) {
                    continue;
                }
                all += 1;
                let eye = [w[1][0], v.land.ground.height_at(w[1][0], w[1][1]) + 1.6, w[1][1]];
                let clear = (1..60).all(|k| {
                    let [x, y, z] = [0, 1, 2].map(|a| eye[a] + (top[a] - eye[a]) * k as f32 / 60.0);
                    v.land.ground.height_at(x, z) < y + 0.6
                });
                sees += clear as u32;
            }
            let share = sees as f32 / max(all as f32, 1.0);
            assert!(share >= said - 0.2, "{} is said to be seen from {said} of the road, is from {share}", p.piece);
        }
    }
}

/// What the road shows of a landmark is kept clear of what grows, for a stretch on end, and that costs the wood
/// little.
#[test]
fn a_landmark_is_shown_through_the_wood_once_what_hides_it_is_gone() {
    let (mut sights, mut went) = (0, 0);
    for (v, what) in tellings() {
        let landmarks = what.places.iter().enumerate().filter(|(_, p)| p.beat == Beat::Landmark);
        for (k, _) in landmarks {
            // To who walks on and to who walks back.
            assert_eq!(what.sights.iter().filter(|s| s.place == k).count(), 2, "{:?}", what.places[k]);
        }
        let mut growth = v.growth.clone();
        let hides = |growth: &Props, sight: &Sight| {
            let hides = |p: &&integra_terrain::Prop| {
                let layer = &growth.layers[p.layer as usize];
                let tall = layer.height * p.scale;
                tall > 1.3 && sight.hides([p.x, p.y, p.z], tall, layer.radius * p.scale, layer.canopy * p.scale)
            };
            growth.items.iter().filter(hides).count()
        };
        let before: usize = what.sights.iter().map(|s| hides(&growth, s)).sum();
        let felled = what.open(&mut growth);
        assert_eq!(growth.items.len() + felled, v.growth.items.len());
        assert!(felled <= before && (felled > 0) == (before > 0), "{felled} went of {before} in the way");
        for sight in &what.sights {
            assert_eq!(hides(&growth, sight), 0);
            // Nor does what stands at another place of the tale.
            let book = book();
            let before = |t: &&Thing| {
                let [wide, tall, deep] = book.things[&t.name].size.map(|v| v * t.scale);
                t.place != sight.place && tall > 1.3 && sight.hides(t.at, tall, min(wide, deep) * 0.5, 0.0)
            };
            assert_eq!(what.things.iter().find(before), None, "before {:?}", what.places[sight.place]);
            let [first, last] = [sight.from[0], sight.from[sight.from.len() - 1]];
            assert!((15.0..=30.0).contains(&plane::distance([first[0], first[2]], [last[0], last[2]])));
        }
        // What is left is found where it stands.
        let p = &growth.items[growth.items.len() / 2];
        assert!(growth.near(p.x, p.z, 0.5).any(|q| q == p));
        assert_eq!(what.open(&mut growth), 0, "nothing is left to go");
        (sights, went) = (sights + what.sights.len(), went + felled);
    }
    assert!(sights > 6 && went > 0, "{sights} sights, {went} plants gone");
}

#[test]
fn the_same_scene_is_told_the_same_way_and_other_seeds_other_ways() {
    let (v, book) = (&VALLEYS[0], book());
    let told: Vec<Composition> = (0..6).map(|s| v.told(&book, s)).collect();
    for (s, what) in told.iter().enumerate() {
        assert_eq!(*what, v.told(&book, s as u64));
        assert!(told[..s].iter().all(|o| o.things != what.things));
        let read: Composition = serde_json::from_str(&serde_json::to_string(what).unwrap()).unwrap();
        assert_eq!(read, *what);
    }
}

/// Bit for bit on every machine: the fingerprint of a telling on land of nothing but noise, along
/// a road of round numbers. It changes when the composer does, and with nothing else: write the new
/// one down.
#[test]
fn a_telling_is_the_same_to_the_bit_everywhere() {
    let recipe = json!({
        "name": "hills", "size": [160, 280], "cell": 1,
        "shape": { "base": 10, "layers": [{ "name": "hills", "noise": "fbm", "scale": 60, "octaves": 3, "amplitude": 8 }] },
        "zones": { "rules": [{ "name": "wood", "colors": ["#3b4a31", "#435236"] }] },
        "scatter": [{ "name": "tree", "model": "tree.json", "radius": 0.3, "canopy": 2.5, "height": 9, "spacing": 5, "density": { "wood": 0.02 } }]
    });
    let land = Land::shape(&Recipe::from_json(&recipe.to_string()).unwrap(), 7);
    let growth = land.scatter(&[]);
    let road = [[0.0, -130.0], [20.0, -70.0], [-10.0, 0.0], [15.0, 60.0], [0.0, 130.0]];
    let scene = Scene { land: &land, growth: &growth, road: &road, width: WIDTH, reserved: &[], words: &[] };
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut eat = |v: u32| hash = (hash ^ v as u64).wrapping_mul(0x0000_0100_0000_01b3);
    for seed in 0..4 {
        let what = compose(&scene, &book(), seed);
        assert!(what.places.len() > 4);
        for t in &what.things {
            t.name.bytes().for_each(|b| eat(b as u32));
            t.at.iter().chain([&t.turn, &t.scale]).for_each(|v| eat(v.to_bits()));
        }
        what.trails.iter().flat_map(|t| t.through.iter().flatten()).for_each(|v| eat(v.to_bits()));
        what.clear.iter().flatten().for_each(|v| eat(v.to_bits()));
        what.sights.iter().flat_map(|s| s.from.iter().flatten()).for_each(|v| eat(v.to_bits()));
    }
    assert_eq!(hash, 0xfbe2_cabb_bfa5_5b49, "{hash:#018x}");
}

/// A book is added to while its roads are walked: a piece no tale tells, and one a tale tells and
/// the land has no place for, move nothing.
#[test]
fn a_piece_added_to_the_book_moves_nothing_it_need_not() {
    let more = |tale: bool| {
        changed(|b| {
            let mut piece = b["pieces"][13].clone();
            piece["name"] = json!("a giant on a glacier");
            piece["site"]["niche"] = json!({ "height": [900, 901, 902, 903] });
            b["pieces"].as_array_mut().unwrap().insert(0, piece);
            if tale {
                for t in b["tales"].as_array_mut().unwrap() {
                    t["pieces"]["a giant on a glacier"] = json!(50);
                }
            }
        })
        .unwrap()
    };
    let (book, unsung, sung) = (book(), more(false), more(true));
    for (v, seed) in VALLEYS.iter().flat_map(|v| (0..5).map(move |s| (v, s))) {
        let was = v.told(&book, seed);
        assert_eq!(was, v.told(&unsung, seed));
        let is = v.told(&sung, seed);
        assert_eq!((&was.places, &was.things, &was.trails), (&is.places, &is.things, &is.trails));
        let why = is.missed.iter().find(|m| m.piece == "a giant on a glacier").map(|m| &m.why);
        assert_eq!(why, Some(&Miss::Niche));
    }
}

#[test]
fn what_cannot_stand_is_left_out_with_the_reason_why() {
    // One landmark changed so that no land would have it, in a book of that landmark alone.
    let missed = |change: &dyn Fn(&mut Value)| {
        let book = changed(|b| {
            b["pace"]["landmarks"] = json!([0, 1]);
            b["ways"]["tightrope"] = json!({ "width": 1, "grade": 0.0001 });
            for t in b["tales"].as_array_mut().unwrap() {
                let pieces = t["pieces"].as_object_mut().unwrap();
                pieces.retain(|name, _| name != "tower on a height" && name != "gate over the road");
                pieces.insert("sacred giant".into(), json!(1));
            }
            change(&mut b["pieces"][1]);
        })
        .unwrap();
        let what = VALLEYS[0].told(&book, 3);
        assert!(what.places.iter().all(|p| p.piece != "sacred giant"));
        what.missed.into_iter().find(|m| m.piece == "sacred giant").expect("it is told").why
    };
    assert_eq!(missed(&|p| p["site"]["road"] = json!([400, 500])), Miss::Ground);
    assert_eq!(missed(&|p| p["site"]["niche"] = json!({ "above": [500, 501, 502, 503] })), Miss::Niche);
    assert_eq!(missed(&|p| p["max_rise"] = json!(0.0001)), Miss::Level);
    let unseen = missed(&|p| p["site"]["seen"] = json!({ "height": 0.01, "before": [20, 200], "share": 0.5 }));
    assert_eq!(unseen, Miss::Unseen(0.0));
    let part = missed(&|p| p["parts"][1]["gap"] = json!(60));
    assert_eq!(part, Miss::Part("shrine".into()));
    assert_eq!(part.to_string(), "no room for its shrine");
    let way = missed(&|p| p["trail"] = json!("tightrope"));
    assert_eq!(way, Miss::Way);
}

#[test]
fn a_tale_is_told_only_on_the_roads_it_is_told_of() {
    let book = changed(|b| {
        b["tales"][0]["on"] = json!(["shrine"]);
        b["tales"][1]["on"] = json!(["shrine", "sawmill"]);
        b["tales"][2]["on"] = json!(["fort"]);
    })
    .unwrap();
    let v = &VALLEYS[0];
    let on = |words: &[&str]| compose(&Scene { words, ..v.scene() }, &book, 5);
    assert_eq!(on(&["sawmill", "harbour"]).tale.as_deref(), Some("woodsmen"));
    assert_eq!(on(&["fort"]).tale.as_deref(), Some("skirmish"));
    assert_eq!(on(&["harbour"]), Composition::default());
}

#[test]
fn scatter_keeps_off_what_is_kept_clear_either_way_it_is_told() {
    let (v, book) = (&VALLEYS[1], book());
    let what = v.told(&book, 2);
    let frame = v.land.frame();
    let mut grid = Grid::new(frame.nx, frame.nz, false);
    what.mark(frame, &mut grid);
    let discs: Vec<Clearing> = v.reserved.iter().copied().chain(what.clearings()).collect();
    for (props, slack) in [(v.land.scatter(&discs), 0.0), (v.land.scatter_avoiding(&v.reserved, &grid), 0.8)] {
        assert!(props.items.len() > 100);
        for (p, t) in props.items.iter().flat_map(|p| what.things.iter().map(move |t| (p, t))) {
            assert!(!covers(&book, t, [p.x, p.z], slack), "something grows in the {} at {:?}", t.name, t.at);
        }
    }
}

#[test]
fn a_things_turn_is_the_way_it_faces_and_a_spots_quarter() {
    let thing =
        |turn: f32| Thing { name: "hut".into(), place: 0, part: "house".into(), at: [0.0; 3], turn, scale: 1.0 };
    assert_eq!([0.0, 0.25, 0.5, 0.75, 0.98].map(|t| thing(t).quarter()), [0, 1, 2, 3, 0]);
    for (turn, [x, z]) in [(0.0, [0.0, 1.0]), (0.25, [1.0, 0.0]), (0.5, [0.0, -1.0]), (0.75, [-1.0, 0.0])] {
        let f = thing(turn).front();
        assert!((f[0] - x).abs() < 1e-6 && (f[1] - z).abs() < 1e-6, "{turn}: {f:?}");
    }
}

/// A coarser grid, and a road that comes in over the map's edge, crosses itself and has a point
/// twice: composed all the same, on the map.
#[test]
fn any_grid_and_any_road_will_do() {
    let (coarse, book) = (Valley::with(4, 2.0), book());
    assert!(coarse.told(&book, 1).places.len() > 4);
    let v = &VALLEYS[0];
    let [x0, z0, x1, z1] = v.land.frame().bounds();
    let mut road = vec![[x0 - 40.0, z0 - 20.0], [0.0, z0 + 60.0], [0.0, z0 + 60.0]];
    road.extend([[x1 - 30.0, 0.0], [0.0, 30.0], [x0 + 30.0, 0.0], [10.0, z0 + 100.0], [0.0, z1 + 30.0]]);
    for seed in 0..6 {
        let what = compose(&Scene { road: &road, ..v.scene() }, &book, seed);
        for t in &what.things {
            assert!(t.at[0] > x0 && t.at[0] < x1 && t.at[2] > z0 && t.at[2] < z1);
            assert!(t.at.iter().all(|v| v.is_finite()));
        }
    }
}

#[test]
fn a_road_of_no_length_has_no_tale() {
    let v = &VALLEYS[0];
    let one = [v.road[4]];
    assert_eq!(compose(&Scene { road: &one, ..v.scene() }, &book(), 1), Composition::default());
}

#[test]
fn a_book_that_makes_no_sense_is_refused_saying_what_and_where() {
    let refused = |change: &dyn Fn(&mut Value), says: &str| {
        let why = changed(change).expect_err(says);
        assert!(why.contains(says), "`{why}` does not say `{says}`");
    };
    refused(
        &|b| b["pieces"][0]["parts"][1]["things"] = json!({ "lamp": 1 }),
        "part `lanterns`: things names `lamp`, whose size",
    );
    refused(
        &|b| b["pieces"][0]["trail"] = json!("ladder"),
        "piece `tower on a height`: trail `ladder` is no way of the book's (`ways`: footpath, steps)",
    );
    refused(
        &|b| b["tales"][0]["pieces"]["ferry"] = json!(1),
        "tale `pilgrims` is told with `ferry`, which is no piece",
    );
    refused(&|b| b["tales"][1]["pieces"] = json!({ "rest house": 1 }), "tale `woodsmen` has too few landmark pieces");
    refused(
        &|b| {
            let tale = b["tales"][2]["pieces"].as_object_mut().unwrap();
            ["barricade", "broken cart", "fork sign"].iter().for_each(|p| drop(tale.remove(*p)));
        },
        "tale `skirmish` has too few wayside pieces: a road wants 5",
    );
    refused(
        &|b| b["pieces"][1]["site"]["seen"] = Value::Null,
        "piece `sacred giant` is a landmark that need not be seen",
    );
    refused(
        &|b| b["pieces"][3]["site"]["road"] = json!([14, 6]),
        "piece `wayside statues`: site.road must be [low, high]",
    );
    refused(
        &|b| b["pieces"][3]["site"]["niche"] = json!({ "moisture": [0.5, 0.2, 1, 1] }),
        "piece `wayside statues`: site.niche.moisture must be [from, full, until, to]",
    );
    refused(&|b| b["pieces"][3]["site"]["near"] = json!(["bend", "bend"]), "names the outside of a bend twice");
    refused(&|b| b["pieces"][3]["site"]["faces"] = json!("middle"), "site.faces is a way only a part may face");
    refused(&|b| b["pieces"][3]["parts"][0]["chance"] = json!(0.5), "first part `statues` is its heart");
    refused(&|b| b["pieces"][3]["parts"][1]["faces"] = json!("row"), "is laid along neither a row nor a trail");
    refused(
        &|b| b["pieces"][3]["parts"][2]["lay"] = json!({ "at": [9, 0] }),
        "reaches 9 m from the middle, outside the 3.5 m",
    );
    refused(
        &|b| b["pieces"][3]["parts"][2]["lay"] = json!({ "mouth": { "out": 2 } }),
        "is by the piece's trail, and it has none",
    );
    assert!(
        arched(json!({ "over": { "every": 0 } })).expect_err("no way apart").contains("lay.over.every must be over 0")
    );
    refused(
        &|b| b["pieces"][10]["parts"][1]["lay"] = json!({ "over": { "every": 4 } }),
        "is over the trail, and `lantern` does not span it (`spans`)",
    );
    refused(&|b| b["pace"]["quiet"] = json!(0), "pace.quiet must be over 0");
    refused(&|b| b["pace"]["calling"] = json!(1.5), "pace.calling");
    refused(
        &|b| b["pieces"][3]["parts"][0]["lay"] = json!({ "beside": { "part": "lantern", "distance": [0, 1] } }),
        "is beside `lantern`, which is no earlier part of its piece (none)",
    );
    refused(&|b| b["pieces"][3]["radius"] = json!(55), "radius is 55 m: at most 40");
    refused(&|b| b["pieces"][3]["name"] = json!("graves"), "the book has two pieces called `graves`");
    refused(&|b| b["pieces"][3]["parts"][1]["count"] = json!([4, 2]), "part `stone`: count must be [fewest, most]");
    refused(&|b| b["things"]["hut"]["size"] = json!([6, 0, 5]), "thing `hut`: size's height must be over 0");
    refused(&|b| b["pace"]["every"] = json!([0, 10]), "pace.every must be over 0");
    refused(&|b| b["tales"] = json!([]), "the book tells no tale");
    refused(&|b| b["pieces"][3]["sight"] = json!({}), "unknown field `sight`");
}
