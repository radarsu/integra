//! From what each picture shows to what is wrong with the take: a code per fault, the stretches of
//! the take that have it, and how bad that is.

use std::collections::BTreeMap;

use crate::measures::measures;
use crate::look::{Body, Grid, HUES, Look, Mark, SMALL};
use crate::pixels::{View, at_share, chroma, dot, luma, unit};
use crate::report::{About, FORMAT, Finding, Level, MOMENTS, Moment, Report, Unjudged};
use crate::rules::{Rules, past};
use crate::struck::Answer;
use crate::take::{Camera, Picture, Take, Thing};

/// What is known of a fault before any take is looked at.
struct Code {
    id: &'static str,
    title: &'static str,
    advice: &'static str,
    /// How much a fault of its kind matters (0..1).
    weight: f32,
    /// How much of the take having it is as bad as can be (a share of its time).
    much: f32,
    /// Shorter than this it does not count, and two stretches this near are one (seconds).
    least_s: f32,
    bridge_s: f32,
}

const CODES: [Code; 25] = [
    code("foe-small", "the foe is too small while it attacks", 0.9, 0.3, 0.2, 0.3, "bring the camera nearer or narrow its view while a foe attacks: it should fill the frame it acts in"),
    code("foe-cut", "the foe's head is out of the picture", 0.9, 0.2, 0.15, 0.3, "frame the foe by its head and its feet, not by its middle: back off or tilt up as it nears"),
    code("looking-down", "the camera looks down on the fight", 1.0, 0.2, 0.2, 0.3, "limit how far down the camera pitches at a foe on your level; go round what blocks it rather than over it"),
    code("wide-view", "the view is too wide", 0.5, 0.3, 0.15, 0.3, "keep the field of view of a fight steady; get speed from the camera's distance, not from its lens"),
    code("guides-over-foe", "guides lie over the foe", 0.8, 0.2, 0.15, 0.2, "draw a guide on the ground behind whoever stands on it, never over a body"),
    code("guides-many", "too many kinds of guide at once", 0.7, 0.3, 0.2, 0.3, "show the one guide the next second needs; let the others wait or fade"),
    code("guides-large", "guides cover too much of the picture", 0.7, 0.2, 0.15, 0.2, "draw the edge of a danger, not its whole area, and only while it can still be left"),
    code("interface-over-foe", "the interface lies over the foe", 0.9, 0.15, 0.2, 0.5, "keep cards and panels to the picture's edges while a foe is on screen, or hold them until it is over"),
    code("interface-glare", "panels are the brightest thing in a dark world", 0.4, 0.8, 0.5, 1.0, "darken the panels, or let them follow the world's light"),
    code("white-out", "the picture burns out to white", 0.9, 0.08, 0.05, 0.1, "lower the light, the opacity or the size of what burns: a flash needs a few pixels, not the picture"),
    code("crushed", "a figure is a black silhouette", 0.8, 0.3, 0.4, 0.3, "give figures light of their own (a rim, a fill, a floor under the shadows), or something lighter behind them"),
    code("bodies-inside", "a body stands in another's place", 0.9, 0.1, 0.1, 0.2, "make the body that stops you as large as the one drawn, and push out whoever is in it"),
    code("impact-unanswered", "a blow lands and the struck body shows nothing", 1.0, 0.02, 0.0, 0.0, "answer every blow in the struck body itself: a flinch, a recoil, a step back, a cut that stays"),
    code("body-flash", "a whole body flashes", 0.7, 0.05, 0.0, 0.1, "light the place that was struck, not the whole body"),
    code("flat-fill", "a flat shape with straight edges fills the picture", 1.0, 0.05, 0.0, 0.1, "give the shape a texture, a soft edge and a fade along it: a mesh of one colour reads as a mistake"),
    code("colour-flood", "one colour floods the picture", 0.7, 0.1, 0.1, 0.2, "keep an effect's colour to its core and its light to what is near it"),
    code("floor-dyed", "a light dyes the floor round the player", 0.6, 0.25, 0.1, 0.3, "weaken the light an effect throws or take its colour out of it: the floor keeps its own under a charge"),
    code("camera-fast", "the camera turns too fast", 0.8, 0.05, 0.05, 0.15, "cap how fast the camera turns onto its target; let it arrive late rather than whip"),
    code("camera-jerk", "the camera jerks", 0.6, 0.02, 0.0, 0.1, "ease the camera's speed, not only its place: a turn starts and stops over a tenth of a second"),
    code("ground-pop", "something pops onto the ground", 0.7, 0.05, 0.0, 0.1, "fade or grow a mark onto the ground under what makes it"),
    code("long-frame", "a frame takes too long", 1.0, 0.03, 0.0, 0.05, "find what the frame waited for: build it ahead, spread it over frames or take it off the frame's thread"),
    code("own-lost", "you are not in your own picture", 0.8, 0.1, 0.3, 0.3, "keep the player whole in the frame: the camera backs off or rises before their feet reach its edge"),
    code("view-filled", "a body fills the view", 0.7, 0.1, 0.1, 0.2, "fade or push aside whatever comes between the camera and the fight: a tail, a limb, a wall"),
    code("mark-outshouts", "a harmless mark is louder than a warning beside it", 0.7, 0.15, 0.15, 0.3, "give what warns of harm the strongest light on the ground; draw the rest thinner and darker than it"),
    code("white-patch", "a patch of the floor is burnt white", 0.6, 0.3, 0.1, 0.3, "lower the light an effect throws on the ground under it, or its reach: no patch of floor is paper white"),
];

