//! The timeline by the tick, on a small moveset written as a file would write it.

use serde_json::json;

use super::*;

const WORDS: Vocabulary<'static> = Vocabulary {
    tags: &["striking", "armor", "charging"],
    inputs: &["primary", "secondary"],
    tempos: &["startup", "gap", "window", "least"],
};

/// What these tests read of a hit beside its shape and knock.
#[derive(serde::Deserialize, Debug, Default, PartialEq, Clone)]
#[serde(default, deny_unknown_fields)]
struct Extra {
    impact: Option<u32>,
}

fn set() -> Moveset<Extra> {
    let file = json!({
        "openers": { "primary": "cut", "secondary": "focus" },
        "link": { "ticks": 20, "tempo": "window" },
        "moves": [
            { "name": "cut",
              "phases": [ { "name": "startup", "ticks": { "ticks": 6, "tempo": "startup" }, "tags": ["striking"] },
                          { "name": "recovery", "ticks": { "ticks": 10, "tempo": "gap" } } ],
              "hits": [ { "at": { "phase": "startup", "end": 0 }, "shape": { "sector": { "reach": 1.0, "spread": 0.5 } }, "push": 1.0 } ],
              "cues": [ { "at": { "phase": "startup" }, "name": "swing" } ],
              "cancel": { "phase": "recovery", "from": { "ticks": 4, "tempo": "gap" } },
              "buffer": { "from": { "phase": "startup", "share": 0.5 }, "near": 3 },
              "then": { "primary": "last" },
              "holds": [ { "input": "primary", "after": { "ticks": 4, "tempo": "least" }, "into": "focus" } ] },
            { "name": "last",
              "phases": [ { "name": "startup", "ticks": 8, "tags": ["striking", "armor"] },
                          { "name": "recovery", "ticks": 12 } ],
              "hits": [ { "at": { "phase": "startup", "end": 0 }, "impact": 9 } ],
              "buffer": { "near": 3, "forfeit": true } },
            { "name": "focus",
              "phases": [ { "name": "charge", "held": true, "tags": ["armor", "charging"] },
                          { "name": "release", "ticks": 3, "tags": ["armor"] },
                          { "name": "recovery", "ticks": 5 } ],
              "hits": [ { "at": { "phase": "release", "end": 0 } } ],
              "charge": { "phase": "charge", "full": 10, "least": 4, "keep": 6 } },
            { "name": "instant",
              "phases": [ { "name": "loose", "ticks": 0 }, { "name": "recovery", "ticks": 4 } ],
              "hits": [ { "at": { "phase": "loose" } } ] }
        ]
    });
    Moveset::parse(&file, &WORDS).expect("a moveset")
}

#[test]
fn a_file_past_what_a_move_or_a_step_tells_apart_is_refused_by_name() {
    let still = |name: String| json!({ "name": name, "phases": [{ "name": "p", "ticks": 1 }] });
    // The 300th move is itself, not the 44th.
    let moves: Vec<_> = (0..300).map(|i| still(format!("m{i}"))).collect();
    let many = Moveset::<Extra>::parse(&json!({ "openers": { "primary": "m299" }, "moves": moves }), &WORDS).unwrap();
    assert_eq!(many.opener(0), Some(299));
    let bad = |with: serde_json::Value| {
        let mut one = still("x".into());
        one.as_object_mut().unwrap().extend(with.as_object().unwrap().clone());
        Moveset::<Extra>::parse(&json!({ "moves": [one] }), &WORDS).err()
    };
    let hits = |n: usize| json!({ "hits": vec![json!({ "at": { "phase": "p" } }); n] });
    let cues = |n: usize| json!({ "cues": vec![json!({ "at": { "phase": "p" }, "name": "c" }); n] });
    assert_eq!((bad(hits(32)), bad(cues(32))), (None, None));
    assert!(bad(hits(33)).unwrap().contains("32 hits") && bad(cues(33)).unwrap().contains("32 cues"));
    let group = |group: u8| json!({ "hits": [{ "at": { "phase": "p" }, "group": group }] });
    assert!(bad(group(7)).is_none() && bad(group(8)).unwrap().contains("group 8 of the 8"));
    let phases = |n: usize| json!({ "phases": (0..n).map(|i| json!({ "name": format!("p{i}"), "ticks": 1 })).collect::<Vec<_>>() });
    assert_eq!(bad(phases(255)), None);
    assert!(bad(phases(256)).unwrap().contains("255 phases"));
    let pace = |to: f32| json!({ "carry": { "travel": 1.0, "pace": [[0.0, 1.0], [1.0, 1.0], [to, 1.0]] } });
    assert_eq!(bad(pace(1.0)), None);
    assert!(bad(pace(0.5)).unwrap().contains("back in time"));
}

