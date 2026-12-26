//! What deserves the player's eyes now. A screen full of true things is still in the way: in a fight
//! what matters this moment must be there, what does not must have left, and nothing may stand on
//! what is being looked at. So every element of a document says, as data, how much it matters
//! (`attention`), the program says each frame how the moment stands ([`Moment`]), and this decides
//! the rest, the same for every element:
//!
//! - **Tension.** How tense the moment is, 0 (peace) to 1 (the fight of your life). An element
//!   bears as much of it as its `urgency` says ([`Bears`]); past that it yields: it dims or
//!   shrinks, or if all it may do is leave, it leaves. One that is `for` what the moment is
//!   [`about`](Moment::about) is wanted however tense it is. Tension is taken up at once and let
//!   go slowly ([`Policy::calm`], [`Policy::fall`]), so a fight's lulls do not bring everything
//!   back between two blows.
//! - **Clear regions.** Rectangles of the picture that must stay clear ([`Moment::clear`]: the
//!   foe, the spot the next blow lands on). An element over one moves to the first of its places
//!   that is free (fading out here and in there: it never sweeps across the picture), else shrinks
//!   out of the way if that is enough, else leaves, else dims; it is back once it has been clear a
//!   while ([`Policy::settle`]), but home from another place only once that has been free much
//!   longer ([`Policy::home`]) or the moment is calm, so it changes places once in a fight and not
//!   at every step of it.
//! - **Rest.** What nobody is using fades ([`Rest`]: a full meter, a tool untouched), and is back
//!   the moment it changes.
//! - **Light.** A `surface` (a sheet of paper, a panel) is as bright as its scene lets it be
//!   ([`Policy::dark`]): white paper at noon, the same paper in the dark at night, all it holds
//!   dimmed alike so its words keep their contrast.
//!
//! The moment goes into the frame's [`Values`] under `attention.` ([`Ui::attend`](crate::Ui::attend)),
//! as everything a document draws does, so a condition may ask it too (`"$attention.tension > 0.5"`),
//! a tool draws any moment from a file of values, and the notices
//! ([`notices`](crate::notices)) wait for calm by the same measure. Values without one are a calm
//! moment in full light.
//!
//! In a document:
//!
//! ```json
//! { "id": "map", "attention": "background" }
//! { "id": "meter", "attention": { "urgency": "useful", "for": "magic",
//!     "may": { "dim": 0.4, "move": ["right", [0, -120]] }, "rest": { "watch": ["$mana"], "after": 4 } } }
//! { "use": "sheet", "surface": true }
//! ```

use serde::{Deserialize, Serialize};

use crate::doc::{Bound, Cond};
use crate::frame::Quad;
use crate::quads::grown_about;
use crate::value::{Lookup, Value, Values};
use integra_math::ease::smoothstep;

/// The most clear regions a moment has (more are not looked at).
pub const CLEAR: usize = 6;

/// Where a moment stands among a frame's values, and its tension and topics.
const NAME: &str = "attention";
pub(crate) const TENSION: &str = "attention.tension";
pub(crate) const ABOUT: &str = "attention.about";
/// How much less tense than an element bears it must be before one that yielded comes back.
const SLACK: f32 = 0.05;
/// The share of an element a clear region may lie over before the element is in its way.
const TOUCHES: f32 = 0.01;
/// The most places an element has, its own with them.
const PLACES: usize = 8;
/// What of an element is too faint to be in the way (how opaque, of what the element is), and what
/// has no edge to speak of (its feather, pixels): a shadow, a glow.
const FAINT: f32 = 0.1;
const SOFT: f32 = 2.0;
/// How many shades there are between a black surface and one as bright as its colours: a screen tells
/// no more apart, and one is not painted again for less.
const SHADES: f32 = 256.0;

/// How the moment stands, as the program says each frame ([`Ui::attend`](crate::Ui::attend)).
#[derive(Clone, Copy, Debug)]
pub struct Moment<'a> {
    /// How tense it is, 0 (peace) to 1.
    pub tension: f32,
    /// How bright the scene behind the interface looks on the screen, 0 (night) to 1 (noon).
    pub light: f32,
    /// What it is about: topics, one word each, a space between them (`"parry stamina"`).
    pub about: &'a str,
    /// What must stay clear, the most important first (at most [`CLEAR`]): `[left, top, right,
    /// bottom]` in fractions of the screen ([`Eye::frame`](crate::pin::Eye::frame) of a box of the
    /// world).
    pub clear: &'a [[f32; 4]],
}

impl Moment<'_> {
    /// Nothing going on, in full light.
    pub const CALM: Moment<'static> = Moment { tension: 0.0, light: 1.0, about: "", clear: &[] };
}

/// How a document takes a moment (its `attention`), each with a default that suits a game played
/// over a full-screen picture.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields, default)]
pub struct Policy {
    pub bears: Bears,
    /// Seconds the moment must stay less tense before its tension is let fall, and seconds it then
    /// takes to fall from 1 to 0.
    pub calm: f32,
    pub fall: f32,
    /// Seconds an element takes to yield, and to come back.
    pub ease: f32,
    /// Seconds it takes to be gone from over what must stay clear: a tail whips by faster than a
    /// screen may ease.
    pub quick: f32,
    /// Seconds a place must have been free before an element out of the way moves to it: beside
    /// what is moving, none that is free for a blink is a place to stand.
    pub free: f32,
    /// Seconds an element's place must have been clear before it comes back to it.
    pub settle: f32,
    /// Seconds the place of an element that moved must have been free before it goes home while the
    /// moment is still tense.
    pub home: f32,
    /// Room kept round a clear region, and between the edge of the screen and an element moved to
    /// it, reference pixels.
    pub margin: f32,
    pub inset: f32,
    /// How bright a surface is in a scene with no light, of what it is in full light.
    pub dark: f32,
    /// Seconds the scene's light takes to be followed (an eye adapts; paper does not flicker).
    pub adapt: f32,
}

