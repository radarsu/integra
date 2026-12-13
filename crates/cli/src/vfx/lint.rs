//! `integra vfx lint`: what is likely wrong with an effect, found from its data alone
//! (`integra_vfx::lint`: no renderer, milliseconds), for the effects named or every one of the
//! library. `check` lists the same per effect, and `preview` and `compare` put them among their
//! findings ([`findings`]) beside what they measured.

use std::path::PathBuf;

use integra_vfx::{EffectId, Library, Severity};
use serde::Serialize;
use serde_json::{Value, json};

use super::Game;
use super::library::Files;
use super::look;

#[derive(clap::Args)]
pub struct LintArgs {
    /// The effects, by name (`effects/<name>.json` of the library) or by an effect file's path
    /// (default: every effect of the library).
    pub effects: Vec<String>,
    /// The library (default: the game's).
    #[arg(long)]
    pub library: Option<PathBuf>,
    /// Succeed whatever is found (default: fail if anything is a `warn`).
    #[arg(long)]
    pub allow_warn: bool,
}

/// One static finding and the effect it is of.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Row {
    pub effect: String,
    /// The layer it is about, named as it is played (`<use>/<layer>` for one of a used effect);
    /// none: the effect as a whole.
    pub layer: Option<String>,
    pub severity: Severity,
    pub code: &'static str,
    pub message: String,
}

fn name(severity: Severity) -> &'static str {
    match severity {
        Severity::Warn => "warn",
        Severity::Note => "note",
    }
}

/// The static findings of `effects`, each effect's in the order `integra_vfx::lint` gives them.
pub fn rows(library: &Library, effects: &[EffectId]) -> Vec<Row> {
    effects
        .iter()
        .flat_map(|&id| {
            let effect = library.effect(id).name.clone();
            integra_vfx::lint(library, id).into_iter().map(move |f| Row {
                effect: effect.clone(),
                layer: f.layer,
                severity: f.severity,
                code: f.code,
                message: f.message,
            })
        })
        .collect()
}

/// How many of `rows` are warnings, and how many notes.
pub fn counts(rows: &[Row]) -> (usize, usize) {
    let warn = rows.iter().filter(|r| r.severity == Severity::Warn).count();
    (warn, rows.len() - warn)
}

/// Whether a lint that found `rows`, in a library `errors` of whose files do not read, passes:
/// nothing unread, and no warning unless they are allowed (a note never fails it).
pub fn passes(rows: &[Row], errors: usize, allow_warn: bool) -> bool {
    errors == 0 && (allow_warn || counts(rows).0 == 0)
}

/// An effect's static findings as `preview` and `compare` list them with what they measured.
pub fn findings(library: &Library, effect: EffectId) -> Vec<look::Finding> {
    integra_vfx::lint(library, effect)
        .into_iter()
        .map(|f| look::Finding {
            severity: name(f.severity),
            code: f.code,
            source: "static",
            message: f.message,
            quality: "any".into(),
            milder: None,
            layer: f.layer,
            backdrop: None,
            age: None,
            target: None,
        })
        .collect()
}

/// A line of a report's summary saying what the data alone shows (none: nothing).
pub fn line(findings: &[look::Finding]) -> Option<String> {
    let warn = findings.iter().filter(|f| f.severity == "warn").count();
    let codes: Vec<&str> = findings.iter().map(|f| f.code).collect();
    (!findings.is_empty()).then(|| format!("from its data alone (`integra vfx lint`): {warn} warn, {} note ({})", findings.len() - warn, codes.join(", ")))
}

pub fn lint(args: LintArgs, game: &Game) -> Result<Value, String> {
    let files = Files::read(args.library.as_deref().unwrap_or(&game.library))?;
    let (library, effects, errors) = files.chosen(&args.effects)?;
    // Another effect's error is `check`'s to list, unless every effect was asked for.
    let errors = if args.effects.is_empty() { errors } else { Vec::new() };
    let rows = rows(&library, &effects);
    let (warn, note) = counts(&rows);
    Ok(json!({
        "ok": passes(&rows, errors.len(), args.allow_warn),
        "library": files.dir.display().to_string(),
        "effects": effects.iter().map(|id| library.effect(*id).name.as_str()).collect::<Vec<_>>(),
        "warn": warn,
        "note": note,
        "findings": rows,
        "errors": errors,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(severity: Severity) -> Row {
        Row { effect: "burst".into(), layer: None, severity, code: "pop-out", message: String::new() }
    }

    #[test]
    fn a_warning_fails_a_lint_unless_allowed_and_a_note_never_does() {
        assert!(passes(&[], 0, false));
        assert!(passes(&[row(Severity::Note)], 0, false));
        assert!(!passes(&[row(Severity::Note), row(Severity::Warn)], 0, false));
        assert!(passes(&[row(Severity::Note), row(Severity::Warn)], 0, true));
        assert_eq!(counts(&[row(Severity::Note), row(Severity::Warn), row(Severity::Warn)]), (2, 1));
    }

    #[test]
    fn a_file_that_does_not_read_fails_it_whatever_is_allowed() {
        assert!(!passes(&[], 1, false));
        assert!(!passes(&[], 1, true));
    }
}