const fn code(
    id: &'static str,
    title: &'static str,
    weight: f32,
    much: f32,
    least_s: f32,
    bridge_s: f32,
    advice: &'static str,
) -> Code {
    Code { id, title, advice, weight, much, least_s, bridge_s }
}

/// A picture (its place in the take) that has a fault: how badly (0..1), and what is to be seen.
struct Spot {
    picture: usize,
    bad: f32,
    said: String,
    bounds: Option<[f32; 4]>,
}

/// Where a code's marks go, or why it has none.
struct Verdicts {
    marks: BTreeMap<&'static str, Vec<Spot>>,
    unjudged: Vec<Unjudged>,
}

impl Verdicts {
    fn mark(&mut self, code: &'static str, picture: usize, bad: Option<f32>, bounds: Option<[f32; 4]>, said: impl FnOnce() -> String) {
        let marks = self.marks.entry(code).or_default();
        if let Some(bad) = bad {
            marks.push(Spot { picture, bad, said: said(), bounds });
        }
    }

    fn unjudged(&mut self, codes: &[&str], why: &str) {
        self.unjudged.extend(codes.iter().map(|c| Unjudged { code: (*c).into(), why: why.into() }));
    }
}

/// The whole take judged.
pub fn judge(take: &Take, looks: &[Look], grid: &Grid, answers: &[Answer], rules: &Rules) -> Report {
    let mut v = Verdicts { marks: BTreeMap::new(), unjudged: Vec::new() };
    framing(take, looks, rules, &mut v);
    covering(looks, rules, &mut v);
    light(take, looks, rules, &mut v);
    bodies(take, looks, rules, &mut v);
    impacts(take, answers, rules, &mut v);
    camera(take, rules, &mut v);
    dyes(take, looks, grid, rules, &mut v);
    pops(take, looks, grid, rules, &mut v);
    frames(take, rules, &mut v);
    let mut findings: Vec<Finding> = Vec::new();
    let mut clean = Vec::new();
    for code in &CODES {
        let marks = v.marks.remove(code.id).unwrap_or_default();
        if v.unjudged.iter().any(|u| u.code == code.id) {
            continue;
        }
        match finding(code, marks, take) {
            Some(found) => findings.push(found),
            None => clean.push(code.id.to_owned()),
        }
    }
    findings.sort_by(|a, b| b.score.total_cmp(&a.score));
    let about = About {
        pictures: take.pictures.len(),
        seconds: hundredths(take.seconds()),
        step_s: thousandths(take.step()),
        from: take.pictures.first().map_or(0, |p| p.frame),
        to: take.pictures.last().map_or(0, |p| p.frame),
        impacts: take.impacts.len(),
        told: take.told,
    };
    let measures = measures(take, looks, answers, rules);
    Report { format: FORMAT, take: about, findings, clean, unjudged: v.unjudged, measures, rules: rules.clone(), against: None }
}