impl Default for Policy {
    fn default() -> Policy {
        Policy {
            bears: Bears::default(),
            calm: 1.5,
            fall: 1.5,
            ease: 0.22,
            quick: 0.05,
            free: 0.15,
            settle: 0.5,
            home: 8.0,
            margin: 6.0,
            inset: 24.0,
            dark: 0.5,
            adapt: 1.5,
        }
    }
}

/// How much tension an element of each urgency bears before it yields.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Bears {
    pub background: f32,
    pub useful: f32,
    pub wanted: f32,
}

impl Default for Bears {
    fn default() -> Bears {
        Bears { background: 0.25, useful: 0.5, wanted: 0.85 }
    }
}

impl Bears {
    /// The tension `urgency` bears.
    pub fn of(&self, urgency: Urgency) -> f32 {
        match urgency {
            Urgency::Background => self.background,
            Urgency::Useful => self.useful,
            Urgency::Wanted => self.wanted,
            Urgency::Vital => f32::INFINITY,
        }
    }
}

/// How much an element matters: how tense a moment may be with it still there ([`Bears`]), and,
/// where it does not say, what it may do when it yields.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Urgency {
    /// For a quiet moment (a map, a list of quests): it leaves.
    Background,
    /// Good to have (a purse, a hint): it dims, and leaves what must stay clear.
    #[default]
    Useful,
    /// Wanted in most fights (a mate's health): it dims only when nothing else counts, and leaves
    /// what must stay clear.
    Wanted,
    /// What the player lives by (their health): it stays, however tense it is, and dims over what
    /// must stay clear.
    Vital,
}

/// An element's `attention`: its urgency alone (`"useful"`), or all of it.
#[derive(Clone, Debug)]
pub(crate) struct Tag {
    pub urgency: Urgency,
    /// What it is for: the topic that has it wanted while the moment is about it.
    pub topic: Topic,
    pub may: May,
    pub rest: Option<Rest>,
    /// Its place among the document's tagged nodes ([`crate::doc::load`] gives it).
    pub ordinal: usize,
}

/// What an element or a notice is for: a word, or the value that says it (`"$lesson.topic"`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Topic {
    Word(String),
    Bind(Bound),
}

impl Default for Topic {
    fn default() -> Topic {
        Topic::Word(String::new())
    }
}

impl<'de> Deserialize<'de> for Topic {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let word = String::deserialize(d)?;
        Ok(match word.strip_prefix('$') {
            Some(name) if !name.is_empty() => Topic::Bind(Bound::new(name)),
            _ => Topic::Word(word),
        })
    }
}

/// What an element may do when it yields ([`Tag::may`]); each left out, it may not.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub(crate) struct May {
    /// Go down to this opacity.
    pub dim: Option<f32>,
    /// Shrink to this share of its size, toward the edge of the screen it stands by.
    pub shrink: Option<f32>,
    /// Go somewhere else, each place tried in turn.
    #[serde(rename = "move")]
    pub places: Vec<Place>,
    /// Leave altogether.
    pub leave: bool,
}

/// A place an element may move to.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(untagged)]
pub(crate) enum Place {
    /// As far across or down as it is, against that edge of the screen ([`Policy::inset`]).
    Edge(Edge),
    /// So far from its own, `[x, y]` reference pixels.
    By([f32; 2]),
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

impl Place {
    /// How far from its own place at `rect` an element stands in it, pixels.
    fn from([x, y, w, h]: [f32; 4], place: Option<Place>, at: &Facing<'_, '_>) -> [f32; 2] {
        let ([across, down], inset) = (at.viewport, at.policy.inset * at.scale);
        match place {
            None => [0.0; 2],
            Some(Place::By(by)) => by.map(|n| n * at.scale),
            Some(Place::Edge(Edge::Left)) => [inset - x, 0.0],
            Some(Place::Edge(Edge::Right)) => [across - inset - w - x, 0.0],
            Some(Place::Edge(Edge::Top)) => [0.0, inset - y],
            Some(Place::Edge(Edge::Bottom)) => [0.0, down - inset - h - y],
        }
    }
}

impl May {
    /// What an element of `urgency` may do when it does not say.
    fn of(urgency: Urgency) -> May {
        let dims = |dim, leave| May { dim: Some(dim), leave, ..May::default() };
        match urgency {
            Urgency::Background => May { leave: true, ..May::default() },
            Urgency::Useful => dims(0.4, true),
            Urgency::Wanted => dims(0.6, true),
            Urgency::Vital => dims(0.3, false),
        }
    }
}

/// How an element rests: down to opacity `to` once nothing has used it for `after` seconds. It is
/// in use while `unless` holds, whenever one of the numbers it watches changes, and as it comes into
/// view.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rest {
    #[serde(default)]
    pub unless: Option<Cond>,
    #[serde(default)]
    pub watch: Vec<Watched>,
    #[serde(default = "default_after")]
    pub after: f32,
    #[serde(default)]
    pub to: f32,
}

fn default_after() -> f32 {
    4.0
}

/// A number an element watches, `"$name"`.
#[derive(Clone, Debug)]
pub(crate) struct Watched(pub Bound);

