//! What a review says: its findings, worst first, each with its moments; and one review held against
//! another's.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::rules::Rules;

/// The version of the JSON.
pub const FORMAT: u32 = 1;

/// How bad a finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Seen by who looks for it.
    Slight,
    /// Seen, and worse for it.
    Bad,
    /// The scene fails by it.
    Grave,
}

impl Level {
    pub fn of(score: f32) -> Level {
        if score >= 0.6 {
            Level::Grave
        } else if score >= 0.3 {
            Level::Bad
        } else {
            Level::Slight
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Level::Slight => "slight",
            Level::Bad => "bad",
            Level::Grave => "grave",
        }
    }
}

/// One stretch of the take a fault lasts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Moment {
    /// When it begins and how long it lasts (seconds from the take's first picture).
    pub at_s: f32,
    pub seconds: f32,
    /// The frames it begins, is worst and ends at.
    pub from: u64,
    pub frame: u64,
    pub to: u64,
    /// How bad it is (0..1).
    pub score: f32,
    /// What there is to see at its worst.
    pub said: String,
    /// The worst frame's picture (from the report's folder, where it is no whole path), and where in it
    /// (fractions, y down).
    pub picture: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<[f32; 4]>,
}

/// One fault, wherever the take has it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub code: String,
    pub title: String,
    pub level: Level,
    /// How bad it is (0..1): how bad its worst is, how much of the take has it, and how much a fault
    /// of its kind matters.
    pub score: f32,
    /// How often, for how long in all, and what share of the take that is.
    pub times: usize,
    pub seconds: f32,
    pub share: f32,
    /// What to do.
    pub advice: String,
    /// Its moments, worst first, at most [`MOMENTS`].
    pub moments: Vec<Moment>,
}

/// How many of a finding's moments are kept.
pub const MOMENTS: usize = 12;

/// What was reviewed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct About {
    pub pictures: usize,
    pub seconds: f32,
    /// Seconds from one picture to the next.
    pub step_s: f32,
    pub from: u64,
    pub to: u64,
    pub impacts: usize,
    /// Whether the pictures' own lines say who the foe is and who stands in whom: else that is reckoned.
    pub told: bool,
}

/// A code that could not be judged, and why.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Unjudged {
    pub code: String,
    pub why: String,
}

/// One code in two reviews.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub code: String,
    /// Its score, times and share of the take before and now (0: clean).
    pub score: [f32; 2],
    pub times: [usize; 2],
    pub share: [f32; 2],
    /// `gone`, `better`, `same`, `worse`, `new`, `unjudged` (in one of the two) or `unlike` (judged by
    /// other means in the two).
    pub verdict: String,
}

/// Which way a measure is better.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Way {
    More,
    Less,
    /// It says what the take is like, not how good.
    Neither,
}

/// A number of the take, fault or none.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Measure {
    pub id: String,
    pub what: String,
    pub unit: String,
    pub better: Way,
    pub value: f32,
}

/// One measure in two reviews; none where one of them has nothing to measure it by.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub id: String,
    pub what: String,
    pub unit: String,
    pub before: Option<f32>,
    pub now: Option<f32>,
    /// `better`, `worse` or `same` (within a twentieth); `other` where neither is good or bad.
    pub verdict: String,
}

/// One review held against another's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Against {
    /// Code by code, what is worse first.
    pub changes: Vec<Change>,
    pub measures: Vec<Step>,
    /// Seconds from one picture to the next, before and now. A blow or a flash lasts a picture or two:
    /// takes drawn at different rates do not count them alike.
    pub step_s: [f32; 2],
    /// The rules the two were not judged alike by: what differs there may be the rules' doing.
    pub rules: Vec<String>,
}

/// A review.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub format: u32,
    pub take: About,
    /// Worst first.
    pub findings: Vec<Finding>,
    /// The codes judged and not found.
    pub clean: Vec<String>,
    pub unjudged: Vec<Unjudged>,
    /// What the take measures, fault or none.
    pub measures: Vec<Measure>,
    /// What it was judged by.
    pub rules: Rules,
    /// Held against another review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub against: Option<Against>,
}

