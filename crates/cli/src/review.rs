//! `integra review`: what is wrong with a scene that was played and drawn (integra-review), as a
//! ranked list, a sheet of its worst moments and a JSON report; and one capture held against another.

use std::fmt::Write;
use std::path::{Path, PathBuf};

use clap::Args;
use integra_review::report::{Against, Change, Moment, Step};
use integra_review::{Report, Rules, Take};
use serde_json::Value;

use crate::image::raster::{Image, grid};

#[derive(Args)]
pub struct ReviewArgs {
    /// The take: the folders a replay drew into (`integra replay-client --layers`), each with its
    /// `frames.jsonl`, or such listings themselves; several are one take drawn in parts.
    #[arg(required = true)]
    take: Vec<PathBuf>,
    /// The client's flight log (default: the `client.flight.jsonl` beside the listings).
    #[arg(long)]
    flight: Option<PathBuf>,
    /// The game's own thresholds: a JSON file with what differs from the defaults
    /// (`docs/architecture/review.md` lists them).
    #[arg(long)]
    rules: Option<PathBuf>,
    /// Where `review.json` and `review.png` (the worst moments) go (default: the first take's folder).
    #[arg(long)]
    out: Option<PathBuf>,
    /// Hold it against another review of the same scene, code by code and number by number: its
    /// `review.json`, or the folder it is in. `against.png` puts the worst of each side by side.
    #[arg(long)]
    against: Option<PathBuf>,
    /// How many of the findings to print, and of the worst moments to put on the sheet.
    #[arg(long, default_value_t = 20)]
    top: usize,
    /// Print the report as JSON instead of text.
    #[arg(long)]
    json: bool,
}

/// How wide a picture of a sheet is, and how many stand side by side.
const CELL: [u32; 2] = [640, 360];
const COLUMNS: u32 = 4;
/// The mark round what a finding is about.
const MARK: [u8; 4] = [255, 64, 64, 255];
/// Where there is no picture to show.
const NONE: [u8; 4] = [40, 44, 40, 255];

pub fn run(args: ReviewArgs) -> Result<Value, String> {
    let rules: Rules = match &args.rules {
        Some(path) => read(path)?,
        None => Rules::default(),
    };
    let before: Option<(PathBuf, Report)> = match &args.against {
        Some(path) => {
            let path = if path.is_dir() { path.join("review.json") } else { path.clone() };
            let folder = path.parent().unwrap_or(Path::new(".")).to_path_buf();
            Some((folder, read(&path)?))
        }
        None => None,
    };
    let take = Take::read(&args.take, args.flight.as_deref(), &rules)?;
    let mut report = integra_review::review(&take, &rules)?;
    report.against = before.as_ref().map(|(_, before)| report.against(before));
    let out = match &args.out {
        Some(out) => out.clone(),
        None if args.take[0].is_dir() => args.take[0].clone(),
        None => args.take[0].parent().unwrap_or(Path::new(".")).to_path_buf(),
    };
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let sheets = [
        ("review.png", worst(&report, args.top)?),
        ("against.png", before.as_ref().map(|before| side_by_side(before, &report)).transpose()?.flatten()),
    ];
    keep(&mut report, &out)?;
    let json = out.join("review.json");
    let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    std::fs::write(&json, format!("{text}\n")).map_err(|e| format!("{}: {e}", json.display()))?;
    let mut written = vec![json];
    for (name, sheet) in sheets {
        if let Some(sheet) = sheet {
            sheet.save(&out.join(name))?;
            written.push(out.join(name));
        }
    }
    if args.json {
        return serde_json::to_value(&report).map_err(|e| e.to_string());
    }
    println!("{}", said(&report, args.top));
    for path in written {
        println!("{}", path.display());
    }
    Ok(Value::Null)
}

/// The folder beside `review.json` with each finding's worst picture.
const KEPT: &str = "review-worst";