impl<'de> Deserialize<'de> for Watched {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        match name.strip_prefix('$') {
            Some(name) if !name.is_empty() => Ok(Watched(Bound::new(name))),
            _ => Err(serde::de::Error::custom(format!("what is watched is a value, \"$name\", not {name:?}"))),
        }
    }
}

impl<'de> Deserialize<'de> for Tag {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize, Default)]
        #[serde(deny_unknown_fields, default)]
        struct Full {
            urgency: Urgency,
            #[serde(rename = "for")]
            topic: Topic,
            may: Option<May>,
            rest: Option<Rest>,
        }
        let json = serde_json::Value::deserialize(d)?;
        let full = match json {
            serde_json::Value::String(_) => {
                Full { urgency: serde_json::from_value(json).map_err(serde::de::Error::custom)?, ..Full::default() }
            }
            other => serde_json::from_value(other).map_err(serde::de::Error::custom)?,
        };
        let Full { urgency, topic, may, rest } = full;
        Ok(Tag { urgency, topic, may: may.unwrap_or_else(|| May::of(urgency)), rest, ordinal: usize::MAX })
    }
}

impl Tag {
    /// What is wrong with it, if anything is.
    pub fn check(&self) -> Result<(), String> {
        let share = |n: f32| (0.0..=1.0).contains(&n);
        if !self.may.dim.is_none_or(share) {
            return Err("what it may `dim` to is an opacity, 0 to 1".into());
        }
        if !self.may.shrink.is_none_or(|k| k > 0.0 && k <= 1.0) {
            return Err("what it may `shrink` to is a share of its size, over 0 to 1".into());
        }
        if self.may.places.len() >= PLACES {
            return Err(format!("it may `move` to {} places at most", PLACES - 1));
        }
        if let Some(rest) = &self.rest {
            if rest.unless.is_none() && rest.watch.is_empty() {
                return Err("a `rest` says what use is: `unless` a condition, or numbers it `watch`es".into());
            }
            if !share(rest.to) {
                return Err("what it rests at (`to`) is an opacity, 0 to 1".into());
            }
        }
        Ok(())
    }

    /// Everything it binds.
    pub fn bounds_mut(&mut self) -> impl Iterator<Item = &mut Bound> {
        let topic = match &mut self.topic {
            Topic::Bind(bound) => Some(bound),
            Topic::Word(_) => None,
        };
        let (unless, watch) = match &mut self.rest {
            Some(rest) => (rest.unless.as_mut().map(|c| &mut c.bound), Some(rest.watch.iter_mut())),
            None => (None, None),
        };
        topic.into_iter().chain(unless).chain(watch.into_iter().flatten().map(|w| &mut w.0))
    }
}

/// Whether `about`, a moment's topics, names `topic`.
pub(crate) fn names(about: &str, topic: &str) -> bool {
    !topic.is_empty() && about.split(' ').any(|t| t == topic)
}

/// A moment as the values hold it.
#[derive(Serialize)]
struct Told<'a> {
    tension: f32,
    light: f32,
    about: &'a str,
    clear: [[f32; 4]; CLEAR],
}

/// The tension and the light as last told, carried from frame to frame: tension up at once, down
/// slowly; light followed as an eye does.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Mood {
    tension: f32,
    lull: f32,
    light: Option<f32>,
}

impl Mood {
    /// Take in `moment`, `dt` seconds after the last, and tell it in `values`.
    pub fn tell(&mut self, policy: &Policy, moment: &Moment<'_>, dt: f32, values: &mut Values) {
        let (tension, light) = (moment.tension.clamp(0.0, 1.0), moment.light.clamp(0.0, 1.0));
        if tension >= self.tension {
            (self.tension, self.lull) = (tension, 0.0);
        } else {
            self.lull += dt;
            if self.lull > policy.calm {
                self.tension = (self.tension - dt / policy.fall.max(1e-3)).max(tension);
            }
        }
        let seen = self.light.map_or(light, |was| was + (light - was) * (1.0 - (-dt / policy.adapt.max(1e-3)).exp()));
        self.light = Some(seen);
        let mut clear = [[0.0; 4]; CLEAR];
        for (to, from) in clear.iter_mut().zip(moment.clear) {
            *to = *from;
        }
        values.write(NAME, &Told { tension: self.tension, light: seen, about: moment.about, clear });
    }
}

/// Where a document finds the moment among the frame's values.
#[derive(Clone, Debug)]
pub(crate) struct Slots {
    tension: Bound,
    light: Bound,
    about: Bound,
    clear: [[Bound; 4]; CLEAR],
}

impl Slots {
    pub fn new() -> Slots {
        let name = |part: &str| Bound::new(&format!("{NAME}.{part}"));
        Slots {
            tension: name("tension"),
            light: name("light"),
            about: name("about"),
            clear: std::array::from_fn(|i| std::array::from_fn(|side| name(&format!("clear.{i}.{side}")))),
        }
    }

    pub fn bounds_mut(&mut self) -> impl Iterator<Item = &mut Bound> {
        [&mut self.tension, &mut self.light, &mut self.about].into_iter().chain(self.clear.iter_mut().flatten())
    }