fn hundredths(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

fn thousandths(v: f32) -> f32 {
    (v * 1000.0).round() / 1000.0
}

/// `marks` as one finding: its stretches, worst first.
fn finding(code: &Code, mut marks: Vec<Spot>, take: &Take) -> Option<Finding> {
    marks.sort_by_key(|m| m.picture);
    let (at, step) = (|m: &Spot| take.pictures[m.picture].at, take.step());
    let mut runs: Vec<Vec<Spot>> = Vec::new();
    for mark in marks {
        match runs.last_mut() {
            Some(run) if run.last().is_some_and(|last| at(&mark) - at(last) <= code.bridge_s.max(step * 1.5)) => run.push(mark),
            _ => runs.push(vec![mark]),
        }
    }
    let mut moments: Vec<Moment> = runs
        .into_iter()
        .filter_map(|run| {
            let (first, last) = (run.first()?.picture, run.last()?.picture);
            let seconds = take.pictures[last].at - take.pictures[first].at + step;
            // A stretch says nothing of a picture it bridges.
            if (run.len() as f32 * step).min(seconds) < code.least_s {
                return None;
            }
            let worst = run.into_iter().max_by(|a, b| a.bad.total_cmp(&b.bad))?;
            let picture = &take.pictures[worst.picture];
            Some(Moment {
                at_s: hundredths(take.pictures[first].at),
                seconds: hundredths(seconds),
                from: take.pictures[first].frame,
                frame: picture.frame,
                to: take.pictures[last].frame,
                score: hundredths(0.75 * worst.bad + 0.25 * (seconds / 2.0).min(1.0)),
                said: worst.said,
                picture: picture.full.clone(),
                bounds: worst.bounds.map(|b| b.map(thousandths)),
            })
        })
        .collect();
    let seconds: f32 = moments.iter().map(|m| m.seconds).sum();
    moments.sort_by(|a, b| b.score.total_cmp(&a.score));
    let worst = moments.first()?.score;
    let share = (seconds / (take.seconds() + step)).min(1.0);
    let score = hundredths(code.weight * (0.25 + 0.4 * worst + 0.35 * (share / code.much).min(1.0)));
    let times = moments.len();
    moments.truncate(MOMENTS);
    Some(Finding {
        code: code.id.into(),
        title: code.title.into(),
        level: Level::of(score),
        score,
        times,
        seconds: hundredths(seconds),
        share: thousandths(share),
        advice: code.advice.into(),
        moments,
    })
}

fn percent(share: f32) -> String {
    let p = share * 100.0;
    if p < 10.0 { format!("{p:.1}%") } else { format!("{p:.0}%") }
}

/// The middle of what `value` is over the pictures within `within` seconds of each.
fn usual(take: &Take, within: f32, value: impl Fn(usize) -> f32) -> Vec<f32> {
    let n = take.pictures.len();
    let (mut from, mut to) = (0, 0);
    (0..n)
        .map(|i| {
            let at = take.pictures[i].at;
            while take.pictures[from].at < at - within {
                from += 1;
            }
            while to < n && take.pictures[to].at <= at + within {
                to += 1;
            }
            let mut values: Vec<f32> = (from..to).map(&value).collect();
            let k = values.len() / 2;
            *values.select_nth_unstable_by(k, f32::total_cmp).1
        })
        .collect()
}

/// How the foe is framed.
fn framing(take: &Take, looks: &[Look], rules: &Rules, v: &mut Verdicts) {
    let codes = ["foe-small", "foe-cut", "looking-down"];
    if !take.pictures.iter().any(|p| p.lock.is_some() || p.things.iter().any(|t| t.foe)) {
        v.unjudged(&codes, "no foe in the take");
    }
    // How tall each foe is, as most of its pictures show it whole or more.
    let mut tall: BTreeMap<Option<u64>, Vec<f32>> = BTreeMap::new();
    for p in &take.pictures {
        if let (Some((_, foe)), Some(camera)) = (p.foe(), &p.camera)
            && let Some(far) = foe.distance_m
        {
            let height = (foe.bounds[3] - foe.bounds[1]) * 2.0 * far * (camera.fov_y * 0.5).tan();
            tall.entry(foe.entity).or_default().push(height);
        }
    }
    let tall: BTreeMap<Option<u64>, f32> = tall
        .into_iter()
        .map(|(entity, mut heights)| {
            heights.sort_by(f32::total_cmp);
            (entity, heights[heights.len() * 3 / 4])
        })
        .collect();
    for (i, (p, look)) in take.pictures.iter().zip(looks).enumerate() {
        let foe = look.foe.as_ref();
        if let Some(foe) = foe.filter(|f| f.attacks) {
            let size = tall.get(&foe.entity).map_or(1.0, |h| (h / 3.5).clamp(0.2, 1.0));
            let least = rules.foe_least * size;
            v.mark("foe-small", i, past(1.0 - foe.share / least, [0.0, 1.0]).filter(|b| *b > 0.0), Some(foe.bounds), || {
                format!("{} attacks at {} of the picture (at least {})", foe.name, percent(foe.share), percent(least))
            });
        }
        let lost = p.lock.is_some_and(|l| !p.things.iter().any(|t| t.entity == Some(l)));
        if lost {
            v.mark("foe-cut", i, Some(1.0), None, || "the foe the camera is held onto is nowhere in the picture".into());
        } else if let Some(foe) = foe.filter(|f| f.attacks || f.entity == p.lock) {
            let (bad, said) = match foe.head {
                Some(None) => (Some(1.0), "behind the camera".to_owned()),
                Some(Some([x, y])) => {
                    let ways = [(-y, "above"), (y - 1.0, "below"), (-x, "left of"), (x - 1.0, "right of")];
                    let (out, way) = ways.into_iter().max_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or((0.0, ""));
                    (past(out, [0.0, 0.4]).map(|b| 0.3 + 0.7 * b), format!("{} {way} the picture", percent(out)))
                }
                // Where its head is is not said: its body goes on past the top edge.
                None => (past(foe.cut, [0.25, 0.9]).map(|b| 0.3 + 0.7 * b), "cut off by the top of".to_owned() + " the picture"),
            };
            v.mark("foe-cut", i, bad, Some(foe.bounds), || match foe.head {
                Some(_) => format!("{}'s head is {said}", foe.name),
                None => format!("{} is {said}", foe.name),
            });
        }
        // On a level with you: under a cliff or up a tower it is only seen from there.
        let level = match (foe.and_then(|f| f.at), look.own.as_ref().and_then(|o| o.at)) {
            (Some(foe), Some(own)) => foe[1] > own[1] - 4.0,
            (None, _) => p.lock.is_some(),
            _ => true,
        };
        if level && (foe.is_some() || p.lock.is_some()) {
            v.mark("looking-down", i, past(look.down, rules.down), None, || format!("it looks {:.0} degrees down", look.down));
        }
        v.mark("wide-view", i, past(look.wide, rules.wide), None, || format!("a view {:.0} degrees high", look.wide));
    }
}

/// What lies over the picture: guides and the interface.
fn covering(looks: &[Look], rules: &Rules, v: &mut Verdicts) {
    for (i, look) in looks.iter().enumerate() {
        let guides: Vec<&Mark> = look.guides.iter().filter(|g| !rules.not_guides.contains(&g.name)).collect();
        let kinds = guides.len() as f32;
        let names = || guides.iter().map(|g| format!("{} {}", g.name, percent(g.share))).collect::<Vec<_>>().join(", ");
        v.mark("guides-many", i, past(kinds, rules.guide_kinds).filter(|b| *b > 0.0), None, || format!("{kinds:.0} kinds: {}", names()));
        let all: f32 = guides.iter().map(|g| g.share).sum();
        v.mark("guides-large", i, past(all, rules.guides_share), None, || format!("{} of the picture: {}", percent(all), names()));
        if !rules.danger.is_empty() {
            let warns = |g: &&&Mark| rules.danger.contains(&g.name);
            let danger = guides.iter().filter(warns).max_by(|a, b| a.loud.total_cmp(&b.loud));
            let other = guides.iter().filter(|g| !warns(g)).max_by(|a, b| a.loud.total_cmp(&b.loud));
            if let (Some(danger), Some(other)) = (danger, other) {
                v.mark("mark-outshouts", i, past(other.loud / danger.loud.max(1.0), rules.louder), Some(other.bounds), || {
                    format!("{} steps {:.0} out of the ground, {} only {:.0}", other.name, other.loud, danger.name, danger.loud)
                });
            }
        }
        if let Some(foe) = look.foe.as_ref().filter(|f| f.share >= rules.body_counts) {
            v.mark("guides-over-foe", i, past(foe.guided, rules.guides_over_foe), Some(foe.bounds), || {
                format!("guides over {} of {}", percent(foe.guided), foe.name)
            });
            let head = past(foe.head_covered, rules.interface_over_head).map(|b| 0.4 + 0.6 * b);
            let body = past(foe.covered, rules.interface_over_foe);
            v.mark("interface-over-foe", i, head.into_iter().chain(body).max_by(f32::total_cmp), Some(foe.bounds), || {
                format!("over {} of {}'s head and {} of all of it", percent(foe.head_covered), foe.name, percent(foe.covered))
            });
        }
        let dark = f32::from(look.middle) < rules.dark_world;
        v.mark("interface-glare", i, past(look.panels, rules.interface_glare).filter(|_| dark), None, || {
            format!("bright panels on {} of the picture, the world's middle luma {}", percent(look.panels), look.middle)
        });
    }
}

/// White, floods of colour, flat shapes.
fn light(take: &Take, looks: &[Look], rules: &Rules, v: &mut Verdicts) {
    let white = usual(take, 3.0, |i| looks[i].white);
    let hues: Vec<Vec<f32>> = (0..HUES).map(|h| usual(take, 4.0, |i| pair(&looks[i], h))).collect();
    if rules.danger.is_empty() {
        v.unjudged(&["mark-outshouts"], "the rules name no guide that warns of harm (`danger`)");
    }
    for (i, look) in looks.iter().enumerate() {
        v.mark("white-out", i, past(look.white - white[i], rules.white_share), Some(look.white_bounds), || {
            let names = ["the foe", "the player", "guides", "the land and the air"];
            let most = (0..4).max_by(|a, b| look.white_on[*a].total_cmp(&look.white_on[*b])).unwrap_or(3);
            format!("{} washed out to white (usually {}), most of it on {}", percent(look.white), percent(white[i]), names[most])
        });
        let [x, y] = look.patch_at;
        let round = [x - 0.04, y - 0.07, x + 0.04, y + 0.07];
        v.mark("white-patch", i, past(look.patch_cm, rules.patch_cm), Some(round), || format!("a white patch {:.0} cm across", look.patch_cm));
        let flood = (0..HUES).map(|h| (pair(look, h) - hues[h][i], h)).max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((rise, h)) = flood {
            v.mark("colour-flood", i, past(rise, rules.flood_share), None, || {
                format!("{} over {} of the picture (usually {})", HUE_NAMES[h], percent(pair(look, h)), percent(hues[h][i]))
            });
        }
        let flat = look.flats.iter().filter(|f| new_here(f, take, looks, i)).max_by(|a, b| a.share.total_cmp(&b.share));
        if let Some(flat) = flat {
            v.mark("flat-fill", i, past(flat.share, rules.flat_share).map(|b| 0.3 + 0.7 * b), Some(flat.bounds), || {
                let [r, g, b] = flat.colour;
                let whose = flat.guide.as_ref().map(|g| format!(", drawn by {g}")).unwrap_or_default();
                format!("#{r:02x}{g:02x}{b:02x} over {} of the picture{whose}", percent(flat.share))
            });
        }
    }
}

/// A colour as shares of its light, so that a brighter light on a floor is none: red, blue and how far
/// it is from grey.
fn tint(c: [u8; 3]) -> [f32; 3] {
    let sum = c.iter().map(|v| f32::from(*v)).sum::<f32>().max(1.0);
    [f32::from(c[0]) / sum, f32::from(c[2]) / sum, f32::from(chroma(c)) / sum]
}

/// The floor round the player lit another colour than it has.
pub struct Dye {
    /// The share of what shows of it.
    pub share: f32,
    pub colour: [u8; 3],
    cells: Vec<usize>,
}

/// How each picture of `take` has the floor round the player dyed. (A guide is no light: it is not of
/// the ground that is looked at.)
pub fn dyed(take: &Take, looks: &[Look], grid: &Grid, rules: &Rules) -> Vec<Option<Dye>> {
    let cells = grid.width * grid.height;
    // Each cell as most of the take has it.
    let usual: Vec<Option<[f32; 2]>> = (0..cells)
        .map(|c| {
            let seen = looks.iter().filter_map(|l| l.ground.get(c)).filter(|g| **g != [0; 3]).map(|g| tint(*g));
            let (mut red, mut blue): (Vec<f32>, Vec<f32>) = seen.map(|t| (t[0], t[1])).unzip();
            let k = red.len() / 2;
            (red.len() >= 8).then(|| [*red.select_nth_unstable_by(k, f32::total_cmp).1, *blue.select_nth_unstable_by(k, f32::total_cmp).1])
        })
        .collect();
    let one = |p: &Picture, look: &Look| {
        let own = p.own().and_then(|(_, t)| t.at).filter(|_| cells > 0 && look.ground.len() == cells)?;
        let (mut near, mut dyed, mut sum) = (0usize, Vec::new(), [0u32; 3]);
        for c in 0..cells {
            let [x, z] = grid.at(c);
            let (Some(usual), true) = (usual[c], look.ground[c] != [0; 3]) else { continue };
            if (x - own[0]).powi(2) + (z - own[2]).powi(2) > ROUND_YOU_M * ROUND_YOU_M {
                continue;
            }
            near += 1;
            if luma(look.ground[c]) >= DIM && alien(tint(look.ground[c]), usual, rules.dye) {
                dyed.push(c);
                for k in 0..3 {
                    sum[k] += u32::from(look.ground[c][k]);
                }
            }
        }
        (near >= 20 && !dyed.is_empty()).then(|| Dye {
            share: dyed.len() as f32 / near as f32,
            colour: sum.map(|s| (s / dyed.len() as u32) as u8),
            cells: dyed,
        })
    };
    take.pictures.iter().zip(looks).map(|(p, look)| one(p, look)).collect()
}

/// Whether a floor of the colour `usual` is lit another at `now`: into a colour, not out of one (a
/// white light bleaches, it does not dye), and into another one than its own, but for a strong light.
fn alien([red, blue, colour]: [f32; 3], usual: [f32; 2], dye: f32) -> bool {
    let shift = (red - usual[0]).abs().max((blue - usual[1]).abs());
    // Off grey, each: which way, and how far.
    let (own, now) = ([usual[0] - 1.0 / 3.0, usual[1] - 1.0 / 3.0], [red - 1.0 / 3.0, blue - 1.0 / 3.0]);
    let along = own[0] * now[0] + own[1] * now[1];
    let other = along < 0.64 * own[0].hypot(own[1]) * now[0].hypot(now[1]);
    colour >= 1.4 * dye && shift >= if other { dye } else { 3.0 * dye }
}

fn dyes(take: &Take, looks: &[Look], grid: &Grid, rules: &Rules, v: &mut Verdicts) {
    for (i, dye) in dyed(take, looks, grid, rules).into_iter().enumerate() {
        let Some(Dye { share, colour, cells }) = dye else { continue };
        v.mark("floor-dyed", i, past(share, rules.dyed_share).map(|b| 0.3 + 0.7 * b), bounds(&cells, take, grid, i), || {
            let named = HUE_NAMES[(crate::pixels::hue(colour) / 360.0 * HUES as f32) as usize % HUES];
            format!("{named} light on {} of the floor within {ROUND_YOU_M:.0} m of the player", percent(share))
        });
    }
}

/// How far round the player the floor is theirs to read (metres).
const ROUND_YOU_M: f32 = 4.0;
/// Under this luma a floor has no colour to speak of.
const DIM: u8 = 40;

/// The hues two neighbouring twelfths of the wheel from the `h`th have together.
fn pair(look: &Look, h: usize) -> f32 {
    look.hues[h] + look.hues[(h + 1) % HUES]
}

const HUE_NAMES: [&str; HUES] = [
    "red to orange", "orange to yellow", "yellow to lime", "lime to green", "green", "green to cyan", "cyan to azure",
    "azure to blue", "blue to violet", "violet to magenta", "magenta to rose", "rose to red",
];

/// Whether `flat` is of picture `i` alone: where it is, the pictures a fifth of a second before and
/// after show something else. A wall or the sky is where it was.
fn new_here(flat: &crate::flat::Flat, take: &Take, looks: &[Look], i: usize) -> bool {
    let at = take.pictures[i].at;
    let own = luma(flat.colour);
    let other = |j: Option<usize>| {
        let Some(j) = j else { return false };
        let mut lumas: Vec<u8> = flat.cells.iter().filter_map(|c| looks[j].small.get(*c as usize).map(|c| luma(*c))).collect();
        at_share(&mut lumas, 0.5).abs_diff(own) >= 25
    };
    let before = (0..i).rev().find(|j| take.pictures[*j].at <= at - 0.2);
    let after = (i + 1..looks.len()).find(|j| take.pictures[*j].at >= at + 0.2);
    other(before) && other(after)
}

/// The figures themselves.
fn bodies(take: &Take, looks: &[Look], rules: &Rules, v: &mut Verdicts) {
    if !take.pictures.iter().any(|p| p.own().is_some()) {
        v.unjudged(&["own-lost", "bodies-inside"], "the player is in no picture");
    }
    let sizes = if take.told { BTreeMap::new() } else { sizes(take) };
    for (i, (p, look)) in take.pictures.iter().zip(looks).enumerate() {
        for body in [&look.foe, &look.own].into_iter().flatten().filter(|b| b.share >= rules.body_counts && b.guided < 0.5) {
            // Dark, and lost in what is behind it: a dark figure before a bright wall is a figure.
            let lost = body.contrast.map_or(Some(0.0), |c| past(c, rules.body_contrast));
            let bad = past(f32::from(body.middle), rules.body_light).zip(lost).map(|(dark, lost)| 0.2 + 0.4 * dark + 0.4 * lost);
            v.mark("crushed", i, bad, Some(body.bounds), || {
                let against = match (body.contrast, body.behind) {
                    (Some(c), Some(b)) => format!(", {c:.0} from the {b:.0} behind it"),
                    _ => String::new(),
                };
                format!("half of {} is under luma {}{against}", body.name, body.middle)
            });
        }
        let deepest = p.things.iter().filter_map(|t| Some((t, t.inside?))).max_by(|a, b| a.1.depth_m.total_cmp(&b.1.depth_m));
        if let Some((thing, inside)) = deepest {
            let whose = p.things.iter().find(|t| t.entity == Some(inside.entity)).map_or("a body not in the picture", |t| &t.name);
            v.mark("bodies-inside", i, past(inside.depth_m, rules.inside_m).map(|b| 0.3 + 0.7 * b), Some(thing.bounds), || {
                format!("{} is {:.1} m deep in {whose}", thing.name, inside.depth_m)
            });
        }
        if let Some((_, own)) = p.own()
            && let Some((foe, near)) = within(take, p, own, &sizes)
        {
            v.mark("bodies-inside", i, past(near.deep, rules.inside_m).map(|b| 0.3 + 0.7 * b), Some(own.bounds), || {
                format!("{} gets {:.1} m from the middle of {}, which shows {:.1} m long", own.name, near.off, foe.name, near.long)
            });
        }
        let shown = look.own.as_ref().map_or(0.0, |o| o.share);
        let low = look.own.as_ref().is_some_and(|o| o.bounds[3] > 0.99);
        v.mark("own-lost", i, (shown < rules.own_least).then(|| 1.0 - 0.7 * shown / rules.own_least), look.own.as_ref().map(|o| o.bounds), || {
            let why = if shown == 0.0 { "" } else if low { ": cut off by the bottom of the picture" } else { ": hidden" };
            format!("{} of the picture is you{why}", percent(shown))
        });
        let filled = p.things.iter().filter(|t| t.is_body()).max_by(|a, b| a.share.total_cmp(&b.share));
        if let Some(t) = filled {
            v.mark("view-filled", i, past(t.share, rules.body_fills), Some(t.bounds), || format!("{} covers {} of the picture", t.name, percent(t.share)));
        }
    }
    flashes(take, looks, rules, v);
}

/// How long each foe is, as the pictures that show it longest have it (metres).
fn sizes(take: &Take) -> BTreeMap<u64, f32> {
    let mut seen: BTreeMap<u64, Vec<f32>> = BTreeMap::new();
    for p in &take.pictures {
        let Some(camera) = &p.camera else { continue };
        let wide = 2.0 * (camera.fov_y * 0.5).tan() * p.size[0] as f32 / p.size[1].max(1) as f32;
        for t in p.things.iter().filter(|t| t.foe && t.bounds[0] > 0.0 && t.bounds[2] < 1.0) {
            if let (Some(entity), Some(far)) = (t.entity, t.distance_m) {
                seen.entry(entity).or_default().push((t.bounds[2] - t.bounds[0]) * wide * far);
            }
        }
    }
    seen.into_iter()
        .filter(|(_, v)| v.len() >= 8)
        .map(|(entity, mut v)| {
            v.sort_by(f32::total_cmp);
            (entity, v[v.len() * 9 / 10])
        })
        .collect()
}

/// How near a body's middle another gets (metres), how long that body shows, and how far past where
/// its trunk is reckoned to end that is.
struct Near {
    off: f32,
    long: f32,
    deep: f32,
}

/// The foe whose middle `own` gets nearer than its trunk leaves room for, as an older listing lets one
/// reckon it: in it or hard against it, which of the two it cannot say. The felled lie where they fell
/// and are walked over.
fn within<'a>(take: &Take, p: &'a Picture, own: &Thing, sizes: &BTreeMap<u64, f32>) -> Option<(&'a Thing, Near)> {
    let felled = |t: &&Thing| take.impacts.iter().any(|i| i.felled && i.at <= p.at && t.entity == Some(i.struck));
    let at = own.at?;
    p.things
        .iter()
        .filter(|t| !felled(t))
        .filter_map(|t| {
            // Its trunk reaches some three tenths of what it spans at its longest, any way: whoever
            // leaps over it is above it, and whoever stands lower still reaches up into it.
            let long = *sizes.get(&t.entity?)?;
            let half = long * 0.3;
            let to = t.at?;
            let above = at[1] - to[1];
            let lift = above.max(-above - half).max(0.0);
            let off = ((to[0] - at[0]).powi(2) + (to[2] - at[2]).powi(2) + lift.powi(2)).sqrt();
            (off < half).then_some((t, Near { off, long, deep: half - off }))
        })
        .max_by(|a, b| a.1.deep.total_cmp(&b.1.deep))
}

