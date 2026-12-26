//! A place of the screen where notices are told one at a time (a banner across the top, a slip in
//! a corner): every notice that may hang there is said by its own source, by its own clock, and
//! two said together would hang one over the other. [`Notices`] is the one place that decides
//! which is up, frame by frame, from what the sources say in the frame's [`Values`]
//! ([`Notices::update`], once everything that sets them has), as a [`Catalogue`] (JSON) lists
//! them.
//!
//! Three kinds, in the catalogue's order within each (`kind`):
//!
//! - **Takeovers** (`takeover`): a moment that owns the place while its source shows it. The first
//!   of them shown goes up as soon as the place is free, cutting short whatever news is up (which
//!   goes back to the head of the queue, to be told again in full, unheard: its sting has played).
//! - **News** (`event`): told once, each in turn. A source showing one is a thing that happened:
//!   what it says is kept from then ([`Values::under`] its `values`, the latest while its source
//!   still shows it, so a second of a kind told before the first is up is told as one), and told
//!   later when the place is taken, for its own `dwell` from when it goes up, never lost. Waiting
//!   news goes up in the catalogue's order, then by when it came; news that only matters as it
//!   happens (`expires`) is dropped once it has waited that long. While more waits, each is told
//!   for only its `least`, so a burst clears quickly but every one is read. A source may show its
//!   news for a single frame: it is kept from that frame.
//! - **Ambient** (`ambient`): shown while nothing else is up or waiting, stepping aside for news
//!   and coming back after.
//!
//! **Calm.** A notice bears as much tension as its `urgency` says ([`attention`](crate::attention):
//! the frame's [`Moment`](crate::attention::Moment), told before the notices are), news and
//! ambient ones being `useful` and takeovers `vital` where they do not say. A moment tenser than
//! that keeps it waiting: news is told once it is calm (unless it `expires` first: news of a fight
//! is no news after it), what is up leaves at once and is told again in the calm, and an ambient
//! notice keeps out until then. What is `for` the very thing the moment is about is told however
//! tense it is, and an ambient one that has gone up so stays its `least`, long enough to be read
//! though the moment has passed.
//!
//! Between one and the next the place is empty for the outgoing one's `leave` (its fade, as the
//! document has it) and the catalogue's `breath`, so no two are ever seen together. What a notice
//! does on a beat after it goes up (`beats`: a value set true) and its sting (`sting`: a cue, with
//! what its `by` value says added, so one notice is heard by how much it tells) are timed from
//! when it goes up, so they are seen and heard together however long it waited. While `paused`
//! (a loading veil, a cut-scene) nothing is up and no clock runs; what comes meanwhile waits.
//!
//! **One node, several notices.** A notice told in another's node (`told_in`: that notice's
//! `id`) is kept under its own `values` and, when up, written under the other's, shown by the
//! other's `shown`: so a document draws one banner for every piece of news that reads alike,
//! and its sources never write over one another.

use serde::Deserialize;

use crate::attention::{self, Bears, Urgency};
use crate::value::{Value, Values};

/// What a place tells and how: the catalogue's JSON ([`Catalogue::parse`]).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalogue {
    /// Seconds the place stays empty after one has left, before the next comes.
    pub breath: f32,
    /// How much tension each urgency bears (as the document's `attention` has it).
    #[serde(default)]
    pub bears: Bears,
    /// Each notice, in the order they go first within their kind.
    pub notices: Vec<Notice>,
}