/// A timeline keeps its move plus one, so the last move a set may have is the 65,535th: it begins as
/// any other does, and a set of one more is refused.
#[test]
fn a_set_has_no_more_moves_than_a_timeline_keeps() {
    let one = set().moves[0].clone();
    let mut most = Moveset { moves: vec![one.clone(); 65_535], ..Moveset::default() };
    assert_eq!(most.check(), Ok(()));
    let mut t = Timeline::default();
    t.begin(&most, &AS_WRITTEN, 65_534, 0, 1, 1);
    assert_eq!(t.current(), Some(65_534));
    most.moves.push(one);
    assert!(most.check().unwrap_err().contains("more than the 65535 there can be"));
}

#[test]
fn a_tempo_and_a_cooldown_hold_at_the_most_they_count() {
    assert_eq!(moves::rate(u32::MAX, u32::MAX, u32::MAX), u32::MAX);
    assert_eq!(moves::rate(u32::MAX, u32::MAX, 1), u32::MAX);
    assert_eq!((moves::rate(3, 1, 2), moves::rate(5, 1, 4)), (2, 1), "halves round up");
    assert_eq!((cooldown_step(65535.5, 2), cooldown_step(1e9, 7)), (u16::MAX, u16::MAX));
}

/// Every channel as written.
const AS_WRITTEN: () = ();

#[test]
fn a_file_names_its_words_and_wrong_ones_are_refused() {
    let s = set();
    assert_eq!(s.moves.len(), 4);
    let cut = &s.moves[0];
    assert_eq!(cut.phases[0].tags, 1, "striking is the first tag");
    assert_eq!(cut.hits[0].shape, Some(Shape::Sector { reach: 1.0, spread: 0.5 }));
    assert_eq!(s.moves[1].hits[0].extra, Extra { impact: Some(9) }, "the host's own data rides on a hit");
    assert_eq!(cut.startup(&AS_WRITTEN), Some(6));
    assert_eq!(s.string(&[0, 0, 0]), vec![0, 1], "a string's last ends it");
    assert_eq!(s.string_ticks(&[0, 0, 0], &AS_WRITTEN), 6 + 4 + 20, "nothing past its last");
    // 4 ticks into the cut's recovery, then the last whole.
    assert_eq!(s.string_ticks(&[0, 0], &AS_WRITTEN), 6 + 4 + 20);
    let bad = |file: serde_json::Value| Moveset::<Extra>::parse(&file, &WORDS).unwrap_err();
    let one = |m: serde_json::Value| json!({ "moves": [m] });
    assert!(bad(one(json!({ "name": "x", "phases": [{ "name": "p", "ticks": 1, "tags": ["flying"] }] }))).contains("tag"));
    assert!(bad(one(json!({ "name": "x", "phases": [{ "name": "p", "ticks": 1 }], "then": { "primary": "y" } }))).contains("move"));
    assert!(bad(one(json!({ "name": "x", "phases": [{ "name": "p", "held": true }] }))).contains("held"));
    assert!(bad(one(json!({ "name": "x", "phases": [] }))).contains("no phase"));
}

#[test]
fn a_tempo_scales_every_duration_exactly() {
    assert_eq!(rate(33, 12, 12), 33);
    // 2.75 times the startup, as a share would have it, whatever it plays at.
    for now in 1..40 {
        assert_eq!(rate(33, now, 12), ((now as f32 * 2.75).round() as u32).max(1), "startup {now}");
    }
    assert_eq!(rate(0, 7, 12), 0, "none stays none");
    assert_eq!(rate(5, 0, 12), 1, "never under a tick");
    let quick = Rated { now: [6, 5, 20, 4], base: [12, 10, 20, 4] };
    assert_eq!(set().moves[0].startup(&quick), Some(3), "half the startup");
}