/// A whole body gone bright for a moment, what is behind it not.
fn flashes(take: &Take, looks: &[Look], rules: &Rules, v: &mut Verdicts) {
    for of in [|l: &Look| l.foe.clone(), |l: &Look| l.own.clone()] {
        let bodies: Vec<Option<Body>> = looks.iter().map(of).collect();
        for (i, body) in bodies.iter().enumerate() {
            let Some(body) = body.as_ref().filter(|b| b.share >= rules.body_counts) else { continue };
            let at = take.pictures[i].at;
            let near = |j: &usize| (0.1..=1.2).contains(&(take.pictures[*j].at - at).abs());
            let same = |j: usize| bodies[j].as_ref().filter(|b| b.entity == body.entity && b.guided < 0.5);
            let range = i.saturating_sub(40)..(i + 41).min(bodies.len());
            let around: Vec<&Body> = range.filter(near).filter_map(same).collect();
            if around.len() < 6 {
                continue;
            }
            let middle = |value: &dyn Fn(&Body) -> u8| {
                let mut values: Vec<u8> = around.iter().map(|b| value(b)).collect();
                f32::from(at_share(&mut values, 0.5))
            };
            let rise = f32::from(body.middle) - middle(&|b| b.middle);
            // All of it, not a lit side: its darkest rises too. And it, not the light on everything.
            let dark = f32::from(body.dark) - middle(&|b| b.dark);
            let behind = body.behind.unwrap_or(0.0) - middle(&|b| b.behind.unwrap_or(0.0) as u8);
            // Gone near white, it is one whatever the light behind it did.
            let own = body.pale >= 0.7 || behind < 0.6 * rise;
            let bad = past(rise, rules.flash).filter(|_| dark >= 0.35 * rise && own);
            v.mark("body-flash", i, bad, Some(body.bounds), || {
                format!("all of {} goes from luma {:.0} to {}", body.name, f32::from(body.middle) - rise, body.middle)
            });
        }
    }
}