    /// The moment `values` hold, on a screen `viewport` pixels, `scale` to the reference pixel.
    pub fn read<'v>(&self, policy: &Policy, values: Lookup<'v>, viewport: [f32; 2], scale: f32) -> Now<'v> {
        let number = |bound: &Bound, without: f32| values.get(bound).map_or(without, |v| v.number() as f32);
        let bright = policy.dark + (1.0 - policy.dark) * smoothstep(0.0, 1.0, number(&self.light, 1.0));
        let mut now = Now {
            tension: number(&self.tension, 0.0),
            bright: (bright * SHADES).round() / SHADES,
            about: match values.get(&self.about) {
                Some(Value::Text(about)) => about,
                _ => "",
            },
            clear: [[0.0; 4]; CLEAR],
            clears: 0,
        };
        let margin = policy.margin * scale;
        for sides in &self.clear {
            let [x0, y0, x1, y1] = std::array::from_fn(|i| number(&sides[i], 0.0) * viewport[i % 2]);
            if x1 > x0 && y1 > y0 {
                now.clear[now.clears] = [x0 - margin, y0 - margin, x1 + margin, y1 + margin];
                now.clears += 1;
            }
        }
        now
    }
}

/// The moment a frame is painted in.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Now<'v> {
    tension: f32,
    /// What a surface's colours are multiplied by.
    pub bright: f32,
    about: &'v str,
    /// The regions to keep clear, their margin round them, pixels.
    clear: [[f32; 4]; CLEAR],
    clears: usize,
}

impl Now<'_> {
    /// How much of `rect` (`[x, y, w, h]`) lies in the regions to keep clear, a share of it (what
    /// two regions share counted twice).
    fn covers(&self, [x, y, w, h]: [f32; 4]) -> f32 {
        if w <= 0.0 || h <= 0.0 {
            return 0.0;
        }
        self.clear[..self.clears]
            .iter()
            .map(|&[x0, y0, x1, y1]| ((x + w).min(x1) - x.max(x0)).max(0.0) * ((y + h).min(y1) - y.max(y0)).max(0.0))
            .sum::<f32>()
            / (w * h)
    }
}

/// How an element stands this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Stance {
    pub opacity: f32,
    /// Its size, of its own, and the point it shrinks toward, in fractions of it.
    pub scale: f32,
    pub toward: [f32; 2],
    /// How far from its own place, pixels.
    pub moved: [f32; 2],
}

/// An element's attention, kept from frame to frame.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct State {
    /// The last frame it was painted (0: never): coming back into the layout it is as the moment
    /// has it, and does not ease there.
    painted: u64,
    /// Yielding to the tension, and how far it has (0..1).
    tense: bool,
    yielded: f32,
    /// Out of a clear region's way by leaving or dimming, or by shrinking, and how far.
    way: Way,
    gone: f32,
    shrunk: f32,
    /// Seconds each of its places has been out of every clear region.
    free: [f32; PLACES],
    /// What it drew of itself when it was last seen, `[x, y, w, h]` from its top left.
    drew: Option<[f32; 4]>,
    /// Where it stands (0: its own place, else one of its [`May::places`]), how far it has faded
    /// in there, and the place it is on its way to: once it is, it goes, whatever the regions do
    /// meanwhile.
    place: usize,
    here: f32,
    going: Option<usize>,
    /// Seconds since it was last used, how far it rests, and the numbers it watches, folded.
    still: f32,
    rests: f32,
    watched: f64,
}

/// How an element keeps out of a clear region.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Way {
    #[default]
    Free,
    Shrunk,
    Gone,
}

/// What an element's stance is decided from this frame.
pub(crate) struct Facing<'a, 'v> {
    pub policy: &'a Policy,
    pub now: &'a Now<'v>,
    pub values: Lookup<'v>,
    pub viewport: [f32; 2],
    pub scale: f32,
    pub frame: u64,
    pub dt: f32,
    /// Nobody has seen how it stood (hidden until now, or starting over): it stands at once as the
    /// moment has it.
    pub anew: bool,
}

