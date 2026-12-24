//! The toy played by a seeded crowd: what `toy/golden_tests.blood` must reproduce.
use integra_kernel::*;
use integra_math::{hash::Fnv64, random::Rng};
use integra_toy::*;

const TICKS: u64 = 3000;

/// What reaches the world at `tick`: joins, leaves, words, commands and gifts.
fn input(r: &mut Rng, tick: u64) -> TickInput<Press> {
    let mut input = TickInput::new(tick);
    let words = ["mark", "home", "away", "go", "relay", "heard", "tally", "soon", "later", "fight", "peace", "hum"];
    match r.below(12) {
        0 | 1 => input.events.push(Event::Join {
            actor: ActorId(r.below(9)),
            identity: r.below(12) as u64,
            name: String::new(),
            arrival: r.below(3) as u64,
            profile: Profile::NONE,
            record: if r.below(2) == 0 { Record::default() } else { Record((r.below(50) as u64).to_le_bytes().to_vec()) },
            origin: Origin::default(),
            provisional: false,
        }),
        2 => input.events.push(Event::Leave(ActorId(r.below(9)))),
        3 | 4 => {
            let word = words[r.below(12) as usize];
            let n = if word == "heard" { r.below(10) } else { r.below(200) };
            let body = if r.below(4) == 0 { word.to_string() } else { format!("{word} {n}") };
            // A digit after the last for ever is past what a number holds.
            if word != "heard" || tick < 60 {
                input.events.push(Event::Message { from: "elsewhere".into(), body: body.into_bytes() });
            }
        }
        _ => {}
    }
    for actor in 0..9 {
        if r.below(3) == 0 {
            let press = Press { buttons: if r.below(2) == 0 { 0 } else { r.below(128) }, arg: r.below(150) };
            input.set_command(ActorId(actor), press);
        }
        if r.below(9) == 0 {
            let gift = Gift { to: r.below(9), presses: r.below(4) as u64 };
            input.ask(ActorId(actor), &gift);
        }
    }
    input
}

fn main() {
    let layout = Toy::schema().fingerprint();
    println!("fingerprint  {layout:016x}");
    let (mut worlds, mut told, mut said) = (Fnv64::new(), Fnv64::new(), Fnv64::new());
    let mut rng = Rng::seeded(4);
    let mut game = Partition::<Toy>::from_level(LEVEL, 3).unwrap();
    game.keep_notes(Notes::new());
    for tick in 0..TICKS {
        let mut input = input(&mut rng, tick);
        if tick % 7 == 0 {
            let mut bot = Toy::bot(ActorId(20), tick);
            input.set_command(ActorId(20), bot.think(game.world(), ActorId(20)));
        }
        game.step(&input);
        let w = game.world();
        worlds.write(w.snapshot().as_bytes());
        worlds.write_u64(w.state_hash().0);
        for signal in w.signals().iter() {
            let answer = signal.get::<Answered>(w.schema()).unwrap();
            told.write_u64(signal.key.ordinal as u64);
            told.write(format!("{:?} {:?};", answer.who, answer.of::<Gift>().unwrap()).as_bytes());
        }
        for d in Toy::departures(w) { told.write(format!("{} {} {};", d.actor.0, d.to, d.arrival).as_bytes()); }
        for m in Toy::messages(w) { told.write(m.to.as_bytes()); told.write(&m.body); }
        for (identity, record) in Toy::records(w) { told.write_u64(identity); told.write(&record.0); }
        for home in Toy::homes(w) { told.write_u64(home); }
        for name in Toy::soon(w) { told.write(name.as_bytes()); }
        for c in Toy::last_commands(w) { told.write(format!("{} {} {};", c.actor.0, c.command.buttons, c.command.arg).as_bytes()); }
        told.write(Toy::listing(w).to_string().as_bytes());
        told.write(Toy::summary(w).to_string().as_bytes());
        told.write(serde_json::to_string(&Toy::episodes(w)).unwrap().as_bytes());
        let stalled = Toy::stalled(Press { buttons: tick as u32, arg: 4 });
        let both = Toy::coalesce(stalled, Press { buttons: 2, arg: tick as u32 });
        told.write(format!("{} {}", both.buttons, both.arg).as_bytes());
    }
    for n in game.notes().unwrap().all() {
        said.write(format!("{} {} {} {} {};", n.entity.0, n.topic, n.text, n.from, n.to).as_bytes());
    }
    for name in ["battle-7", "battle-100", "kept-100", "kept-99", "kept", "shed-3", "battle-x", "-1"] {
        said.write(serde_json::to_string(&Toy::instance(name).map(|i| (i.level, i.seed, i.keep))).unwrap().as_bytes());
    }
    for seed in [0, 7, 8, 123_456_789] { 
        let (name, look) = Toy::newcomer(seed).unwrap();
        said.write(format!("{name} {}", look.0[0]).as_bytes());
    }
    println!("worlds       {:016x}", worlds.finish());
    println!("told         {:016x}", told.finish());
    println!("said         {:016x}", said.finish());
}