/// The blows and what the struck show of them.
fn impacts(take: &Take, answers: &[Answer], rules: &Rules, v: &mut Verdicts) {
    if !take.flown {
        return v.unjudged(&["impact-unanswered"], "no flight log beside the take: when the blows landed is not known");
    }
    if answers.is_empty() {
        return v.unjudged(&["impact-unanswered"], "no blow landed on a body that shows enough of itself to tell");
    }
    for answer in answers {
        let p = &take.pictures[answer.picture];
        let body = p.things.iter().find(|t| t.is_body() && t.entity == Some(answer.impact.struck));
        let shown = answer.shown();
        let weight = if answer.impact.heavy { 1.0 } else { 0.7 };
        let bad = (!answer.answered(rules)).then(|| weight * (0.5 + 0.5 * (1.0 - shown.max(0.0) / rules.answer)));
        v.mark("impact-unanswered", answer.picture, bad, body.map(|b| b.bounds), || {
            let blow = if answer.impact.heavy { "a heavy blow" } else { "a blow" };
            let whom = body.map_or("someone", |b| &b.name);
            let (after, usual) = (percent(answer.after), percent(answer.usual));
            format!("{blow} on {whom}: it moves on as it did ({after} of its shape changes in a picture, {usual} does unstruck)")
        });
    }
}