/// Each finding's worst picture copied beside the report, which names it there: a capture is played
/// again into the same folder, and what this review is held against then has to be seen still.
fn keep(report: &mut Report, out: &Path) -> Result<(), String> {
    let folder = out.join(KEPT);
    let said = |e: std::io::Error| format!("{}: {e}", folder.display());
    if folder.is_dir() {
        std::fs::remove_dir_all(&folder).map_err(said)?;
    }
    std::fs::create_dir_all(&folder).map_err(said)?;
    for finding in &mut report.findings {
        if let Some(moment) = finding.moments.first_mut() {
            let name = format!("{}.png", finding.code);
            std::fs::copy(&moment.picture, folder.join(&name)).map_err(|e| format!("{}: {e}", moment.picture.display()))?;
            moment.picture = Path::new(KEPT).join(name);
        }
    }
    Ok(())
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// `cells` as a sheet, each named by its label; none of none.
fn sheet(cells: Vec<(Image, String)>) -> Option<Image> {
    let (images, labels): (Vec<Image>, Vec<String>) = cells.into_iter().unzip();
    (!images.is_empty()).then(|| grid(&images.iter().collect::<Vec<_>>(), &labels, COLUMNS))
}

/// The sheet of the worst moments, each marked and named.
fn worst(report: &Report, top: usize) -> Result<Option<Image>, String> {
    let mut cells = Vec::new();
    for (k, (finding, moment)) in report.worst(top).into_iter().enumerate() {
        cells.push((picture(moment, Path::new(""))?, format!("{} {} {:.1}s f{}", k + 1, finding.code, moment.at_s, moment.frame)));
    }
    Ok(sheet(cells))
}

/// Each code found in either review: its worst before (a report and the folder it is in), and beside it
/// its worst now.
fn side_by_side((folder, before): &(PathBuf, Report), now: &Report) -> Result<Option<Image>, String> {
    let changes = now.against.iter().flat_map(|a| &a.changes).filter(|c| c.score != [0.0, 0.0]);
    let mut cells = Vec::new();
    for code in changes.map(|c| &c.code) {
        for (when, report, folder) in [("before", before, folder.as_path()), ("now", now, Path::new(""))] {
            let found = report.findings.iter().find(|f| f.code == *code);
            let shown = found.and_then(|f| f.moments.first()).filter(|m| folder.join(&m.picture).is_file());
            let image = shown.map_or_else(|| Ok(Image::new(CELL[0], CELL[1], NONE)), |m| picture(m, folder))?;
            let label = match (found, shown) {
                (Some(f), Some(m)) => format!("{when} {code} {:.2} {:.1}s f{}", f.score, m.at_s, m.frame),
                (Some(f), None) => format!("{when} {code} {:.2}: its picture is gone", f.score),
                (None, _) if report.unjudged.iter().any(|u| u.code == *code) => format!("{when} {code}: not judged"),
                (None, _) => format!("{when} {code}: clean"),
            };
            cells.push((image, label));
        }
    }
    Ok(sheet(cells))
}

/// A moment's picture (its report in `folder`), a box round what it is about.
fn picture(moment: &Moment, folder: &Path) -> Result<Image, String> {
    let mut image = Image::load(&folder.join(&moment.picture))?.fitted(CELL[0], CELL[1]);
    if let Some(bounds) = moment.bounds {
        let (w, h) = (image.width, image.height);
        let pixel = |v: f32, most: u32| (v.clamp(0.0, 1.0) * most as f32) as u32;
        let [x0, y0] = [pixel(bounds[0], w).min(w - 4), pixel(bounds[1], h).min(h - 4)];
        let [x1, y1] = [pixel(bounds[2], w).max(x0 + 4), pixel(bounds[3], h).max(y0 + 4)];
        let (wide, high) = (x1 - x0, y1 - y0);
        for side in [[x0, y0, wide, 2], [x0, y1 - 2, wide, 2], [x0, y0, 2, high], [x1 - 2, y0, 2, high]] {
            image.fill(side, MARK);
        }
    }
    Ok(image)
}

/// `report` in lines, its `top` worst findings.
fn said(report: &Report, top: usize) -> String {
    let mut out = String::new();
    let t = &report.take;
    let _ = writeln!(
        out,
        "{} pictures, {:.1} s (frames {} to {}), {} blows: {} findings",
        t.pictures, t.seconds, t.from, t.to, t.impacts, report.findings.len()
    );
    for (k, f) in report.findings.iter().take(top).enumerate() {
        let worst = &f.moments[0];
        let _ = writeln!(out, "\n{:>2}. {:<6} {} ({:.2}): {}", k + 1, f.level.name(), f.code, f.score, f.title);
        let _ = writeln!(
            out,
            "    {} x, {:.1} s in all, {:.0}% of the take; worst at {:.1} s, frame {}: {}",
            f.times, f.seconds, f.share * 100.0, worst.at_s, worst.frame, worst.said
        );
        let others: Vec<String> = f.moments.iter().skip(1).take(4).map(|m| format!("{:.1} s (f{})", m.at_s, m.frame)).collect();
        if !others.is_empty() {
            let _ = writeln!(out, "    also at {}", others.join(", "));
        }
        let _ = writeln!(out, "    -> {}", f.advice);
    }
    let more: Vec<String> = report.findings.iter().skip(top).map(|f| format!("{} ({:.2}, f{})", f.code, f.score, f.moments[0].frame)).collect();
    if !more.is_empty() {
        let _ = writeln!(out, "\nand less than these: {}", more.join(", "));
    }
    if !report.clean.is_empty() {
        let _ = writeln!(out, "\nclean: {}", report.clean.join(", "));
    }
    for u in &report.unjudged {
        let _ = writeln!(out, "not judged: {}: {}", u.code, u.why);
    }
    match &report.against {
        Some(against) => out.push_str(&compared(against)),
        None => {
            let _ = writeln!(out);
            for m in &report.measures {
                let _ = writeln!(out, "{:<20} {:>8} {:<6} {}", m.id, m.value, m.unit, m.what);
            }
        }
    }
    out
}

/// Two reviews in lines: the codes, then the numbers.
fn compared(against: &Against) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "\n{:<20} {:>12} {:>14} {:>16}", "before -> now", "score", "times", "of the take");
    for c in against.changes.iter().filter(|c| c.score != [0.0, 0.0] || c.verdict == "unjudged") {
        let _ = writeln!(out, "{}", change(c));
    }
    let _ = writeln!(out);
    for s in &against.measures {
        let _ = writeln!(out, "{}", step(s));
    }
    if against.changes.iter().any(|c| c.verdict == "unlike") {
        let _ = writeln!(
            out,
            "\nbodies-inside is reckoned in one take from how near the player gets and told in the other by whose skin they are under: the two do not compare"
        );
    }
    let [was, now] = against.step_s;
    if was.max(now) > 1.3 * was.min(now) {
        let _ = writeln!(
            out,
            "\na picture every {:.0} ms before and every {:.0} now: what lasts a picture or two (blows, flashes, flat shapes) does not compare",
            was * 1000.0, now * 1000.0
        );
    }
    if !against.rules.is_empty() {
        let _ = writeln!(out, "\nthe two were judged by different rules: {}", against.rules.join(", "));
    }
    out
}

fn change(c: &Change) -> String {
    format!(
        "{:<20} {:>4.2} -> {:<4.2} {:>5} -> {:<4} {:>5.1}% -> {:<5.1}% {}",
        c.code, c.score[0], c.score[1], c.times[0], c.times[1], c.share[0] * 100.0, c.share[1] * 100.0, c.verdict
    )
}

fn step(s: &Step) -> String {
    let said = |v: Option<f32>| v.map_or("-".to_owned(), |v| v.to_string());
    format!("{:<20} {:>8} -> {:<8} {:<6} {:<7} {}", s.id, said(s.before), said(s.now), s.unit, s.verdict, s.what)
}