#[test]
fn a_move_lands_on_its_startups_last_tick_and_is_over_after_its_recovery() {
    let s = set();
    let mut t = Timeline::default();
    let step = t.begin(&s, &AS_WRITTEN, 0, 0, 100, 6);
    assert_eq!(step, Step { entered: Some(0), ..Step::default() });
    assert_eq!((t.started, t.entered, t.length, t.count), (100, 100, 6, 1));
    let mut landed = None;
    let mut over = None;
    for now in 100..130 {
        let step = t.advance(&s, &AS_WRITTEN, now);
        if now == 100 {
            assert_eq!(step.cues, 1, "its cue at the press");
        }
        if step.hit(0) {
            landed = Some(now);
            assert_eq!(step.closed, 1);
        }
        if step.ended {
            over = Some(now);
            break;
        }
    }
    assert_eq!(landed, Some(105), "the 6th tick of its startup");
    assert_eq!(over, Some(115), "the 10th of its recovery, entered on 106");
    assert!(t.free(116));
    assert!(t.linked(116) && t.linked(125) && !t.linked(126), "its string goes on 20 ticks past its landing");
    assert_eq!(t.next(&s, 0, 120), Some(1), "a press while it goes on follows it");
    assert_eq!(t.next(&s, 0, 126), Some(0), "one after opens anew");
}

#[test]
fn its_cancel_and_its_buffer_say_when_the_next_may_begin_and_what_is_kept() {
    let s = set();
    let mut t = Timeline::default();
    t.begin(&s, &AS_WRITTEN, 0, 0, 0, 6);
    // Ticks 0..6 startup, 6..16 recovery; its cancel 4 into the recovery: tick 10. Halfway
    // through a startup of 6 is tick 3.
    let at = |t: &mut Timeline, now: u64| {
        let press = t.press(&s, &AS_WRITTEN, now);
        t.advance(&s, &AS_WRITTEN, now);
        press
    };
    assert_eq!(at(&mut t, 0), Press::Lost);
    assert_eq!(at(&mut t, 1), Press::Lost, "too soon: lost, nothing forfeit");
    assert_eq!(at(&mut t, 2), Press::Lost);
    assert_eq!(at(&mut t, 3), Press::Kept, "from halfway through its startup");
    for now in 4..10 {
        assert_eq!(at(&mut t, now), Press::Kept, "tick {now}");
    }
    assert_eq!(at(&mut t, 10), Press::Begin, "its cancel");
    // The kept press is taken at the cancel.
    let mut u = Timeline::default();
    u.begin(&s, &AS_WRITTEN, 0, 0, 0, 6);
    for now in 0..10 {
        let press = u.press(&s, &AS_WRITTEN, now);
        u.keep(press, 7);
        assert_eq!(u.take(&s, &AS_WRITTEN, now), None);
        u.advance(&s, &AS_WRITTEN, now);
    }
    assert_eq!(u.take(&s, &AS_WRITTEN, 10), Some(7));
    assert!(!u.keeping());
}

#[test]
fn a_press_on_the_beat_is_kept_and_a_mash_forfeits() {
    let s = set();
    // Ticks 0..8 its startup, 8..20 its recovery: within 3 of free from tick 17.
    let mut t = Timeline::default();
    t.begin(&s, &AS_WRITTEN, 1, 0, 0, 8);
    for now in 0..20 {
        let press = t.press(&s, &AS_WRITTEN, now);
        assert_eq!(press == Press::Kept, now >= 17, "tick {now}: kept only near free");
        t.advance(&s, &AS_WRITTEN, now);
    }
    let mut t = Timeline::default();
    t.begin(&s, &AS_WRITTEN, 1, 0, 0, 8);
    for now in 0..20 {
        let press = t.press(&s, &AS_WRITTEN, now);
        if now == 5 {
            assert_eq!(press, Press::Forfeit);
            t.keep(press, 0);
        }
        if now > 5 {
            assert_eq!(press, Press::Forfeit, "tick {now}: forfeit until free");
        }
        t.advance(&s, &AS_WRITTEN, now);
    }
    assert_eq!(t.press(&s, &AS_WRITTEN, 20), Press::Begin);
    assert_eq!(t.flags & Timeline::FORFEIT, 0, "free again: forgiven");
}