/// One notice of a place.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notice {
    pub id: String,
    pub kind: Kind,
    /// The value its source shows it by, true while it does.
    pub shown: String,
    /// The start of the names of every value it shows (`"tally."`).
    pub values: String,
    /// How much it matters: how tense a moment it is told in. By its kind where it does not say.
    #[serde(default)]
    urgency: Option<Urgency>,
    /// What it is for, a topic of the moment's ([`Moment::about`](crate::attention::Moment::about)):
    /// a word, or the value that says it (`"$lesson.topic"`).
    #[serde(default, rename = "for")]
    topic: String,
    /// The notice (its `id`) whose node it is told in; none: its own.
    #[serde(default)]
    pub told_in: Option<String>,
    /// Seconds it takes to fade once hidden.
    pub leave: f32,
    /// News: seconds it is told for.
    #[serde(default)]
    pub dwell: f32,
    /// News: seconds it is told for while more waits. Ambient: seconds it stays once up, though
    /// the moment has turned too tense for it.
    #[serde(default)]
    pub least: f32,
    /// News: seconds it may wait before it is no longer worth telling (none: it always is).
    #[serde(default)]
    pub expires: Option<f32>,
    /// Values set true this long after it goes up.
    #[serde(default)]
    pub beats: Vec<Beat>,
    /// The cue it is heard by, this long after it goes up.
    #[serde(default)]
    pub sting: Option<Sting>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Takeover,
    Event,
    Ambient,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Beat {
    pub flag: String,
    pub at: f32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sting {
    pub event: String,
    pub at: f32,
    /// A value of the notice whose text, as it was kept, is added to `event` (a value saying
    /// `.great`: `found.great`).
    #[serde(default)]
    pub by: Option<String>,
}

impl Notice {
    /// How much it matters.
    pub fn urgency(&self) -> Urgency {
        self.urgency.unwrap_or(match self.kind {
            Kind::Takeover => Urgency::Vital,
            Kind::Event | Kind::Ambient => Urgency::Useful,
        })
    }

    /// Whether the moment `values` hold is one to tell it in.
    fn borne(&self, bears: &Bears, values: &Values) -> bool {
        let tension = values.get(attention::TENSION).map_or(0.0, |t| t.number() as f32);
        let text = |name: &str| match values.get(name) {
            Some(Value::Text(text)) => text.as_str(),
            _ => "",
        };
        tension <= bears.of(self.urgency())
            || attention::names(text(attention::ABOUT), self.topic.strip_prefix('$').map_or(&self.topic, text))
    }
}

impl Catalogue {
    /// A catalogue from its JSON, checked: ids are one each, a notice is told in the node of
    /// another listed that has a node of its own, and each one's `values` start its `shown`
    /// (so what it shows is what is kept of it).
    pub fn parse(json: &[u8]) -> Result<Catalogue, String> {
        let catalogue: Catalogue = serde_json::from_slice(json).map_err(|e| e.to_string())?;
        for (i, n) in catalogue.notices.iter().enumerate() {
            if catalogue.notices[..i].iter().any(|o| o.id == n.id) {
                return Err(format!("`{}` is listed twice", n.id));
            }
            if let Some(host) = &n.told_in {
                match catalogue.notices.iter().find(|h| &h.id == host) {
                    None => return Err(format!("`{}` is told in `{host}`, which is not listed", n.id)),
                    Some(h) if h.told_in.is_some() => {
                        return Err(format!("`{}` is told in `{host}`, which is told in another's", n.id));
                    }
                    Some(_) => {}
                }
            }
        }
        Ok(catalogue)
    }
}

/// The values one notice shows, as they were when last kept.
type Kept = Vec<(String, Value)>;

/// One telling of a notice: waiting, up, or leaving.
#[derive(Clone, Debug)]
struct Telling {
    notice: usize,
    /// What it says.
    kept: Kept,
    /// Still the occurrence its source shows (kept up to date while it does).
    attached: bool,
    /// When it came (the queue's clock).
    came: f64,
    /// Its sting has played.
    heard: bool,
    /// Cut short once: told for its `least` when it goes up again.
    cut: bool,
}

#[derive(Clone, Debug)]
enum Slot {
    Free,
    Up { telling: Telling, for_s: f32 },
    Leaving { telling: Telling, for_s: f32, left: f32 },
}

impl Slot {
    fn telling(&mut self) -> Option<&mut Telling> {
        match self {
            Slot::Free => None,
            Slot::Up { telling, .. } | Slot::Leaving { telling, .. } => Some(telling),
        }
    }
}

/// A place's arbiter (see the module docs).
#[derive(Clone, Debug)]
pub struct Notices {
    catalogue: Catalogue,
    /// Each notice's node: its own index, or the one it is told in.
    node: Vec<usize>,
    /// Whether each notice's source showed it last frame.
    live: Vec<bool>,
    /// Whether the moment is one to tell each notice in, this frame.
    borne: Vec<bool>,
    /// News waiting, in the order it came.
    waiting: Vec<Telling>,
    slot: Slot,
    /// Seconds run, not counting while paused.
    clock: f64,
    /// Room for a value's name renamed into another's node.
    name: String,
}

impl Notices {
    /// An empty place for `catalogue`'s notices (checked: [`Catalogue::parse`]).
    pub fn new(catalogue: Catalogue) -> Notices {
        let node = catalogue
            .notices
            .iter()
            .enumerate()
            .map(|(i, n)| {
                n.told_in.as_ref().map_or(i, |host| {
                    catalogue.notices.iter().position(|h| &h.id == host).expect("a checked catalogue")
                })
            })
            .collect();
        let live = vec![false; catalogue.notices.len()];
        Notices {
            catalogue,
            node,
            borne: vec![true; live.len()],
            live,
            waiting: Vec::new(),
            slot: Slot::Free,
            clock: 0.0,
            name: String::new(),
        }
    }

    /// What it tells.
    pub fn catalogue(&self) -> &Catalogue {
        &self.catalogue
    }

    /// The notice up now (its `id`), if one is (leaving or not).
    pub fn up(&self) -> Option<&str> {
        match &self.slot {
            Slot::Free => None,
            Slot::Up { telling, .. } | Slot::Leaving { telling, .. } => {
                Some(&self.catalogue.notices[telling.notice].id)
            }
        }
    }

    /// The news waiting, by `id`, in the order it would go up.
    pub fn waiting(&self) -> Vec<&str> {
        let mut order: Vec<&Telling> = self.waiting.iter().collect();
        order.sort_by(|a, b| a.notice.cmp(&b.notice).then(a.came.total_cmp(&b.came)));
        order.into_iter().map(|t| self.catalogue.notices[t.notice].id.as_str()).collect()
    }

    /// No longer tell notice `id`: what of it waits is dropped, and if it is up it leaves.
    pub fn withdraw(&mut self, id: &str) {
        let Some(i) = self.catalogue.notices.iter().position(|n| n.id == id) else { return };
        self.waiting.retain(|t| t.notice != i);
        if let Slot::Up { telling, for_s } = &self.slot
            && telling.notice == i
        {
            let left = self.catalogue.notices[i].leave + self.catalogue.breath;
            self.slot = Slot::Leaving { telling: telling.clone(), for_s: *for_s, left };
        }
    }

    /// The frame `dt` seconds after the last: take in what the sources show in `values`, decide
    /// what is up, and leave `values` showing only that (`paused`: nothing). The stings due this
    /// frame (their `event`, with what `by` says added).
    pub fn update(&mut self, dt: f32, paused: bool, values: &mut Values) -> Vec<String> {
        self.take_in(values);
        let mut cues = Vec::new();
        if paused {
            self.write(values, true);
            return cues;
        }
        self.clock += f64::from(dt);
        let clock = self.clock;
        let notices = &self.catalogue.notices;
        self.waiting.retain(|t| notices[t.notice].expires.is_none_or(|e| clock - t.came <= f64::from(e)));
        self.step(dt);
        if let Slot::Up { telling, for_s } = &mut self.slot
            && let Some(sting) = &self.catalogue.notices[telling.notice].sting
            && !telling.heard
            && *for_s >= sting.at
        {
            telling.heard = true;
            let more = sting.by.as_ref().and_then(|by| telling.kept.iter().find(|(name, _)| name == by));
            let mut event = sting.event.clone();
            if let Some((_, value)) = more {
                value.format(None, &mut event);
            }
            cues.push(event);
        }
        self.write(values, false);
        cues
    }

    /// What each source shows now: news that came is kept and waits; what a source still shows is
    /// kept as it is now; one no longer shown is kept as it was.
    fn take_in(&mut self, values: &Values) {
        for (i, notice) in self.catalogue.notices.iter().enumerate() {
            self.borne[i] = notice.borne(&self.catalogue.bears, values);
            let live = values.get(&notice.shown).is_some_and(Value::truthy);
            let was = std::mem::replace(&mut self.live[i], live);
            if !live {
                if was {
                    self.waiting.iter_mut().chain(self.slot.telling()).filter(|t| t.notice == i).for_each(|t| {
                        t.attached = false;
                    });
                }
                continue;
            }
            if !was && notice.kind == Kind::Event {
                // News: told as one with what of its kind still waits, else a telling of its own.
                match self.waiting.iter_mut().find(|t| t.notice == i) {
                    Some(t) => t.attached = true,
                    None => self.waiting.push(Telling {
                        notice: i,
                        kept: Kept::new(),
                        attached: true,
                        came: self.clock,
                        heard: false,
                        cut: false,
                    }),
                }
            }
            for t in self.waiting.iter_mut().chain(self.slot.telling()).filter(|t| t.notice == i && t.attached) {
                keep(&mut t.kept, values, &notice.values);
            }
        }
    }

    /// The place `dt` seconds on.
    fn step(&mut self, dt: f32) {
        let notices = &self.catalogue.notices;
        let takeover =
            (0..notices.len()).find(|&i| notices[i].kind == Kind::Takeover && self.live[i] && self.borne[i]);
        // News that could go up now.
        let next = self.waiting.iter().any(|t| self.borne[t.notice]);
        if let Slot::Up { telling, for_s } = &mut self.slot {
            *for_s += dt;
            let (notice, borne) = (&notices[telling.notice], self.borne[telling.notice]);
            let leaves = match notice.kind {
                Kind::Takeover => {
                    !(self.live[telling.notice] && borne) || takeover.is_some_and(|t| t < telling.notice)
                }
                Kind::Ambient => {
                    !self.live[telling.notice] || takeover.is_some() || next || (!borne && *for_s >= notice.least)
                }
                Kind::Event => {
                    let dwell = if telling.cut || next { notice.least } else { notice.dwell };
                    takeover.is_some() || !borne || *for_s >= dwell
                }
            };
            if leaves {
                // News cut short (a takeover, a moment too tense for it) is told again as soon as the
                // place is its again.
                let told = notice.kind != Kind::Event || (takeover.is_none() && borne);
                let (telling, for_s) = (telling.clone(), *for_s);
                if !told {
                    self.waiting.push(Telling { cut: true, ..telling.clone() });
                }
                let left = notice.leave + self.catalogue.breath;
                self.slot = Slot::Leaving { telling, for_s, left };
                return;
            }
        }
        if let Slot::Leaving { left, .. } = &mut self.slot {
            *left -= dt;
            if *left > 0.0 {
                return;
            }
            self.slot = Slot::Free;
        }
        if !matches!(self.slot, Slot::Free) {
            return;
        }
        let fresh =
            |notice| Telling { notice, kept: Kept::new(), attached: true, came: self.clock, heard: true, cut: false };
        let first = (0..self.waiting.len()).filter(|&at| self.borne[self.waiting[at].notice]).min_by(|&a, &b| {
            let (a, b) = (&self.waiting[a], &self.waiting[b]);
            a.notice.cmp(&b.notice).then(a.came.total_cmp(&b.came))
        });
        // A takeover first; then the news that goes first; then what is ambient. A
        // takeover's or an ambient's values are its source's the frame it goes up, and kept from
        // the next on.
        let next = match (takeover, first) {
            (Some(i), _) => Some(fresh(i)),
            (None, Some(at)) => Some(self.waiting.remove(at)),
            (None, None) => (0..notices.len())
                .find(|&i| notices[i].kind == Kind::Ambient && self.live[i] && self.borne[i])
                .map(fresh),
        };
        if let Some(telling) = next {
            self.slot = Slot::Up { telling, for_s: 0.0 };
        }
    }

    /// Leave `values` showing what is up (`paused`: nothing), as it was kept, in its node, its
    /// beats as far as it has been up; every other notice hidden.
    fn write(&mut self, values: &mut Values, paused: bool) {
        let (up, for_s, shown) = match &self.slot {
            Slot::Up { telling, for_s } if !paused => (Some(telling), *for_s, true),
            Slot::Leaving { telling, for_s, .. } if !paused => (Some(telling), *for_s, false),
            _ => (None, 0.0, false),
        };
        let notices = &self.catalogue.notices;
        for (i, notice) in notices.iter().enumerate() {
            if up.is_some_and(|t| t.notice == i) {
                continue;
            }
            for beat in &notice.beats {
                values.set(beat.flag.as_str(), false);
            }
            values.set(notice.shown.as_str(), false);
        }
        let Some(t) = up else { return };
        let (notice, node) = (&notices[t.notice], &notices[self.node[t.notice]]);
        let own = self.node[t.notice] == t.notice;
        for (name, value) in &t.kept {
            if own {
                values.set(name.as_str(), value.clone());
            } else {
                // Under the node's names: what follows the notice's own start, after the node's.
                self.name.clear();
                self.name.push_str(&node.values);
                self.name.push_str(&name[notice.values.len()..]);
                values.set(self.name.as_str(), value.clone());
            }
        }
        for beat in &notice.beats {
            values.set(beat.flag.as_str(), for_s >= beat.at);
        }
        values.set(node.shown.as_str(), shown);
    }
}

/// Keep what `values` say under `prefix` in `kept`, written over what was kept before.
fn keep(kept: &mut Kept, values: &Values, prefix: &str) {
    let mut n = 0;
    for (name, value) in values.under(prefix) {
        match kept.get_mut(n) {
            Some((k, v)) if k == name => v.clone_from(value),
            _ => {
                kept.truncate(n);
                kept.push((name.to_owned(), value.clone()));
            }
        }
        n += 1;
    }
    kept.truncate(n);
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 0.1;

    fn catalogue() -> Catalogue {
        Catalogue::parse(
            br#"{
                "breath": 0.2,
                "notices": [
                    { "id": "card", "kind": "takeover", "shown": "card.shown", "values": "card.", "leave": 0.3 },
                    { "id": "news", "kind": "event", "shown": "news.shown", "values": "news.", "leave": 0.3,
                      "dwell": 2.0, "least": 1.0, "sting": { "event": "news", "at": 0.0, "by": "news.loud" } },
                    { "id": "quake", "kind": "event", "shown": "quake.on", "values": "quake.", "told_in": "news",
                      "leave": 0.3, "dwell": 2.0, "least": 1.0 },
                    { "id": "tip", "kind": "ambient", "shown": "tip.shown", "values": "tip.", "leave": 0.3,
                      "for": "$tip.topic", "least": 0.5 }
                ]
            }"#,
        )
        .expect("a catalogue")
    }

    fn values(json: serde_json::Value) -> Values {
        Values::from_json(&json).expect("an object")
    }

    fn text(values: &Values, name: &str) -> String {
        let mut out = String::new();
        values.get(name).expect(name).format(None, &mut out);
        out
    }

    #[test]
    fn a_catalogue_is_checked() {
        let told_in = |host: &str| {
            format!(
                r#"{{ "breath": 0, "notices": [
                    {{ "id": "a", "kind": "event", "shown": "a.shown", "values": "a.", "leave": 0 }},
                    {{ "id": "b", "kind": "event", "shown": "b.shown", "values": "b.", "leave": 0, "told_in": "{host}" }}
                ] }}"#
            )
        };
        assert!(Catalogue::parse(told_in("a").as_bytes()).is_ok());
        assert!(Catalogue::parse(told_in("c").as_bytes()).unwrap_err().contains("not listed"));
        assert!(Catalogue::parse(told_in("b").as_bytes()).unwrap_err().contains("told in another"));
    }

    #[test]
    fn news_said_for_a_frame_is_told_in_turn_and_a_takeover_cuts_it_short() {
        let mut n = Notices::new(catalogue());
        // Two pieces of news the same frame, a frame each: the first listed goes up, heard by
        // what it says; the quake waits.
        let mut v = values(serde_json::json!({
            "news": { "shown": true, "text": "a level", "loud": ".great" },
            "quake": { "on": true, "shown": true, "text": "the earth shook", "loud": "" },
        }));
        assert_eq!(n.update(DT, false, &mut v), vec!["news.great"]);
        assert_eq!((n.up(), n.waiting()), (Some("news"), vec!["quake"]));
        assert!(v.get("news.shown").unwrap().truthy() && !v.get("quake.on").unwrap().truthy());
        // Told for its least (more waits), then the quake, in the news' node.
        let quiet = serde_json::json!({ "news": { "shown": false, "text": "" }, "quake": { "on": false } });
        let mut told = Vec::new();
        for _ in 0..25 {
            let mut v = values(quiet.clone());
            n.update(DT, false, &mut v);
            told.push((n.up().map(str::to_owned), v.get("news.shown").unwrap().truthy(), text(&v, "news.text")));
        }
        let quake = told.iter().find(|(up, shown, _)| up.as_deref() == Some("quake") && *shown).expect("told");
        assert_eq!(quake.2, "the earth shook");
        // A takeover cuts the quake short; it is told again, in full, once the card is gone.
        let mut v = values(serde_json::json!({ "card": { "shown": true }, "news": { "shown": false } }));
        n.update(DT, false, &mut v);
        assert_eq!(n.waiting(), vec!["quake"]);
        for _ in 0..10 {
            let mut v = values(serde_json::json!({ "card": { "shown": true }, "news": { "shown": false } }));
            n.update(DT, false, &mut v);
        }
        assert_eq!(n.up(), Some("card"));
    }

    #[test]
    fn a_tense_moment_keeps_news_and_tips_waiting_but_for_a_tip_about_it() {
        let mut n = Notices::new(catalogue());
        let tip = |topic: &str| serde_json::json!({ "shown": true, "topic": topic });
        let moment = |tension: f32, about: &str| serde_json::json!({ "tension": tension, "about": about });
        let tell = |n: &mut Notices, json: serde_json::Value| {
            let mut v = values(json);
            n.update(DT, false, &mut v);
            (n.up().map(str::to_owned), n.waiting().join(" "))
        };
        let up = |id: &str, waiting: &str| (Some(id.to_owned()), waiting.to_owned());
        assert_eq!(tell(&mut n, serde_json::json!({ "news": { "shown": true } })), up("news", ""));
        // A fight begins: what is up goes, and waits; so does the tip.
        let fight = serde_json::json!({ "news": { "shown": false }, "tip": tip("parry"), "attention": moment(1.0, "") });
        for _ in 0..20 {
            tell(&mut n, fight.clone());
        }
        assert_eq!((n.up(), n.waiting()), (None, vec!["news"]), "told again in the calm");
        // The moment is the tip's: up, and there long enough to be read.
        let parry = serde_json::json!({ "news": { "shown": false }, "tip": tip("parry"), "attention": moment(1.0, "dodge parry") });
        assert_eq!(tell(&mut n, parry), up("tip", "news"));
        for _ in 0..4 {
            assert_eq!(tell(&mut n, fight.clone()), up("tip", "news"), "its least");
            assert!(matches!(n.slot, Slot::Up { .. }));
        }
        tell(&mut n, fight.clone());
        assert!(matches!(n.slot, Slot::Leaving { .. }), "then it leaves");
        // Calm: the news in its turn, the tip after it.
        let calm = serde_json::json!({ "news": { "shown": false }, "tip": tip("parry"), "attention": moment(0.2, "") });
        for _ in 0..8 {
            tell(&mut n, calm.clone());
        }
        assert_eq!((n.up(), n.waiting()), (Some("news"), vec![]));
        for _ in 0..20 {
            tell(&mut n, calm.clone());
        }
        assert_eq!(n.up(), Some("tip"));
    }

    #[test]
    fn a_withdrawn_notice_is_gone_and_nothing_is_told_while_paused() {
        let mut n = Notices::new(catalogue());
        let fight = serde_json::json!({ "tension": 1.0 });
        let mut v = values(serde_json::json!({ "news": { "shown": true }, "attention": fight }));
        n.update(DT, false, &mut v);
        assert_eq!((n.up(), n.waiting()), (None, vec!["news"]));
        n.withdraw("news");
        let mut v = values(serde_json::json!({ "tip": { "shown": true } }));
        n.update(DT, false, &mut v);
        assert_eq!((n.up(), n.waiting()), (Some("tip"), Vec::<&str>::new()));
        // Paused: nothing shows, nothing runs.
        let mut v = values(serde_json::json!({ "tip": { "shown": true } }));
        n.update(DT, true, &mut v);
        assert!(!v.get("tip.shown").unwrap().truthy());
    }
}