impl State {
    /// How the element of `tag`, laid out at `rect` (pixels), stands this frame.
    pub fn stand(&mut self, tag: &Tag, rect: [f32; 4], at: &Facing<'_, '_>) -> Stance {
        let Facing { policy, now, .. } = *at;
        let fresh = at.anew || self.painted + 1 != at.frame || self.painted == 0;
        self.painted = at.frame;
        let pace = |seconds: f32| if fresh { f32::INFINITY } else { at.dt / seconds.max(1e-3) };
        let (step, quick) = (pace(policy.ease), pace(policy.quick));
        let may = &tag.may;
        let wanted = names(
            now.about,
            match &tag.topic {
                Topic::Word(word) => word,
                Topic::Bind(bound) => match at.values.get(bound) {
                    Some(Value::Text(word)) => word,
                    _ => "",
                },
            },
        );

        // The tension: as little as it may do for it.
        let bears = if wanted { f32::INFINITY } else { policy.bears.of(tag.urgency) };
        self.tense = now.tension > bears - if self.tense { SLACK } else { 0.0 };
        toward(&mut self.yielded, self.tense, step);
        let mild = may.dim.is_some() || may.shrink.is_some();
        let dimmed = if mild {
            may.dim.unwrap_or(1.0)
        } else if may.leave {
            0.0
        } else {
            1.0
        };
        let small = may.shrink.unwrap_or(1.0);

        // The regions to keep clear: it moves, else shrinks out of them, else goes.
        let toward_edge = std::array::from_fn(|i| {
            let middle = (rect[i] + rect[i + 2] / 2.0) / at.viewport[i].max(1.0);
            if middle < 1.0 / 3.0 {
                0.0
            } else if middle > 2.0 / 3.0 {
                1.0
            } else {
                0.5
            }
        });
        let size = if self.tense { small } else { 1.0 };
        // How far from its own place (0) each of them is.
        let away = |place: usize| Place::from(rect, place.checked_sub(1).map(|i| may.places[i]), at);
        // (What it shows, not all the room it was laid out in.)
        let shows = self.drew.map_or(rect, |[x, y, w, h]| [rect[0] + x, rect[1] + y, w, h]);
        let stays = [rect[0] + rect[2] * toward_edge[0], rect[1] + rect[3] * toward_edge[1]];
        let in_the_way =
            |place: usize, size: f32| now.covers(moved(grown_about(shows, stays, size), away(place))) > TOUCHES;
        for (place, free) in self.free.iter_mut().enumerate().take(may.places.len() + 1) {
            *free = match in_the_way(place, size) {
                true => 0.0,
                false if fresh => f32::INFINITY,
                false => *free + at.dt,
            };
        }
        // The first of its places that is free, its own before the others.
        let free = self.free[..=may.places.len()].iter().position(|&free| free > policy.free);
        if fresh {
            (self.place, self.going) = (free.unwrap_or(0), None);
        }
        let blocked = self.free[self.place] == 0.0;
        let settled = self.free[self.place] > policy.settle;
        let calm = now.tension <= policy.bears.background;
        let home = self.place != 0 && self.free[0] > if calm { policy.settle } else { policy.home };
        self.going = self.going.or(if blocked { free } else { home.then_some(0) });
        if let Some(to) = self.going {
            // Out here, then in there, or where it is free by then.
            toward(&mut self.here, false, if blocked { quick } else { step });
            if self.here <= 0.0 {
                self.place = if self.free[to] > 0.0 { to } else { free.unwrap_or(to) };
                (self.way, self.going) = (Way::Free, None);
            }
        } else {
            toward(&mut self.here, true, step);
            self.way = match (blocked, may.shrink) {
                (true, Some(small)) if !in_the_way(self.place, small) => Way::Shrunk,
                (true, _) => Way::Gone,
                // Out of the way, and where it would be again is not in it yet.
                (false, _) if !settled => self.way,
                (false, _) => Way::Free,
            };
        }
        for (t, way) in [(&mut self.gone, Way::Gone), (&mut self.shrunk, Way::Shrunk)] {
            let on = self.way == way;
            toward(t, on, if on { quick } else { step });
        }
        let kept = if may.leave { 0.0 } else { may.dim.unwrap_or(1.0) };

        // Unused for long enough, it rests.
        let mut opacity = 1.0;
        if let Some(rest) = &tag.rest {
            let mut watched = 0.0;
            for (i, Watched(bound)) in rest.watch.iter().enumerate() {
                watched +=
                    at.values.get(bound).map_or(0.0, Value::number) * (1.0 + i as f64 * std::f64::consts::SQRT_2);
            }
            let kept_up = wanted || rest.unless.as_ref().is_some_and(|c| c.holds(at.values.get(&c.bound)));
            let changed = (watched - self.watched).abs() > 1e-6;
            self.watched = watched;
            self.still = if kept_up || at.anew {
                0.0
            } else if fresh {
                // Its first frame says nothing of what changed: unused until it is.
                rest.after
            } else if changed {
                0.0
            } else {
                self.still + at.dt
            };
            toward(&mut self.rests, self.still >= rest.after, step);
            opacity = mix(1.0, rest.to, self.rests);
        }
        let yielded = mix(1.0, dimmed, self.yielded).min(mix(1.0, kept, self.gone));
        Stance {
            opacity: opacity * yielded * ease(self.here),
            scale: mix(1.0, small, self.yielded.max(self.shrunk)),
            toward: toward_edge,
            moved: away(self.place),
        }
    }
}

impl State {
    /// Take in the `quads` it drew this frame from `at` (its top left), `size` times as large as it is
    /// laid out and `opacity` opaque: the next is to know what of it is in the way.
    pub fn drew(&mut self, at: [f32; 2], size: f32, opacity: f32, quads: &[Quad]) {
        let mut held: Option<[f32; 4]> = None;
        let soft = (SOFT * size).max(1.0);
        for quad in quads {
            let [_, border, _, feather] = quad.shape;
            let edge = if border > 0.0 { quad.border_color[3] } else { 0.0 };
            if feather <= soft && quad.color[3].max(quad.color_bottom[3]).max(edge) > FAINT * opacity {
                let [x, y, w, h] = quad.rect;
                let [x0, y0, x1, y1] = held.unwrap_or([x, y, x, y]);
                held = Some([x0.min(x), y0.min(y), x1.max(x + w), y1.max(y + h)]);
            }
        }
        if let Some([x0, y0, x1, y1]) = held {
            self.drew = Some([x0 - at[0], y0 - at[1], x1 - x0, y1 - y0].map(|n| n / size));
        }
    }
}

fn moved([x, y, w, h]: [f32; 4], [dx, dy]: [f32; 2]) -> [f32; 4] {
    [x + dx, y + dy, w, h]
}

/// Take `t` (0..1) `step` nearer 1 (`on`) or 0.
fn toward(t: &mut f32, on: bool, step: f32) {
    *t = if on { (*t + step).min(1.0) } else { (*t - step).max(0.0) };
}

fn ease(t: f32) -> f32 {
    smoothstep(0.0, 1.0, t)
}

