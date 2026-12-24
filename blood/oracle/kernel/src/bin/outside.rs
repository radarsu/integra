//! What enters and leaves a world put through seeded uses: tools and their arguments, asks, inputs as
//! bytes, texts, and an outbox of letters and mirrored tables with a copy that hears them. What
//! `kernel/outside_golden_tests.blood` must reproduce. `DUMP=<section>` prints every line folded.
use bytemuck::{Pod, Zeroable};
use integra_kernel::mail::{self, Letter, Mirror};
use integra_kernel::tool::{self, Args};
use integra_kernel::words::clean;
use integra_kernel::*;
use integra_math::{hash::Fnv64, random::Rng};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

struct Fold { hash: Fnv64, name: &'static str, dump: bool, lines: u64 }
impl Fold {
    fn new(name: &'static str) -> Fold {
        Fold { hash: Fnv64::new(), name, dump: std::env::var("DUMP").is_ok_and(|s| s == name), lines: 0 }
    }
    fn text(&mut self, line: &str) {
        if self.dump { println!("{line}"); }
        self.lines += 1;
        self.hash.write(line.as_bytes());
        self.hash.write(b"\n");
    }
    fn bytes(&mut self, bytes: &[u8]) {
        if self.dump { println!("{}", bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()); }
        self.lines += 1;
        self.hash.write_u64(bytes.len() as u64);
        self.hash.write(bytes);
    }
    fn end(self) {
        say(format!("{} {} {:016x}", self.name, self.lines, self.hash.finish()));
    }
}

/// Said unless lines are dumped.
fn say(line: String) { if std::env::var("DUMP").is_err() { println!("{line}"); } }

fn pick<'a>(rng: &mut Rng, of: &[&'a str]) -> &'a str { of[rng.below(of.len() as u32) as usize] }

// ---- Tools ----

const VALUES: &[&str] = &[
    "null", "true", "false", "0", "1", "-1", "7", "2.5", "-0", "-0.0", "1e3", "1e300", "0.1", "5.0", "1000001", "1e400",
    "99999999999999999999", "18446744073709551615", "-9223372036854775808", "0.00001", "\"\"", "\"north\"", "\"old mill\"", "\"fire\"",
    "\"fire, ice,, earth \"", "\" \\u00a0fire\\u2003, \\tice\"", "\"añañañ\"", "\"\\n\\u0001\\\"\"", "[]", "[1]", "[\"fire\",\"ice\"]",
    "[\"fire\",3]", "[[1]]", "{}", "{\"b\":1,\"a\":2,\"a\":3}", "[4,5,12]", "[1.5,true]", "\"4,5\"",
];
const NAMES: &[&str] = &["place", "x", "y", "sky", "coins", "note", "skills", "kinds", "who", "all", "steps", "near", "far", "reset", "zzz"];

fn catalog() -> Vec<Tool> {
    let places = || ["north", "south", "old mill"].map(String::from).to_vec();
    vec![
        Tool::new("teleport", "you", "put a player somewhere")
            .on_actor()
            .param(Param::choice("place", "where", places()))
            .param(Param::number("x", "east, m", -512.0, 512.5).default(0.1))
            .param(Param::number("y", "up, m", 0.0, 1e16).optional())
            .param(Param::bool("sky", "from above \"high\"").default(false)),
        Tool::new("grant", "you", "coins for a player")
            .param(Param::integer("coins", "how many", -5, 1_000_000).default(10))
            .param(Param::text("note", "why\n", 8).optional()),
        Tool::new("plant", "world", "things of kinds")
            .param(Param::text("skills", "skill ids, in order", 6).list().default(vec!["fire"]))
            .param(Param::choice("kinds", "of what", ["fire", "ice", "earth"].map(String::from).to_vec()).list().optional())
            .param(Param::entity("who", "for whom"))
            .param(Param::entity("all", "and these").list().optional().suggest("grant", json!({ "note": "a", "coins": 3 })))
            .param(Param::integer("steps", "counts", 0, 5).list().optional()),
        Tool::numbers("lens", "view", "the lens", &[("near", "nearest, m", 0.01, 10.0), ("far", "farthest, m", 10.0, 1e6)]),
        Tool::new("rest", "world", "nothing at all"),
    ]
}