impl Report {
    /// The worst `most` moments of the take, no code taking a second while another has none shown.
    pub fn worst(&self, most: usize) -> Vec<(&Finding, &Moment)> {
        (0..MOMENTS).flat_map(|k| self.findings.iter().filter_map(move |f| Some((f, f.moments.get(k)?)))).take(most).collect()
    }

    /// This review held against `before`.
    pub fn against(&self, before: &Report) -> Against {
        let [was, now] = [before, self].map(|r| serde_json::to_value(&r.rules).unwrap_or_default());
        let differs = |name: &&String| was.get(name.as_str()) != now.get(name.as_str());
        let rules = now.as_object().map(|o| o.keys().filter(differs).cloned().collect()).unwrap_or_default();
        Against { changes: self.changes(before), measures: self.steps(before), step_s: [before.take.step_s, self.take.step_s], rules }
    }

    fn steps(&self, before: &Report) -> Vec<Step> {
        let value = |report: &Report, id: &str| report.measures.iter().find(|m| m.id == id).map(|m| m.value);
        let only_before = before.measures.iter().filter(|m| value(self, &m.id).is_none());
        self.measures
            .iter()
            .chain(only_before)
            .map(|m| {
                let (was, now) = (value(before, &m.id), value(self, &m.id));
                let verdict = match (was, now, m.better) {
                    (Some(a), Some(b), _) if (a - b).abs() <= 0.05 * a.abs().max(b.abs()) => "same",
                    (Some(_), Some(_), Way::Neither) | (None, _, _) | (_, None, _) => "other",
                    (Some(a), Some(b), way) if (b > a) == (way == Way::More) => "better",
                    _ => "worse",
                };
                let (id, what, unit) = (m.id.clone(), m.what.clone(), m.unit.clone());
                Step { id, what, unit, before: was, now, verdict: verdict.into() }
            })
            .collect()
    }

    /// Code by code: what is worse first.
    fn changes(&self, before: &Report) -> Vec<Change> {
        let find = |report: &Report, code: &str| report.findings.iter().find(|f| f.code == code).cloned();
        let unjudged = |report: &Report, code: &str| report.unjudged.iter().any(|u| u.code == code);
        let mut codes: Vec<String> = Vec::new();
        for report in [self, before] {
            let named = report.findings.iter().map(|f| &f.code).chain(&report.clean).chain(report.unjudged.iter().map(|u| &u.code));
            for code in named {
                if !codes.contains(code) {
                    codes.push(code.clone());
                }
            }
        }
        let mut out: Vec<Change> = codes
            .into_iter()
            .map(|code| {
                let (was, now) = (find(before, &code), find(self, &code));
                let pair = |of: &dyn Fn(&Finding) -> f32| [was.as_ref().map_or(0.0, of), now.as_ref().map_or(0.0, of)];
                let (score, share) = (pair(&|f| f.score), pair(&|f| f.share));
                let verdict = if unjudged(before, &code) != unjudged(self, &code) {
                    "unjudged"
                } else if code == "bodies-inside" && before.take.told != self.take.told {
                    "unlike"
                } else {
                    match (&was, &now) {
                        (None, None) => "same",
                        (None, Some(_)) => "new",
                        (Some(_), None) => "gone",
                        _ if score[1] < score[0] - 0.05 => "better",
                        _ if score[1] > score[0] + 0.05 => "worse",
                        _ => "same",
                    }
                };
                let times = [was.as_ref().map_or(0, |f| f.times), now.as_ref().map_or(0, |f| f.times)];
                Change { code, score, times, share, verdict: verdict.into() }
            })
            .collect();
        out.sort_by(|a, b| (b.score[1] - b.score[0]).total_cmp(&(a.score[1] - a.score[0])));
        out
    }
}