/// From `a` to `b`, `t` of the way (eased at both ends).
fn mix(a: f32, b: f32, t: f32) -> f32 {
    if t >= 1.0 { b } else { a + (b - a) * ease(t) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Ui;

    const DT: f32 = 1.0 / 60.0;

    /// A document 1000 × 500 with `children` (absolute, on a screen of that size) and the default
    /// policy.
    fn ui_of(children: &str) -> Ui {
        let doc = format!(
            r#"{{"reference_height": 500, "root": {{"style": {{"width": 1000, "height": 500}}, "children": [{children}]}}}}"#
        );
        Ui::load("doc.json", &|path| (path == "doc.json").then(|| doc.clone().into_bytes())).unwrap()
    }

    /// A white box `id` at `x, y`, 100 × 50, with `more` fields.
    fn block(id: &str, x: u32, y: u32, more: &str) -> String {
        format!(
            r##"{{"id": "{id}", "fill": "#ffffff", {more}, "style":
                {{"position": "absolute", "left": {x}, "top": {y}, "width": 100, "height": 50}}}}"##
        )
    }

    /// `ui` for `seconds` of `moment`, every frame's `[x, y, w, h]` and opacity of `id`.
    fn run(ui: &mut Ui, id: &str, moment: &Moment<'_>, seconds: f32, values: &mut Values) -> Vec<([f32; 4], f32)> {
        (0..(seconds / DT).round() as usize)
            .map(|_| {
                ui.attend(moment, DT, values);
                ui.frame(1000.0, 500.0, values, DT);
                let node = ui.report().nodes.iter().find(|n| n.id == id).unwrap();
                (node.rect, node.opacity)
            })
            .collect()
    }

    fn tense(tension: f32) -> Moment<'static> {
        Moment { tension, ..Moment::CALM }
    }

    #[test]
    fn an_element_leaves_a_moment_too_tense_for_it_and_is_back_once_it_has_been_calm() {
        let mut ui = ui_of(&block("map", 10, 10, r#""attention": "background""#));
        let mut v = Values::new();
        assert!(run(&mut ui, "map", &Moment::CALM, 0.2, &mut v).iter().all(|n| n.1 == 1.0), "there from the first");
        let leaving = run(&mut ui, "map", &tense(1.0), 0.5, &mut v);
        assert!(leaving[2].1 > 0.5 && leaving.last().unwrap().1 == 0.0, "it eases out: {leaving:?}");
        assert!(leaving.windows(2).all(|w| w[1].1 <= w[0].1), "and never flickers");
        // A lull between two blows is no calm.
        assert!(run(&mut ui, "map", &tense(0.0), 1.0, &mut v).iter().all(|n| n.1 == 0.0));
        run(&mut ui, "map", &tense(1.0), 0.1, &mut v);
        let back = run(&mut ui, "map", &tense(0.0), 4.0, &mut v);
        assert!(back.last().unwrap().1 == 1.0 && back.windows(2).all(|w| w[1].1 >= w[0].1));
    }

    #[test]
    fn each_urgency_bears_its_own_and_what_the_moment_is_about_is_wanted_however_tense() {
        let blocks = [
            block("a", 0, 0, r#""attention": "useful""#),
            block("b", 0, 60, r#""attention": "wanted""#),
            block("c", 0, 120, r#""attention": "vital""#),
            block("d", 0, 180, r#""attention": {"urgency": "background", "for": "parry"}"#),
            block("e", 0, 240, r#""attention": {"urgency": "background", "for": "$tip.topic"}"#),
        ];
        let mut ui = ui_of(&blocks.join(","));
        let mut v = Values::new();
        v.set("tip.topic", "dodge");
        let mut all = |tension, about| {
            ui.attend(&Moment { tension, about, ..Moment::CALM }, 10.0, &mut v);
            for _ in 0..60 {
                ui.frame(1000.0, 500.0, &v, DT);
            }
            ui.report().nodes.iter().map(|n| n.opacity).collect::<Vec<_>>()
        };
        assert_eq!(all(0.6, ""), [0.4, 1.0, 1.0, 0.0, 0.0]);
        assert_eq!(all(1.0, "parry stamina"), [0.4, 0.6, 1.0, 1.0, 0.0]);
        assert_eq!(all(1.0, "dodge"), [0.4, 0.6, 1.0, 0.0, 1.0]);
    }

    #[test]
    fn a_region_that_comes_and_goes_has_an_element_move_once_and_never_flicker() {
        let mut ui =
            ui_of(&block("tag", 400, 100, r#""attention": {"urgency": "vital", "may": {"move": [[200, 0]]}}"#));
        let mut v = Values::new();
        run(&mut ui, "tag", &tense(1.0), 0.1, &mut v);
        let foe = [[0.35, 0.1, 0.55, 0.5]];
        let seen: Vec<_> = (0..60)
            .flat_map(|i| {
                run(&mut ui, "tag", &Moment { clear: if i % 2 == 0 { &foe } else { &[] }, ..tense(1.0) }, DT, &mut v)
            })
            .collect();
        let there = seen.iter().position(|n| n.0[0] == 600.0).unwrap();
        assert!(seen[..there].windows(2).all(|w| w[1].1 <= w[0].1), "out: {seen:?}");
        assert!(seen[there..].windows(2).all(|w| w[1].1 >= w[0].1 && w[1].0[0] == 600.0), "and in: {seen:?}");
        assert_eq!(seen.last().unwrap().1, 1.0);
    }

    #[test]
    fn an_element_is_in_the_way_where_it_draws_not_in_all_its_room() {
        let mut ui = ui_of(
            r##"{"id": "row", "style": {"position": "absolute", "left": 200, "top": 100, "width": 600, "height": 60},
                "attention": {"urgency": "vital", "may": {"move": [[0, 300]]}},
                "children": [{"id": "tag", "fill": "#ffffff", "style": {"width": 100, "height": 60}}]}"##,
        );
        let mut v = Values::new();
        run(&mut ui, "tag", &tense(1.0), 0.1, &mut v);
        let beside = [[0.5, 0.1, 0.7, 0.4]];
        let seen = run(&mut ui, "tag", &Moment { clear: &beside, ..tense(1.0) }, 1.0, &mut v);
        assert!(seen.iter().all(|n| n.0[1] == 100.0 && n.1 == 1.0), "beside what it draws: {seen:?}");
        let over = [[0.25, 0.1, 0.5, 0.4]];
        let seen = run(&mut ui, "tag", &Moment { clear: &over, ..tense(1.0) }, 1.0, &mut v);
        assert_eq!(seen.last().unwrap().0[1], 400.0, "over it: {seen:?}");
    }

    #[test]
    fn a_place_free_for_a_blink_is_no_place_to_go() {
        let mut ui = ui_of(&block(
            "tag",
            400,
            100,
            r#""attention": {"urgency": "vital", "may": {"move": [[200, 0], [0, 300]]}}"#,
        ));
        let mut v = Values::new();
        // Beside it something passes back and forth; over it, all the while from the second on.
        let (beside, both) = ([[0.6, 0.1, 0.8, 0.5]], [[0.35, 0.1, 0.8, 0.5]]);
        for i in 0..30 {
            let clear: &[_] = if i % 5 < 4 { &beside } else { &[] };
            run(&mut ui, "tag", &Moment { clear, ..tense(1.0) }, DT, &mut v);
        }
        let seen: Vec<_> = (0..60)
            .flat_map(|i| {
                let over = [[0.35, 0.1, 0.55, 0.5]];
                run(&mut ui, "tag", &Moment { clear: if i % 5 < 4 { &both } else { &over }, ..tense(1.0) }, DT, &mut v)
            })
            .collect();
        assert!(seen.iter().all(|n| n.0[0] == 400.0), "never beside: {seen:?}");
        assert_eq!((seen.last().unwrap().0[1], seen.last().unwrap().1), (400.0, 1.0));
    }

    #[test]
    fn what_comes_into_view_over_a_clear_region_is_in_its_free_place_from_the_first() {
        let mut ui = ui_of(&block(
            "tag",
            400,
            100,
            r#""visible": "$shown", "reset": "$whose", "attention":
            {"urgency": "vital", "may": {"move": [[0, 60], [200, 0]]}}"#,
        ));
        let mut v = Values::new();
        v.set("shown", false);
        v.set("whose", 1);
        let foe = [[0.35, 0.1, 0.55, 0.5]];
        run(&mut ui, "tag", &Moment::CALM, 0.1, &mut v);
        run(&mut ui, "tag", &Moment { clear: &foe, ..Moment::CALM }, 0.1, &mut v);
        v.set("shown", true);
        let shown = run(&mut ui, "tag", &Moment { clear: &foe, ..Moment::CALM }, 0.1, &mut v);
        assert_eq!(shown[0], ([600.0, 100.0, 100.0, 50.0], 1.0), "{shown:?}");
        // Another one in its slot, the foe gone: at home.
        v.set("whose", 2);
        assert_eq!(run(&mut ui, "tag", &tense(0.9), 0.1, &mut v)[0], ([400.0, 100.0, 100.0, 50.0], 1.0));
    }

    #[test]
    fn an_element_in_the_way_moves_to_a_free_place_and_is_never_seen_crossing_to_it() {
        let mut ui = ui_of(&block(
            "tag",
            400,
            100,
            r#""attention": {"urgency": "vital", "may": {"move": [[0, 60], [200, 0]]}}"#,
        ));
        let mut v = Values::new();
        run(&mut ui, "tag", &Moment::CALM, 0.1, &mut v);
        // The foe where it stands, and where its first place is.
        let foe = [[0.35, 0.1, 0.55, 0.5]];
        let moving = run(&mut ui, "tag", &Moment { clear: &foe, ..Moment::CALM }, 1.0, &mut v);
        assert_eq!(moving.last().unwrap(), &([600.0, 100.0, 100.0, 50.0], 1.0));
        let jump = moving.iter().position(|n| n.0[0] == 600.0).unwrap();
        assert!(moving[..jump].iter().all(|n| n.0[0] == 400.0), "it stands in one place or the other");
        assert!(moving[jump - 1].1 < 0.05 || moving[jump].1 < 0.05, "and changes while it cannot be seen");
        // The foe gone: home, once it is calm (or its place long free).
        let still = run(&mut ui, "tag", &tense(0.9), Policy::default().home - 0.5, &mut v);
        assert!(still.iter().all(|n| n.0[0] == 600.0 && n.1 == 1.0), "not while the fight goes on: {still:?}");
        let back = run(&mut ui, "tag", &Moment::CALM, 4.5, &mut v);
        assert_eq!(back.last().unwrap(), &([400.0, 100.0, 100.0, 50.0], 1.0));
    }

    #[test]
    fn a_place_may_be_an_edge_of_the_screen_whatever_its_size() {
        let mut ui =
            ui_of(&block("bar", 450, 440, r#""attention": {"urgency": "vital", "may": {"move": ["left", "right"]}}"#));
        let mut v = Values::new();
        // The foe over the middle and all of the left.
        let foe = [[0.0, 0.2, 0.6, 1.0]];
        let last = run(&mut ui, "bar", &Moment { clear: &foe, ..Moment::CALM }, 1.0, &mut v).pop().unwrap();
        assert_eq!(last, ([1000.0 - 24.0 - 100.0, 440.0, 100.0, 50.0], 1.0));
    }

    #[test]
    fn an_element_with_nowhere_to_go_shrinks_out_of_the_way_or_goes() {
        let blocks = [
            // In the corner: at half its size it is clear of the foe.
            block("small", 0, 0, r#""attention": {"urgency": "vital", "may": {"shrink": 0.5, "leave": true}}"#),
            block("list", 0, 100, r#""attention": "wanted""#),
            block("health", 0, 200, r#""attention": "vital""#),
            block("clear", 0, 400, r#""attention": "background""#),
        ];
        let mut ui = ui_of(&blocks.join(","));
        let mut v = Values::new();
        let foe = [[0.06, 0.0, 0.5, 0.6]];
        run(&mut ui, "small", &Moment { clear: &foe, ..Moment::CALM }, 1.0, &mut v);
        let at = |ui: &Ui, id: &str| {
            let n = ui.report().nodes.iter().find(|n| n.id == id).unwrap();
            (n.rect, n.opacity)
        };
        assert_eq!(at(&ui, "small"), ([0.0, 0.0, 50.0, 25.0], 1.0), "toward its corner");
        assert_eq!(at(&ui, "list").1, 0.0);
        assert!((at(&ui, "health").1 - 0.3).abs() < 1e-4, "never gone altogether");
        assert_eq!(at(&ui, "clear").1, 1.0);
    }

    #[test]
    fn a_foe_at_the_edge_of_an_element_does_not_make_it_flicker() {
        let mut ui = ui_of(&block("list", 0, 100, r#""attention": "wanted""#));
        let mut v = Values::new();
        let mut last = 1.0;
        for frame in 0..240 {
            let left = if frame / 10 % 2 == 0 { 0.05 } else { 0.2 };
            let foe = [[left, 0.0, 0.5, 1.0]];
            let shown = run(&mut ui, "list", &Moment { clear: &foe, ..Moment::CALM }, DT, &mut v)[0].1;
            assert!(shown <= last, "frame {frame}: {last} then {shown}");
            last = shown;
        }
        assert_eq!(last, 0.0);
    }

    #[test]
    fn what_is_unused_rests_and_is_back_the_moment_it_changes() {
        let mut ui = ui_of(&block(
            "mana",
            0,
            0,
            r#""attention": {"rest": {"watch": ["$mana", "$spells"], "unless": "$casting", "after": 1, "to": 0.2}}"#,
        ));
        let mut v = Values::new();
        for (name, value) in [("mana", 1.0), ("spells", 2.0), ("casting", 0.0)] {
            v.set(name, value);
        }
        let first = run(&mut ui, "mana", &Moment::CALM, 0.1, &mut v);
        assert!(first.iter().all(|n| (n.1 - 0.2).abs() < 1e-4), "nothing has used it yet: {first:?}");
        v.set("mana", 0.6);
        let used = run(&mut ui, "mana", &Moment::CALM, 0.9, &mut v);
        assert!(used[0].1 > 0.2 && used.last().unwrap().1 == 1.0);
        assert!((run(&mut ui, "mana", &Moment::CALM, 1.0, &mut v).last().unwrap().1 - 0.2).abs() < 1e-4);
        v.set("casting", 1.0);
        assert_eq!(run(&mut ui, "mana", &Moment::CALM, 3.0, &mut v).last().unwrap().1, 1.0, "in use all along");
    }

    #[test]
    fn a_surface_is_as_bright_as_its_scene_and_one_on_another_is_dimmed_once() {
        let mut ui = ui_of(
            r##"{"id": "sheet", "surface": true, "fill": "#ffffff", "style": {"width": 100, "height": 50}, "children": [
                {"surface": true, "fill": "#ffffff", "style": {"width": 10, "height": 10}}]},
                {"fill": "#ffffff", "style": {"width": 10, "height": 10}}"##,
        );
        let mut v = Values::new();
        let mut colors = |light| {
            ui.attend(&Moment { light, ..Moment::CALM }, 100.0, &mut v);
            ui.frame(1000.0, 500.0, &v, DT).quads.iter().map(|q| q.color).collect::<Vec<_>>()
        };
        assert_eq!(colors(1.0), [[1.0; 4]; 3]);
        let dark = Policy::default().dark;
        let dimmed = [dark, dark, dark, 1.0];
        assert_eq!(colors(0.0), [dimmed, dimmed, [1.0; 4]], "a mark on the world is as bright as ever");
    }

    #[test]
    fn a_frame_told_no_moment_is_calm_and_asks_for_none() {
        let mut ui = ui_of(&block("map", 10, 10, r#""surface": true, "attention": "background""#));
        let paint = ui.frame(1000.0, 500.0, &Values::new(), DT);
        assert_eq!(paint.quads[0].color, [1.0; 4]);
        assert!(ui.report().warnings.is_empty(), "{:?}", ui.report().warnings);
    }

    #[test]
    fn what_an_attention_cannot_say_is_refused() {
        for (attention, why) in [
            (r#""urgent""#, "unknown variant `urgent`"),
            (r#"{"may": {"dim": 2}}"#, "an opacity"),
            (r#"{"may": {"shrink": 0}}"#, "a share of its size"),
            (r#"{"rest": {"after": 2}}"#, "says what use is"),
            (r#"{"rest": {"watch": ["mana"]}}"#, "a value, \"$name\""),
            (r#"{"may": {"wait": true}}"#, "unknown field `wait`"),
        ] {
            let doc = format!(r#"{{"root": {{"attention": {attention}}}}}"#);
            let error = Ui::load("doc.json", &|_| Some(doc.clone().into_bytes())).err().expect(attention).to_string();
            assert!(error.contains(why), "{attention}: {error}");
        }
    }
}
