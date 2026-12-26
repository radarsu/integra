//! What a take measures whether or not any of it is a fault: the numbers a change is held against
//! from one capture to the next, where a code only says that a line was crossed.

use crate::judge::turns;
use crate::look::{Body, Look};
use crate::report::{Measure, Way};
use crate::rules::Rules;
use crate::struck::Answer;
use crate::take::Take;

/// The value `share` (0..1) of the way through `values` sorted; none of none.
fn at(mut values: Vec<f32>, share: f32) -> Option<f32> {
    let k = (values.len().checked_sub(1)? as f32 * share).round() as usize;
    Some(*values.select_nth_unstable_by(k, f32::total_cmp).1)
}

fn mean(values: &[f32]) -> Option<f32> {
    (!values.is_empty()).then(|| values.iter().sum::<f32>() / values.len() as f32)
}

/// The share of `values` that `is` says.
fn part(values: &[f32], is: impl Fn(f32) -> bool) -> Option<f32> {
    (!values.is_empty()).then(|| 100.0 * values.iter().filter(|v| is(**v)).count() as f32 / values.len() as f32)
}

/// The numbers of `take`; one that it has nothing to measure by is left out.
pub fn measures(take: &Take, looks: &[Look], answers: &[Answer], rules: &Rules) -> Vec<Measure> {
    let both = || take.pictures.iter().zip(looks);
    let foes = |is: &dyn Fn(&Body) -> bool, of: &dyn Fn(&Body) -> Option<f32>| -> Vec<f32> {
        looks.iter().filter_map(|l| l.foe.as_ref()).filter(|f| is(f)).filter_map(of).collect()
    };
    let owns = |of: &dyn Fn(&Body) -> Option<f32>| -> Vec<f32> {
        looks.iter().filter_map(|l| l.own.as_ref()).filter_map(of).collect()
    };
    let all = |of: &dyn Fn(&Look) -> f32| -> Vec<f32> { looks.iter().map(of).collect() };
    let near: Vec<f32> = looks
        .iter()
        .filter_map(|l| {
            let foe = l.foe.as_ref()?;
            let (a, b) = (foe.at?, l.own.as_ref()?.at?);
            let off = ((a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
            (off <= rules.reach_m).then_some(100.0 * foe.share)
        })
        .collect();
    // Of the pictures the camera is held onto a foe in, or one attacks in: whether its head shows.
    let headed: Vec<f32> = both()
        .filter(|(p, l)| p.lock.is_some() || l.foe.as_ref().is_some_and(|f| f.attacks))
        .map(|(_, l)| {
            let shows = l.foe.as_ref().is_some_and(|f| match f.head {
                Some(at) => at.is_some_and(|at| at.iter().all(|v| (0.0..=1.0).contains(v))),
                None => f.cut < 0.25,
            });
            f32::from(u8::from(shows))
        })
        .collect();
    let (down, wide) = (all(&|l| l.down), all(&|l| l.wide));
    let kinds: Vec<f32> = all(&|l| l.guides.iter().filter(|g| !rules.not_guides.contains(&g.name)).count() as f32);
    let guides = all(&|l| 100.0 * l.guides.iter().filter(|g| !rules.not_guides.contains(&g.name)).map(|g| g.share).sum::<f32>());
    let gaps: Vec<f32> = take.frames.iter().map(|f| f.gap_ms).collect();
    let slow = gaps.iter().filter(|g| **g > rules.frame_ms[0]).count() as f32;
    let turns: Vec<f32> = turns(take, rules).iter().map(|t| t.speed).collect();
    // What the player's blows show on whom they strike.
    let dealt: Vec<&Answer> = answers.iter().filter(|a| a.impact.yours).collect();
    let answered = part(&dealt.iter().map(|a| f32::from(u8::from(a.answered(rules)))).collect::<Vec<_>>(), |v| v > 0.0);
    let counts = |b: &Body| b.share >= rules.body_counts && b.guided < 0.5;
    let luma = |b: &Body| counts(b).then(|| f32::from(b.middle));
    let contrast = |b: &Body| b.contrast.filter(|_| counts(b));

    let mut out = Vec::new();
    let mut say = |id: &str, what: &str, unit: &str, better: Way, value: Option<f32>| {
        if let Some(value) = value {
            let value = (value * 100.0).round() / 100.0;
            out.push(Measure { id: id.into(), what: what.into(), unit: unit.into(), better, value });
        }
    };
    use Way::{Less, More, Neither};
    say("foe-attacking", "the foe's share while it attacks, median", "%", More, at(foes(&|f| f.attacks, &|f| Some(100.0 * f.share)), 0.5));
    say("foe-attacking-least", "the same, a tenth of the pictures under", "%", More, at(foes(&|f| f.attacks, &|f| Some(100.0 * f.share)), 0.1));
    say("foe-in-reach", "the foe's share while in reach, median", "%", More, at(near, 0.5));
    say("foe-headed", "pictures of a held or attacking foe that show its head", "%", More, part(&headed, |v| v > 0.0));
    say("own-share", "the player's share, median", "%", Neither, at(owns(&|o| Some(100.0 * o.share)), 0.5));
    say("own-share-least", "the same, one picture of a hundred under", "%", More, at(owns(&|o| Some(100.0 * o.share)), 0.01));
    say("down", "how far down the camera looks, median", "deg", Less, at(down.clone(), 0.5));
    say("down-most", "the same, a twentieth of the pictures over", "deg", Less, at(down.clone(), 0.95));
    say("down-over-45", "pictures that look down more than 45 degrees", "%", Less, part(&down, |v| v > 45.0));
    say("down-over-60", "pictures that look down more than 60 degrees", "%", Less, part(&down, |v| v > 60.0));
    say("view", "how high the view is, median", "deg", Neither, at(wide.clone(), 0.5));
    say("view-widest", "the widest view", "deg", Less, at(wide, 1.0));
    say("turn-most", "how fast the led camera turns, a hundredth of the frames over", "deg/s", Less, at(turns, 0.99));
    say("guides", "guides' share of the picture, median", "%", Less, at(guides, 0.5));
    say("guide-kinds", "kinds of guide at once, mean", "", Less, mean(&kinds));
    say("guide-kinds-most", "the most kinds of guide at once", "", Less, at(kinds.clone(), 1.0));
    say("interface", "the interface's share of the picture, median", "%", Less, at(all(&|l| 100.0 * l.interface), 0.5));
    say("panels", "bright opaque panels, median", "%", Less, at(all(&|l| 100.0 * l.panels), 0.5));
    say("foe-covered", "the foe's share under the interface, mean", "%", Less, mean(&foes(&|f| f.share >= rules.body_counts, &|f| Some(100.0 * f.covered))));
    say("own-covered", "the player's share under the interface, mean", "%", Less, mean(&owns(&|o| Some(100.0 * o.covered))));
    say("white-most", "washed out to white, a twentieth of the pictures over", "%", Less, at(all(&|l| 100.0 * l.white), 0.95));
    say("patch", "the widest white patch on the floor", "cm", Less, at(all(&|l| l.patch_cm), 1.0));
    say("own-luma", "the player's middle luma, median", "/255", More, at(owns(&luma), 0.5));
    say("own-contrast", "how far the player stands out of what is behind, median", "/255", More, at(owns(&contrast), 0.5));
    say("foe-luma", "the foe's middle luma, median", "/255", More, at(foes(&|_| true, &luma), 0.5));
    say("foe-contrast", "how far the foe stands out of what is behind, median", "/255", More, at(foes(&|_| true, &contrast), 0.5));
    say("blows-answered", "the player's blows the struck body answers", "%", More, answered);
    say("blow-shape", "how much of the struck body's shape changes at once after a blow, median", "%", More, at(dealt.iter().map(|a| 100.0 * a.after).collect(), 0.5));
    say("blow-usual", "how much does as long unstruck, four times of five under", "%", Neither, at(dealt.iter().map(|a| 100.0 * a.usual).collect(), 0.5));
    say("frame-gap", "from one frame to the next, median", "ms", Less, at(gaps.clone(), 0.5));
    say("frame-gap-most", "the same, a hundredth of the frames over", "ms", Less, at(gaps.clone(), 0.99));
    say("frame-gap-longest", "the longest gap between two frames", "ms", Less, at(gaps.clone(), 1.0));
    say("frames-late", "gaps over a frame's due", "", Less, (!gaps.is_empty()).then_some(slow));
    out
}