fn args_text(rng: &mut Rng) -> String {
    match rng.below(14) {
        0 => "null".into(),
        1 => "[1]".into(),
        2 => String::new(),
        3 => "{\"x\":1,}".into(),
        4 => "5 ".into(),
        5 => "\"x\\u00e9\"".into(),
        _ => {
            let fields: Vec<String> =
                (0..rng.below(5)).map(|_| format!("\"{}\":{}", pick(rng, NAMES), pick(rng, VALUES))).collect();
            format!("{{{}}}", fields.join(","))
        }
    }
}

/// A mistake in the JSON itself is said in the parser's own words: the rest is what is compared.
fn mistake(why: String) -> String {
    why.split_once("arguments are not JSON").map_or(why.clone(), |(before, _)| format!("{before}arguments are not JSON"))
}

fn uses() {
    let tools = catalog();
    let mut fold = Fold::new("catalog");
    fold.text(&tool::describe(&tools).to_string());
    fold.end();
    let mut fold = Fold::new("uses");
    let mut rng = Rng::seeded(11);
    let mut taken = 0;
    for _ in 0..30_000 {
        let name = pick(&mut rng, &["teleport", "grant", "plant", "lens", "rest", "fly"]);
        let actor = (rng.below(3) > 0).then(|| ActorId(rng.below(9)));
        let op = Op { actor, tool: name.into(), args: args_text(&mut rng) };
        match op.check(&tools) {
            Err(why) => fold.text(&mistake(why)),
            Ok(args) => {
                taken += 1;
                fold.text(&args.to_json().to_string());
                read(&args, pick(&mut rng, NAMES), &mut fold);
            }
        }
    }
    let empty: Vec<Tool> = Vec::new();
    fold.text(&Op { actor: None, tool: "x".into(), args: String::new() }.check(&empty).unwrap_err());
    say(format!("taken {taken}"));
    fold.end();
}

fn said<T>(fold: &mut Fold, read: Result<T, String>, show: impl Fn(T) -> String) {
    match read { Ok(v) => fold.text(&show(v)), Err(why) => fold.text(&why) }
}

fn read(args: &Args, name: &str, fold: &mut Fold) {
    said(fold, args.text(name), |t| t.into());
    said(fold, args.number(name), |x| format!("{:016x}", x.to_bits()));
    said(fold, args.whole::<i64>(name), |x| x.to_string());
    said(fold, args.flag(name), |x| x.to_string());
    said(fold, args.entity(name), |x| x.0.to_string());
    said(fold, args.list(name), |x| x.join("|"));
}

// ---- Texts ----

const CHARS: &[char] = &[
    'a', 'b', 'Z', ' ', ' ', '\t', '\n', '\0', 'ñ', '→', '😀', '\u{202e}', '\u{2066}', '\u{a0}', '\u{85}', '\u{7f}', '\u{3000}', '\u{200b}',
    '\u{feff}', '\u{ad}', '\u{2028}', '\u{1680}', '\u{9f}', '\u{180e}',
];

fn texts() {
    let mut fold = Fold::new("texts");
    let mut rng = Rng::seeded(5);
    for _ in 0..20_000 {
        let text: String = (0..rng.below(24)).map(|_| CHARS[rng.below(CHARS.len() as u32) as usize]).collect();
        fold.text(&clean(&text, rng.below(40) as usize));
        fold.bytes(&Text::<8>::new(&text).0);
        let kept = Text::<24>::new(&text);
        fold.text(kept.as_str());
        fold.text(&serde_json::to_string(&kept).unwrap());
        let mut raw = [0u8; 16];
        for b in &mut raw { *b = [0x61, 0xc3, 0xb1, 0xe2, 0x86, 0x92, 0xf0, 0x9f, 0x98, 0x80, 0xed, 0xa0, 0xff, 0xc0, 0x20, 0][rng.below(16) as usize]; }
        fold.text(Text::<16>(raw).as_str());
        fold.text(&json!(text).to_string());
    }
    fold.end();
}

// ---- Asks ----

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum OutTrade { Buy { what: u32, for_price: u16 }, Give { to: EntityId, name: String, tags: Vec<u8>, maybe: Option<i16> }, Leave, Say(String), Pair(u8, f32), Turn(OutTurn) }
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct OutTurn { by: f32, far: i64, now: bool }
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
enum OutShort { Coins { needs: u32 }, Shut }

