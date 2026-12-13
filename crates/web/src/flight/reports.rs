//! When a client's flight log and journal go to the server ([`Reports`]).
//!
//! Marking the moment ([`Reports::mark`]): an event in the flight log and a mark in the journal,
//! whose lines go at once, and the flight log goes too, once the player said what they saw
//! ([`Reports::noting`], [`Reports::note`]) or [`NOTE_WAIT_MS`] passed. What looks wrong
//! ([`super::anomalies`]) marks itself the same way ([`Reports::found`]), and on a page that keeps
//! a journal sends the flight log by itself [`AFTERMATH_MS`] later (so it holds what followed too),
//! at most once every [`AUTO_SEND_MS`] ([`Reports::due`]). The journal's lines go every
//! [`JOURNAL_EVERY_MS`] ([`Reports::journal_due`]). Sending is the client's (who it signs in as,
//! and the pictures that go with it: [`super::shots`]).

use serde_json::{Value, json};

use super::anomalies::{Anomalies, Vocabulary};

/// How often the journal's lines go to the server (ms).
pub const JOURNAL_EVERY_MS: f64 = 2_000.0;
/// How long after an anomaly its flight log goes, and the least time between two that go by
/// themselves (ms).
pub const AFTERMATH_MS: f64 = 2_000.0;
pub const AUTO_SEND_MS: f64 = 20_000.0;
/// How long a marked moment waits for its note before its flight log goes anyway (ms).
pub const NOTE_WAIT_MS: f64 = 90_000.0;

/// What looks wrong, and when the flight log and the journal go (see the [module docs](self)).
pub struct Reports {
    /// What looks wrong, judged each frame.
    pub anomalies: Anomalies,
    /// A flight log to send by itself: when, and why.
    due: Option<(f64, &'static str)>,
    last_sent_ms: Option<f64>,
    /// A marked moment waits for its note until then (page ms).
    noting: Option<f64>,
    /// When the journal's lines last went (page ms).
    journal_sent_ms: f64,
}

impl Reports {
    /// Nothing marked nor noticed yet; the client's events read as `vocabulary` names them.
    pub fn new(vocabulary: Vocabulary) -> Reports {
        Reports {
            anomalies: Anomalies::new(vocabulary),
            due: None,
            last_sent_ms: None,
            noting: None,
            journal_sent_ms: 0.0,
        }
    }

    /// Mark the moment at `now_ms`: `mark` in the flight log and the journal, whose lines go at
    /// once. `noting`: the client asks the player what they saw, and the flight log waits for it
    /// ([`Reports::note`]) until [`NOTE_WAIT_MS`] has passed; else it is the client's to send now.
    pub fn mark(&mut self, now_ms: f64, noting: bool) {
        super::event("mark", json!({}));
        crate::journal::mark("mark", json!({}));
        self.journal_now();
        if noting {
            self.noting = Some(now_ms + NOTE_WAIT_MS);
        }
    }

    /// Until when a marked moment still waits for its note, while one does.
    pub fn noting(&self) -> Option<f64> {
        self.noting
    }

    /// The marked moment's note, once answered (`text`; none: the player said nothing, or was
    /// waited for long enough): into the flight log and the journal, whose lines go at once. The
    /// flight log is the client's to send now.
    pub fn note(&mut self, text: Option<&str>) {
        self.noting = None;
        if let Some(text) = text {
            super::event("note", json!({ "text": text }));
            crate::journal::mark("note", json!({ "text": text }));
        }
        self.journal_now();
    }

    /// What looks wrong at `now_ms` (an anomaly: its `kind` and what shows it), said: an
    /// `anomaly` event in the flight log and a mark in the journal, whose lines go at once; on a
    /// page that keeps a journal (`journal`) the flight log goes by itself [`AFTERMATH_MS`] later,
    /// with what followed ([`Reports::due`]).
    pub fn found(&mut self, now_ms: f64, kind: &'static str, details: &Value, journal: bool) {
        let mut fields = json!({ "anomaly": kind });
        if let (Value::Object(fields), Value::Object(details)) = (&mut fields, details) {
            fields.extend(details.clone());
        }
        super::event("anomaly", fields);
        crate::journal::mark(kind, details.clone());
        self.journal_now();
        if journal {
            self.due.get_or_insert((now_ms + AFTERMATH_MS, kind));
        }
    }

    /// The flight log due to go by itself at `now_ms`, if one is (why: the anomaly that made it
    /// due), at most once every [`AUTO_SEND_MS`].
    pub fn due(&mut self, now_ms: f64) -> Option<&'static str> {
        let (at, why) = self.due?;
        if now_ms < at {
            return None;
        }
        self.due = None;
        if self.last_sent_ms.is_some_and(|last| now_ms - last < AUTO_SEND_MS) {
            return None;
        }
        self.last_sent_ms = Some(now_ms);
        Some(why)
    }

    /// Whether the journal's lines are due to go at `now_ms` (every [`JOURNAL_EVERY_MS`], or at
    /// once after a mark, a note or an anomaly).
    pub fn journal_due(&self, now_ms: f64) -> bool {
        now_ms - self.journal_sent_ms >= JOURNAL_EVERY_MS
    }

    /// The journal's lines went at `now_ms`.
    pub fn journal_sent(&mut self, now_ms: f64) {
        self.journal_sent_ms = now_ms;
    }

    /// The journal's lines go with the next frame.
    fn journal_now(&mut self) {
        self.journal_sent_ms = f64::NEG_INFINITY;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VOCABULARY: Vocabulary = Vocabulary { routine: &[], travels: &[], errors: &[] };

    #[test]
    fn an_anomaly_sends_its_flight_log_after_its_aftermath_at_most_once_in_a_while() {
        let mut reports = Reports::new(VOCABULARY);
        reports.journal_sent(1_000.0);
        assert!(!reports.journal_due(1_500.0));
        reports.found(1_000.0, "stall", &json!({ "for_ms": 1200 }), true);
        assert!(reports.journal_due(1_000.0), "the journal goes at once");
        assert_eq!(reports.due(2_999.0), None);
        assert_eq!(reports.due(3_000.0), Some("stall"));
        assert_eq!(reports.due(3_001.0), None, "sent once");
        reports.found(4_000.0, "stutter", &json!({}), true);
        assert_eq!(reports.due(6_000.0), None, "within AUTO_SEND_MS of the last");
        reports.found(30_000.0, "loop", &json!({}), false);
        assert_eq!(reports.due(40_000.0), None, "a page keeping no journal sends nothing by itself");
    }

    #[test]
    fn a_marked_moment_waits_for_its_note() {
        let mut reports = Reports::new(VOCABULARY);
        reports.mark(10.0, true);
        assert_eq!(reports.noting(), Some(10.0 + NOTE_WAIT_MS));
        reports.note(Some("it froze"));
        assert_eq!(reports.noting(), None);
        reports.mark(20.0, false);
        assert_eq!(reports.noting(), None, "no note asked: the client sends now");
    }
}