/// The angle between where two cameras look (degrees).
fn turned(a: &Camera, b: &Camera) -> f32 {
    let (a, b) = (View::of(a, 1.0).ahead, View::of(b, 1.0).ahead);
    dot(unit(a), unit(b)).clamp(-1.0, 1.0).acos().to_degrees()
}

/// The camera's own motion, while the game leads it.
fn camera(take: &Take, rules: &Rules, v: &mut Verdicts) {
    let codes = ["camera-fast", "camera-jerk"];
    if !take.frames.iter().any(|f| f.camera.is_some()) {
        return v.unjudged(&codes, "no flight log beside the take: how the camera went from picture to picture is not known");
    }
    if !take.pictures.iter().any(|p| p.lock.is_some()) {
        return v.unjudged(&codes, "the game leads the camera nowhere in the take: how it turns is the player's hand");
    }
    let turns = turns(take, rules);
    for (k, turn) in turns.iter().enumerate() {
        let speed = turn.speed;
        v.mark("camera-fast", turn.picture, past(speed, rules.turn), None, || format!("{speed:.0} degrees a second"));
        let last = k.checked_sub(1).map(|k| &turns[k]).filter(|l| l.frame + 1 == turn.frame);
        let jerk = last.map_or(0.0, |l| (speed - l.speed).abs());
        v.mark("camera-jerk", turn.picture, past(jerk, rules.jerk), None, || {
            format!("its turning changes by {jerk:.0} degrees a second in a frame")
        });
    }
}