impl Ask for OutTrade {
    const NAME: &'static str = "out.Trade";
    type Refused = OutShort;
    fn carry_out(self, world: &mut World, who: EntityId) -> Result<(), OutShort> {
        match self {
            OutTrade::Buy { for_price, .. } => {
                let mut stall = *world.get::<Stall>(who).ok_or(OutShort::Shut)?;
                if u32::from(for_price) > stall.coins { return Err(OutShort::Coins { needs: u32::from(for_price) - stall.coins }); }
                stall.coins -= u32::from(for_price);
                world.insert(who, stall);
            }
            OutTrade::Give { to, name, .. } => { world.send(&name, Word { about: to, n: 3, pad: 0, more: [9; 5] }); }
            OutTrade::Leave => return Err(OutShort::Shut),
            OutTrade::Say(words) => world.amend::<Stall>(who, |s| s.heard = s.heard.wrapping_add(words.len() as u32)).then_some(()).ok_or(OutShort::Shut)?,
            OutTrade::Pair(..) | OutTrade::Turn(_) => {}
        }
        Ok(())
    }
}

const FIELDS: &[&str] = &["what", "for_price", "to", "name", "tags", "maybe", "by", "far", "now", "x"];
const PARTS: &[&str] = &[
    "null", "true", "0", "7", "300", "-1", "70000", "2.5", "-0", "1e3", "5000000000", "18446744073709551615", "\"\"", "\"p1\"", "\"ñ\\n\"", "[]",
    "[1,2]", "[1,300]", "[\"a\"]", "{}", "[7,2.5]", "[7]", "[7,1,2]", "{\"by\":0.1,\"far\":-3,\"now\":true}", "{\"by\":1,\"far\":3}", "-40000", "0.1", "1e39",
    "[0.5,-3,false]", "[0.5,-3]",
];

fn ask_text(rng: &mut Rng) -> String {
    if rng.below(6) == 0 { return pick(rng, &["\"Leave\"", "\"Buy\"", "\"Steal\"", "7", "null", "[]", "{}", "{\"Leave\":null,\"Buy\":1}", "true", "\"Say\""]).into(); }
    let name = pick(rng, &["Buy", "Give", "Give", "Leave", "Say", "Pair", "Turn", "Steal"]);
    if rng.below(3) == 0 { return format!("{{\"{name}\":{}}}", pick(rng, PARTS)); }
    let fields: Vec<&str> = match (name, rng.below(4)) {
        ("Buy", 1..) => vec!["what", "for_price"],
        ("Give", 1..) => vec!["to", "name", "tags", "maybe"],
        ("Turn", 1..) => vec!["by", "far", "now"],
        _ => (0..rng.below(4)).map(|_| pick(rng, FIELDS)).collect(),
    };
    let fields: Vec<String> = fields.iter().map(|f| {
        let good = match *f { "what" | "for_price" => "7", "to" | "maybe" => "null", "name" => "\"p1\"", "tags" => "[1,2]", "by" => "0.1", "far" => "-1", _ => "true" };
        format!("\"{f}\":{}", if rng.below(5) == 0 { pick(rng, PARTS) } else { good })
    }).collect();
    format!("{{\"{name}\":{{{}}}}}", fields.join(","))
}

fn asks() {
    let schema = Out::schema();
    let info = &schema.asks()[0];
    let mut fold = Fold::new("asks");
    let mut rng = Rng::seeded(23);
    let mut bends = Rng::seeded(24);
    let mut good = 0;
    fold.text(&schema.describe_asks().to_string());
    for _ in 0..30_000 {
        let value: Value = serde_json::from_str(&ask_text(&mut rng)).unwrap();
        match info.parse(1, &value) {
            Ok(asked) => {
                good += 1;
                fold.bytes(&asked.body);
                fold.text(&info.json(&asked.body).to_string());
                let mut bent = asked.body.clone();
                let at = bends.below(bent.len() as u32) as usize;
                bent[at] = bends.next_u64() as u8;
                fold.text(&info.json(&bent).to_string());
            }
            Err(why) => fold.text(&why),
        }
    }
    say(format!("good {good}"));
    fold.end();
}

// ---- Inputs as bytes ----