#[test]
fn a_charge_lasts_while_held_and_its_least_and_lets_go_at_its_longest() {
    let s = set();
    // Let go at once: it charges its least, 4 ticks.
    let mut t = Timeline::default();
    t.begin(&s, &AS_WRITTEN, 2, 1, 0, 0);
    t.hold(false);
    let mut released = None;
    for now in 0..20 {
        let step = t.advance(&s, &AS_WRITTEN, now);
        if let Some(full) = step.released {
            released = Some((now, full, t.charge));
        }
        if step.hit(0) {
            assert_eq!(now, released.unwrap().0 + 3, "it lands its release after");
        }
    }
    assert_eq!(released, Some((3, false, 4)));
    // Held: whole at 10, let go by itself 6 past that.
    let mut t = Timeline::default();
    t.begin(&s, &AS_WRITTEN, 2, 1, 0, 0);
    let mut released = None;
    for now in 0..30 {
        if let Some(full) = t.advance(&s, &AS_WRITTEN, now).released {
            released = Some((now, full));
            break;
        }
    }
    assert_eq!(released, Some((15, true)));
    assert_eq!(t.tags, 2, "its release is armored");
}

#[test]
fn a_blow_held_turns_into_its_focus_and_a_phase_of_no_ticks_passes_at_once() {
    let s = set();
    let mut t = Timeline::default();
    t.begin(&s, &AS_WRITTEN, 0, 0, 0, 6);
    assert_eq!(t.holding(&s, &AS_WRITTEN, 2), None, "not yet");
    assert_eq!(t.holding(&s, &AS_WRITTEN, 3), Some(2), "held its 4th tick");
    t.hold(false);
    assert_eq!(t.holding(&s, &AS_WRITTEN, 3), None, "let go");
    let mut t = Timeline::default();
    t.begin(&s, &AS_WRITTEN, 0, 0, 0, 6);
    t.switch(&s, &AS_WRITTEN, 2, 3, 4);
    assert_eq!((t.current(), t.phase, t.charge, t.count), (Some(2), 0, 4, 2));

    let mut t = Timeline::default();
    let step = t.begin(&s, &AS_WRITTEN, 3, 0, 50, 0);
    assert!(step.hit(0), "let loose as it begins");
    assert_eq!((t.phase, t.entered, t.length), (1, 50, 4));
}

/// `until` and `over_at` say from the stored facts alone the tick a blow lands and its actor is
/// free, as its steps then play it: wherever in its startup it is asked, and for a charge as
/// though held until full.
#[test]
fn until_says_when_a_move_leaves_its_tags_and_over_at_when_it_ends() {
    const STRIKING: u32 = 1;
    const ARMOR: u32 = 2;
    const CHARGING: u32 = 4;
    let s = set();
    assert_eq!(Timeline::default().until(&s, &AS_WRITTEN, 40, STRIKING), 40, "nothing plays");
    // The cut: it lands on its startup's last tick (105), its recovery from 106, over after 115.
    let mut t = Timeline::default();
    t.begin(&s, &AS_WRITTEN, 0, 0, 100, 6);
    for now in 100..106 {
        assert_eq!(t.until(&s, &AS_WRITTEN, now, STRIKING), 106, "asked on {now}");
        assert_eq!(t.over_at(&s, &AS_WRITTEN, now), 116, "asked on {now}");
        t.advance(&s, &AS_WRITTEN, now);
    }
    assert_eq!((t.phase, t.entered), (1, 106), "its recovery began as reckoned");
    assert_eq!(t.until(&s, &AS_WRITTEN, 106, STRIKING), 106, "it carries none now");
    // The focus, held until full and let go then: its release entered and its recovery as
    // reckoned on any tick it charged.
    let mut t = Timeline::default();
    t.begin(&s, &AS_WRITTEN, 2, 1, 200, 0);
    let reckoned = |t: &Timeline, now| {
        (t.until(&s, &AS_WRITTEN, now, CHARGING), t.until(&s, &AS_WRITTEN, now, ARMOR), t.over_at(&s, &AS_WRITTEN, now))
    };
    assert_eq!(reckoned(&t, 200), (210, 213, 218));
    let mut entered = Vec::new();
    for now in 200..230 {
        if t.charge > 0 && t.phase == 0 {
            assert_eq!(reckoned(&t, now), (210, 213, 218), "asked on {now}, charged {}", t.charge);
        }
        t.hold(t.charge + 1 < 10);
        let step = t.advance(&s, &AS_WRITTEN, now);
        if step.entered.is_some() {
            entered.push((t.phase, t.entered));
        }
        if step.ended {
            break;
        }
    }
    assert_eq!(entered, [(1, 210), (2, 213), (3, 218)], "its release, its recovery, over");
    // A first phase of no ticks has passed as it began: none of it is left.
    let mut t = Timeline::default();
    t.begin(&s, &AS_WRITTEN, 3, 0, 300, 0);
    assert_eq!((t.until(&s, &AS_WRITTEN, 300, !0), t.over_at(&s, &AS_WRITTEN, 300)), (300, 304));
}