/// How fast the camera turned to a frame while the game led it.
pub(crate) struct Turn {
    frame: u64,
    picture: usize,
    /// Degrees a second.
    pub speed: f32,
}

pub(crate) fn turns(take: &Take, rules: &Rules) -> Vec<Turn> {
    let turn = |pair: &[crate::take::Frame]| {
        let [a, b] = pair else { return None };
        // After a frame that hung it makes up for the time lost: that is the hang's fault.
        if a.gap_ms.max(b.gap_ms) > 2.0 * rules.frame_ms[0] {
            return None;
        }
        let picture = picture_at(take, b.frame);
        take.pictures[picture].lock?;
        let speed = turned(a.camera.as_ref()?, b.camera.as_ref()?) / (b.at - a.at).max(1e-3);
        Some(Turn { frame: b.frame, picture, speed })
    };
    take.frames.windows(2).filter_map(turn).collect()
}

/// The picture that shows `frame`: the first drawn at or after it.
fn picture_at(take: &Take, frame: u64) -> usize {
    take.pictures.partition_point(|p| p.frame < frame).min(take.pictures.len() - 1)
}

/// What appears on the ground at once and stays.
fn pops(take: &Take, looks: &[Look], grid: &Grid, rules: &Rules, v: &mut Verdicts) {
    let cells = grid.width * grid.height;
    if cells == 0 || !looks.iter().any(|l| l.ground.len() == cells) {
        return v.unjudged(&["ground-pop"], "how high the ground under the player is is not known");
    }
    let step = take.step();
    let stays = (0.5 / step).ceil() as usize;
    for i in 2..looks.len().saturating_sub(stays) {
        let grounds = [i - 2, i - 1, i, i + 1, i + stays / 2, i + stays].map(|j| &looks[j].ground);
        if grounds.iter().any(|g| g.len() != cells) {
            continue;
        }
        // Laid out as it was seen: the same floor, the player on it and not put elsewhere meanwhile.
        let stood = |j: usize| Some((take.pictures[j].ground?, take.pictures[j].own()?.1.at?));
        let (Some((level, at)), Some((level_before, before))) = (stood(i), stood(i - 1)) else { continue };
        let eye = |j: usize| take.pictures[j].camera.map_or([0.0; 3], |c| c.eye);
        let off = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).hypot(a[2] - b[2]);
        let moved = off(at, before).max(off(eye(i), eye(i - 1)));
        if (level - level_before).abs() > 0.1 || moved > 1.5 || take.pictures[i].at - take.pictures[i - 1].at > 0.15 {
            continue;
        }
        // How the light over all of it changed meanwhile.
        let mut seen = Vec::new();
        for c in 0..cells {
            let l = grounds.map(|g| f32::from(luma(g[c])));
            if l.iter().all(|l| *l > 0.0) {
                seen.push((c, l));
            }
        }
        if seen.len() < 40 {
            continue;
        }
        let light: [f32; 6] = std::array::from_fn(|k| {
            let mut of: Vec<u8> = seen.iter().map(|(_, l)| l[k] as u8).collect();
            f32::from(at_share(&mut of, 0.5)).max(4.0)
        });
        let mean = light.iter().sum::<f32>() / 6.0;
        let mut on = vec![false; cells];
        let mut change = vec![f32::NAN; cells];
        for (c, l) in &seen {
            let l: [f32; 6] = std::array::from_fn(|k| l[k] * mean / light[k]);
            let (before, after) = (0.5 * (l[0] + l[1]), 0.5 * (l[2] + l[3]));
            let by = after - before;
            let steady = (l[0] - l[1]).abs() < 0.4 * by.abs() && (l[2] - l[3]).abs() < 0.5 * by.abs();
            let kept = l[4..].iter().all(|l| (l - before) * by.signum() > 0.6 * by.abs());
            change[*c] = by;
            on[*c] = by.abs() >= rules.pop_step && steady && kept;
        }
        let part = largest(&on, grid.width);
        // A mark has an edge: past it nothing changed. Light falls off, a shadow's edge moves on.
        let mut beside = 0;
        let mut still = 0;
        for c in &part {
            for to in [c.checked_sub(3), Some(c + 3), c.checked_sub(3 * grid.width), Some(c + 3 * grid.width)] {
                let Some(j) = to.filter(|j| *j < cells && !on[*j] && change[*j].is_finite()) else { continue };
                beside += 1;
                still += usize::from(change[j].abs() < 0.35 * change[*c].abs());
            }
        }
        if still * 3 < beside * 2 {
            continue;
        }
        let area = part.len() as f32 * Grid::CELL_M2;
        v.mark("ground-pop", i, past(area, rules.pop_m2), bounds(&part, take, grid, i), || {
            format!("{area:.0} square metres of the ground change from one picture to the next, and stay")
        });
    }
}