fn random_input(rng: &mut Rng) -> TickInput<Press> {
    let mut input = TickInput::new(rng.next_u64() >> rng.below(64));
    let word = |rng: &mut Rng| pick(rng, &["", "a", "ñandú", "place-1", "→"]).to_string();
    for _ in 0..rng.below(4) {
        let actor = ActorId(rng.next_u64() as u32 >> rng.below(32));
        let event = match rng.below(6) {
            0 => {
                let mut profile = Profile::NONE;
                if rng.below(2) == 0 { profile.0[..8].copy_from_slice(&rng.next_u64().to_le_bytes()); }
                Event::Join {
                    actor, identity: rng.next_u64(), name: word(rng), arrival: rng.next_u64() >> 40, profile,
                    record: Record((0..rng.below(5)).map(|_| rng.next_u64() as u8).collect()),
                    origin: Origin { region: rng.below(9) as u16, latitude: rng.next_u64() as i16, longitude: rng.next_u64() as i16 },
                    provisional: rng.below(2) == 0,
                }
            }
            1 => Event::Leave(actor),
            2 => Event::Say { actor, name: word(rng), text: word(rng) },
            3 => Event::Message { from: word(rng), body: (0..rng.below(200)).map(|_| rng.next_u64() as u8).collect() },
            4 => Event::Time { unix: rng.next_u64() >> 32 },
            _ => Event::Forget { identity: rng.next_u64() },
        };
        input.events.push(event);
    }
    for _ in 0..rng.below(3) { input.ops.push(Op { actor: (rng.below(2) == 0).then_some(ActorId(3)), tool: word(rng), args: word(rng) }); }
    for _ in 0..rng.below(4) { input.set_command(ActorId(rng.below(400)), Press { buttons: rng.next_u64() as u32, turn: rng.range(-1.0, 1.0) }); }
    for _ in 0..rng.below(3) { input.ask(ActorId(rng.below(4)), &OutTrade::Say(word(rng))); }
    input
}

fn inputs() {
    let mut fold = Fold::new("inputs");
    let mut rng = Rng::seeded(31);
    let mut read = 0;
    for _ in 0..5_000 {
        let input = random_input(&mut rng);
        let bytes = postcard::to_allocvec(&input).unwrap();
        fold.bytes(&bytes);
        fold.text(&serde_json::to_string(&input).unwrap());
        let mut bent = bytes.clone();
        let at = rng.below(bent.len() as u32) as usize;
        bent[at] = rng.next_u64() as u8;
        match postcard::take_from_bytes::<TickInput<Press>>(&bent) {
            Ok((input, [])) => { read += 1; fold.bytes(&postcard::to_allocvec(&input).unwrap()) }
            _ => fold.text("no input"),
        }
    }
    say(format!("read {read}"));
    fold.end();
}

// ---- What a driver is told ----

fn told<T: Serialize>(fold: &mut Fold, x: &T) {
    fold.text(&serde_json::to_string(x).unwrap());
    fold.bytes(&postcard::to_allocvec(x).unwrap());
}

fn reports() {
    let mut fold = Fold::new("reports");
    let mut rng = Rng::seeded(47);
    let texts = ["", "a", "né\n", "old mill", "\"p0\""];
    for _ in 0..2_000 {
        let r = &mut rng;
        let actor = ActorId(r.below(400));
        told(&mut fold, &match r.below(3) {
            0 => Admission::Home,
            1 => Admission::Open { vacancies: r.below(300) },
            _ => Admission::Closed,
        });
        told(&mut fold, &Epoch(r.next_u64() >> r.below(64)));
        told(&mut fold, &hosting::Departure { actor, to: pick(r, &texts).into(), arrival: r.next_u64() });
        told(&mut fold, &hosting::Instance { level: pick(r, &texts).into(), seed: r.next_u64() >> r.below(64), keep: r.below(2) == 0 });
        told(&mut fold, &Message { to: pick(r, &texts).into(), body: (0..r.below(6)).map(|_| r.next_u64() as u8).collect() });
        told(&mut fold, &Watching { delay: r.below(900) as u64, lead: r.below(200) as u64, tail: r.below(200) as u64 });
        let participants = (0..r.below(4))
            .map(|_| Participant { actor: ActorId(r.below(400)), identity: r.next_u64(), name: pick(r, &texts).into(), side: r.below(3) as u64 })
            .collect();
        told(&mut fold, &Episode {
            id: r.next_u64() >> 40, started: r.below(9999) as u64, last: r.below(9999) as u64, participants,
            keep: r.below(2) == 0, notable: r.below(2) == 0, about: pick(r, &texts).into(),
        });
        let values: Vec<i64> = (0..r.below(7)).map(|_| r.next_u64() as i64 >> r.below(64)).collect();
        let entity = if r.below(4) == 0 { EntityId::NONE } else { EntityId(r.next_u64() >> 20) };
        let mut fact = Fact { kind: r.below(99), _pad: 0, identity: r.next_u64(), entity, values: [0; 6] };
        fact.values[..values.len()].copy_from_slice(&values);
        fold.text(&serde_json::to_string(&fact).unwrap());
        fold.text(&serde_json::to_string(&Whereabouts {
            identity: r.next_u64(), position: [r.range(-900.0, 900.0), r.range(0.0, 9.0), 1.5], doing: r.below(8), away: r.below(9) as i32 - 1,
        }).unwrap());
    }
    fold.end();
}