#[test]
fn a_victim_is_struck_once_a_group() {
    let mut s = Struck::default();
    let (a, b) = (integra_kernel::EntityId(5), integra_kernel::EntityId(9));
    assert!(s.first(0, a) && !s.first(0, a) && s.first(1, a) && s.first(0, b));
    assert!(s.has(1, a) && !s.has(1, b));
    for i in 0..Struck::CAPACITY as u64 {
        s.first(0, integra_kernel::EntityId(100 + i));
    }
    assert!(!s.first(0, integra_kernel::EntityId(999)), "no room: nobody more");
}

#[test]
fn a_carry_runs_its_pace() {
    let carry = Carry { travel: 2.0, pace: vec![Pace { at: 0.0, speed: 0.0 }, Pace { at: 1.0, speed: 2.0 }, Pace { at: 2.0, speed: 0.0 }] };
    assert_eq!(carry.share(10, 10, 0.0), 0.0);
    assert!((carry.share(10, 10, 10.0) - 0.5).abs() < 1e-6, "half by its landing");
    assert_eq!(carry.share(10, 10, 20.0), 1.0);
    assert!((carry.whole(10, 10) - 20.0).abs() < 1e-5);
}

#[test]
fn a_host_driven_phase_counts_from_its_hosts_next_step() {
    let mut t = Timeline::default();
    assert_eq!(t.ran(500), 0, "zeroed, it stands still at none");
    // Restarted between steps (say by a blow), its next step on tick 10 counts as its first.
    t.restart(20);
    assert_eq!((t.ran(9), t.length), (0, 20), "nothing run before its step");
    t.count_from(10);
    assert_eq!(t.ran(11), 1, "its first step counted");
    t.count_from(11);
    assert_eq!(t.ran(30), 20, "counted once only");
    t.set_ran(40, 4);
    assert_eq!(t.ran(41), 5, "held back, it runs on from there");
    t.halt(41);
    assert_eq!(t.ran(90), 5, "halted, it stands still");
    t.count_from(91);
    assert_eq!(t.ran(95), 5, "and only a restart counts again");
    t.restart(3);
    assert_eq!(t.ran(95), 0);
}

#[test]
fn charges_come_back_one_at_a_time_and_coming_says_how_long_the_next_still_takes() {
    let dodge = Definition { charges: 2, cooldown_ticks: 72, ..Definition::default() };
    let mut cooldown = 0;
    assert_eq!((dodge.charges_left(cooldown), dodge.coming(cooldown)), (2, 0), "none spent");
    dodge.recharge(&mut cooldown);
    dodge.recharge(&mut cooldown);
    assert_eq!((dodge.charges_left(cooldown), dodge.usable(cooldown)), (0, false), "both spent");
    assert_eq!(dodge.coming(cooldown), 72, "the first takes a whole interval");
    cool(std::slice::from_mut(&mut cooldown), 71);
    assert_eq!((dodge.charges_left(cooldown), dodge.coming(cooldown)), (0, 1), "a tick short of the first");
    cool(std::slice::from_mut(&mut cooldown), 1);
    assert_eq!((dodge.charges_left(cooldown), dodge.coming(cooldown)), (1, 72), "one back, the next a whole interval");
    cool(std::slice::from_mut(&mut cooldown), 72);
    assert_eq!((dodge.charges_left(cooldown), dodge.coming(cooldown)), (2, 0), "all back");
    let instant = Definition { charges: 2, ..Definition::default() };
    assert_eq!(instant.coming(5), 0, "no interval: nothing to wait for");
}

/// Broken off, a move's string ends with it: a press after opens anew, not its follow-up.
#[test]
fn a_move_broken_off_ends_its_string() {
    let s = set();
    let mut t = Timeline::default();
    t.begin(&s, &AS_WRITTEN, 0, 0, 100, 6);
    for now in 100..106 {
        t.advance(&s, &AS_WRITTEN, now);
    }
    assert!(t.linked(106), "landed: its string goes on");
    t.stop(&s, 106, 0);
    assert!(!t.linked(107));
    assert_eq!(t.next(&s, 0, 107), Some(0), "a press opens anew");
}