/// The largest part of `on` (rows of `width`) that hangs together, a cell's gap allowed.
fn largest(on: &[bool], width: usize) -> Vec<usize> {
    let mut seen = vec![false; on.len()];
    let mut best = Vec::new();
    for from in 0..on.len() {
        if !on[from] || seen[from] {
            continue;
        }
        seen[from] = true;
        let mut part = vec![from];
        let mut next = 0;
        while let Some(&i) = part.get(next) {
            next += 1;
            let (x, y) = ((i % width) as isize, (i / width) as isize);
            for (dx, dy) in (-2..=2).flat_map(|dy| (-2..=2).map(move |dx| (dx, dy))) {
                let (x, y) = (x + dx, y + dy);
                if x < 0 || y < 0 || x >= width as isize || y >= (on.len() / width) as isize {
                    continue;
                }
                let j = y as usize * width + x as usize;
                if on[j] && !seen[j] {
                    seen[j] = true;
                    part.push(j);
                }
            }
        }
        if part.len() > best.len() {
            best = part;
        }
    }
    best
}

/// The box round `cells` of the ground in picture `i`.
fn bounds(cells: &[usize], take: &Take, grid: &Grid, i: usize) -> Option<[f32; 4]> {
    let p: &Picture = &take.pictures[i];
    let view = View::of(p.camera.as_ref()?, SMALL[0] as f32 / SMALL[1] as f32);
    let mut round: Option<[f32; 4]> = None;
    for c in cells {
        let [x, z] = grid.at(*c);
        if let Some([u, w]) = view.project([x, p.ground?, z]) {
            let r = round.get_or_insert([u, w, u, w]);
            *r = [r[0].min(u), r[1].min(w), r[2].max(u), r[3].max(w)];
        }
    }
    round
}

/// Frames that took too long, and what of.
fn frames(take: &Take, rules: &Rules, v: &mut Verdicts) {
    if !take.flown {
        return v.unjudged(&["long-frame"], "no flight log beside the take: how long a frame took is not known");
    }
    for f in &take.frames {
        v.mark("long-frame", picture_at(take, f.frame), past(f.gap_ms, rules.frame_ms), None, || {
            // Its own work is the frame's before it: the gap ends where it begins.
            let laps = take.frames.iter().find(|g| g.frame + 1 == f.frame).map(|g| &g.laps).unwrap_or(&f.laps);
            let known: f32 = laps.values().sum();
            let most = laps.iter().max_by(|a, b| a.1.total_cmp(b.1));
            match most.filter(|_| known > 0.5 * f.gap_ms) {
                Some((name, ms)) => format!("frame {}: {:.0} ms, {ms:.0} of them in {name}", f.frame, f.gap_ms),
                None => format!("frame {}: {:.0} ms, its own work {known:.0} of them: it waited for something outside it", f.frame, f.gap_ms),
            }
        });
    }
}