// ---- A world and its outbox ----

macro_rules! plain {
    ($name:ident, $text:literal, { $($field:ident: $ty:ty),* }) => {
        #[repr(C)]
        #[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
        struct $name { $($field: $ty),* }
        impl Component for $name { const NAME: &'static str = $text; }
    };
}
plain!(Stall, "out.Stall", { of: u32, coins: u32, heard: u32 });
plain!(Score, "out.Score", { id: u64, points: u32, name: u32 });
plain!(Serial, "out.Serial", { n: u32, hour: u32 });
plain!(Heard, "out.Heard", { sum: u64, pages: u64 });

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
struct Press { buttons: u32, turn: f32 }

macro_rules! letter {
    ($name:ident, $text:literal, $patient:literal, $merges:literal, { $($field:ident: $ty:ty),* }, $body:ty, |$l:ident, $w:ident| $says:expr) => {
        #[repr(C)]
        #[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
        struct $name { $($field: $ty),* }
        impl Letter for $name {
            const NAME: &'static str = $text;
            type Body = $body;
            const PATIENT: bool = $patient;
            const MERGES: bool = $merges;
            fn body(&self, $w: &World) -> Option<$body> { let $l = self; $says }
        }
    };
}
letter!(Note, "out.Note", false, true, { n: u32 }, (u32, u32), |l, w| (l.n % 7 != 5).then(|| (l.n, w.resource::<Serial>().n)));
letter!(Word, "out.Word", false, true, { about: EntityId, n: u32, pad: u32, more: [u64; 5] }, (EntityId, u32, String), |l, w| Some((l.about, l.n, format!("{} of \"{}\"\n", l.more[0], w.count::<Score>()))));
letter!(Nudge, "out.Nudge", true, true, { n: u64 }, u64, |l, _w| Some(l.n));
letter!(Tally, "out.Tally", false, false, { n: u32 }, u32, |l, _w| Some(l.n));

struct Scores;
impl Mirror for Scores {
    const NAME: &'static str = "out.Scores";
    type Row = (u64, u32, String);
    type Head = u32;
    type Of = (Score, Serial);
    fn key(row: &Self::Row) -> u64 { row.0 }
    fn rows(world: &World) -> Vec<Self::Row> { world.iter::<Score>().map(|(_, s)| (s.id, s.points, "ñ".repeat(s.name as usize))).collect() }
    fn head(world: &World) -> u32 { world.resource::<Serial>().n }
}
struct Hourly;
impl Mirror for Hourly {
    const NAME: &'static str = "out.Hourly";
    type Row = (u64, u32);
    type Head = ();
    type Of = (Score,);
    fn key(row: &Self::Row) -> u64 { row.0 }
    fn rows(world: &World) -> Vec<Self::Row> { world.iter::<Score>().map(|(_, s)| (s.id / 2, world.resource::<Serial>().hour)).collect() }
    fn head(_: &World) {}
    fn epoch(world: &World) -> u64 { u64::from(world.resource::<Serial>().hour) }
}

/// Take what the other place sent.
fn hear(world: &mut World, input: &TickInput<Press>) {
    let mut heard = *world.resource::<Heard>();
    for (_, (n, serial)) in mail::received::<Note, _>(input) { heard.sum = heard.sum.wrapping_mul(31).wrapping_add(u64::from(n + serial)); }
    for (from, page) in mail::pages::<Scores, _>(input) {
        assert_eq!(from, "table");
        heard.pages += 1;
        let now = page.keep::<Score>(world, |s| s.id, |row, held| match (row, held) {
            (Some((id, points, name)), _) => Some(Score { id: *id, points: *points, name: (name.len() / 2) as u32 }),
            (None, Some(h)) if h.id % 50 == 0 => Some(*h),
            (None, _) => None,
        });
        for e in now { heard.sum = heard.sum.wrapping_mul(31).wrapping_add(e.map_or(7, |e| e.0)); }
    }
    world.insert_resource(heard);
}

fn stall_of(world: &World, actor: ActorId) -> Option<EntityId> { world.iter::<Stall>().find(|(_, s)| s.of == actor.0).map(|(e, _)| e) }

fn grant(world: &mut World, actor: Option<ActorId>, args: &Args) -> Result<Value, String> {
    let who = actor.and_then(|a| stall_of(world, a)).ok_or("nobody to grant to")?;
    let coins: i64 = args.whole("coins")?;
    let mut stall = *world.get::<Stall>(who).unwrap();
    stall.coins = stall.coins.saturating_add_signed(coins as i32);
    world.insert(who, stall);
    Ok(json!({ "coins": stall.coins, "note": args.maybe_text("note") }))
}

fn go(world: &mut World, actor: Option<ActorId>, args: &Args) -> Result<Value, String> {
    let actor = actor.unwrap();
    let who = stall_of(world, actor).ok_or("no stall")?;
    world.depart(who, actor, args.text("place")?, 1 + actor.0 as u64);
    Ok(Value::Null)
}

fn plugin(rules: &mut Rules<Press>) {
    rules.component::<Stall>(View::Always).component::<Score>(View::Always).component::<Serial>(View::Always);
    rules.component::<Heard>(View::Always).component::<Departing>(View::Always);
    rules.letter::<Note>().letter::<Word>().letter::<Nudge>().letter::<Tally>().mirror::<Scores>().mirror::<Hourly>();
    rules.askers(stall_of).ask::<OutTrade>();
    rules.system("hear", hear);
    let mut tools = catalog().into_iter();
    rules.tool(tools.next().unwrap(), go).tool(tools.next().unwrap(), grant);
}

struct Out;
impl Game for Out {
    type Command = Press;
    const NAME: &'static str = "out";
    const TICK_HZ: u32 = 30;
    fn schema() -> Schema { Rules::of(&[plugin]).schema() }
    fn schedule() -> Schedule<Press> { Rules::of(&[plugin]).schedule() }
    fn init(w: &mut World, _: u64) {
        w.insert_resource(Serial { n: 1, hour: 0 });
        w.insert_resource(Heard::default());
        for of in 1..4 { let e = w.spawn(); w.insert(e, Stall { of, coins: 500, heard: 0 }); }
    }
    fn last_commands(_: &World) -> Vec<ActorCommand<Press>> { Vec::new() }
    fn bot(_: ActorId, _: u64) -> Box<dyn Bot<Press>> { unimplemented!() }
    fn tools() -> Vec<Tool> { Rules::of(&[plugin]).tools().into_iter().map(|(t, _)| t).collect() }
    fn apply(w: &mut World, actor: Option<ActorId>, tool: &str, args: &Args) -> Result<Value, String> {
        Rules::of(&[plugin]).tools().iter().find(|(t, _)| t.name == tool).unwrap().1(w, actor, args)
    }
}

/// What happens to the table's world between two ticks.
fn meddle(w: &mut World, rng: &mut Rng, fold: &mut Fold) {
    let place = |rng: &mut Rng| format!("p{}", rng.below(4));
    for _ in 0..rng.below(5) {
        let done = match rng.below(12) {
            0 => u64::from(w.send(&place(rng), Note { n: rng.below(9) })),
            1 => u64::from(w.send(&place(rng), Nudge { n: rng.below(5).into() })),
            2 => u64::from(w.send(&place(rng), Tally { n: rng.below(2) })),
            3 => u64::from(w.send(&place(rng), Word { about: EntityId(rng.below(3).into()), n: rng.below(2), pad: 0, more: [rng.below(3).into(); 5] })),
            4 | 5 => { w.sweep::<Scores>(&place(rng)); 0 }
            6 => { if rng.below(4) == 0 { for n in 0..90 { w.sweep::<Hourly>(&format!("q{n}")); } } else { w.sweep::<Hourly>(&place(rng)); } 1 }
            7 => { let n = rng.below(9); w.withdraw::<Note>(|l| l.n == n) as u64 }
            8 => { for _ in 0..rng.below(40) { let e = w.spawn(); w.insert(e, Score { id: rng.below(900).into(), points: rng.below(5000), name: rng.below(40) }); } 0 }
            9 => {
                let ids: Vec<EntityId> = w.iter::<Score>().map(|(e, _)| e).collect();
                if !ids.is_empty() { for _ in 0..rng.below(12) { w.despawn(ids[rng.below(ids.len() as u32) as usize]); } }
                w.count::<Score>() as u64
            }
            10 => { let s = w.resource_mut::<Serial>(); if rng.below(2) == 0 { s.n += 1 } else { s.hour += 1 } 0 }
            _ => { let from = rng.below(1000); (0..rng.below(100)).map(|n| u64::from(w.send("p0", Note { n: from + n }))).sum() }
        };
        fold.hash.write_u64(done);
    }
}

fn history() {
    say(format!("fingerprint {:016x}", Out::schema().fingerprint()));
    say(format!("steps {}", Out::schedule().systems().iter().map(|s| s.name).collect::<Vec<_>>().join(" ")));
    let (mut sent_fold, mut worlds, mut copies) = (Fold::new("sent"), Fold::new("worlds"), Fold::new("copies"));
    let mut table = Partition::<Out>::new(0);
    let mut copy = Partition::<Out>::new(0);
    let mut rng = Rng::seeded(99);
    let mut heard: Vec<Event> = Vec::new();
    let mut total = 0;
    for t in 0..1500u64 {
        meddle(table.world_mut(), &mut rng, &mut sent_fold);
        let mut input = TickInput::new(t);
        for _ in 0..rng.below(3) {
            let value: Value = serde_json::from_str(&ask_text(&mut rng)).unwrap();
            let (serial, actor) = (rng.below(9), ActorId(1 + rng.below(4)));
            if let Ok(asked) = Out::schema().asks()[0].parse(serial, &value) { input.add_ask(actor, asked); }
        }
        for _ in 0..rng.below(2) {
            let tool = pick(&mut rng, &["teleport", "grant", "grant", "fly"]).to_string();
            let args = if rng.below(2) == 0 { args_text(&mut rng) } else { format!("{{\"{}\":{}}}", if tool == "grant" { "coins" } else { "place" }, if tool == "grant" { "-3" } else { "\"old mill\"" }) };
            input.ops.push(Op { actor: (rng.below(5) > 0).then(|| ActorId(1 + rng.below(4))), tool, args });
        }
        for what in table.step_reporting(&input) {
            match what { Ok(v) => worlds.text(&v.to_string()), Err(why) => worlds.text(&mistake(why)) }
        }
        let sent = mail::messages(table.world());
        total += sent.len();
        for m in &sent { sent_fold.text(&m.to); sent_fold.bytes(&m.body); }
        for d in departing::departures(table.world()) { worlds.text(&serde_json::to_string(&d).unwrap()); }
        for (who, done) in table.world().answers::<OutTrade>() { worlds.text(&format!("{} {}", who.0, serde_json::to_string(&done.err()).unwrap())); }
        worlds.text(&format!("{:016x} {}", table.world().state_hash().0, mail::waiting(table.world())));
        let mut input = TickInput::new(t);
        input.events = std::mem::take(&mut heard);
        copy.step_reporting(&input);
        copies.text(&format!("{:016x}", copy.world().state_hash().0));
        heard = sent.into_iter().filter(|m| m.to == "p0").map(|m| Event::Message { from: "table".into(), body: m.body }).collect();
        // A world read back from storage sends on as it would have.
        if t % 97 == 96 { table = Partition::from_snapshot(table.world().snapshot().as_bytes()).unwrap(); }
    }
    say(format!("total {total} sweeping {} waiting {}", mail::sweeping::<Hourly>(table.world()).len(), mail::waiting(table.world())));
    for page in mail::lap::<Scores>(table.world()) { sent_fold.bytes(&page); }
    let heard = copy.world().resource::<Heard>();
    say(format!("heard {} {:016x}", heard.pages, heard.sum));
    sent_fold.end();
    worlds.end();
    copies.end();
}

fn main() {
    uses();
    texts();
    asks();
    inputs();
    history();
    reports();
}
