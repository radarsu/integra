//! How a number reads, each spelling once: a clock ("4:05"), a countdown ("2.7", "24"), a count at
//! a glance ("12k", "1.2M"), a count in full ("12,345"), or so many decimals. What the number
//! counts (seconds, coins, people) is the caller's; how it is written is here, so a document's
//! text holes (`integra_ui`: `{left:clock}`) and a program's own words write it alike.
//!
//! - **Time left reads zero only once nothing is.** A clock and a countdown round up at their
//!   last digit (a binary fraction a hair over a digit is that digit), so a wait never reads
//!   shorter than it is; a clock counting along rounds the same way, one rule for both.
//! - **A count never reads more than there is.** A compact count rounds down ("9,999" reads
//!   "9.9k"), and so does a grouped one.
//! - **Nothing is negative** but a grouped count and decimals: a clock, a countdown and a compact
//!   count read a number under zero as zero.

use std::fmt::Write;

/// A way a number is written ([`Figure::write`]), named in a document's text hole after a colon
/// ([`Figure::parse`]: `{left:clock}`, `{price:compact}`, `{speed:1}`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Figure {
    /// So many decimals, rounded to the nearest (`1`, `2`, …; none: `0`).
    Decimals(u8),
    /// Seconds on a clock: "m:ss", and from an hour "h:mm:ss" (`clock`).
    Clock,
    /// [`Figure::Clock`] to the tenth of a second: "m:ss.t" (`clock.1`).
    ClockTenths,
    /// Seconds left, as short as a key's face needs: to the tenth under ten seconds ("2.7"), whole
    /// seconds from there ("24") (`countdown`).
    Countdown,
    /// A count at a glance, four characters at most: in full under a thousand ("999"), else in
    /// thousands ("9.9k", "12k", "250k"), millions ("1.2M") or billions ("4.2B") (`compact`).
    Compact,
    /// A count in full, its thousands grouped: "12,345" (`grouped`).
    Grouped,
}

/// A hair under one of a figure's last digits: what a binary fraction may be over one it means.
const HAIR: f64 = 1e-6;

/// Seconds from which a countdown leaves out its tenths.
const TENTHS_UNDER: f64 = 10.0;

impl Figure {
    /// The figure a document names: a count of decimals, or `clock`, `clock.1`, `countdown`,
    /// `compact`, `grouped`.
    pub fn parse(spec: &str) -> Option<Figure> {
        Some(match spec {
            "clock" => Figure::Clock,
            "clock.1" => Figure::ClockTenths,
            "countdown" => Figure::Countdown,
            "compact" => Figure::Compact,
            "grouped" => Figure::Grouped,
            decimals => Figure::Decimals(decimals.parse().ok()?),
        })
    }

    /// `n` written this way, appended to `out`.
    pub fn write(self, n: f64, out: &mut String) {
        match self {
            Figure::Decimals(d) => {
                let _ = write!(out, "{:.*}", usize::from(d), n);
            }
            Figure::Clock => clock(up(n, 1.0), None, out),
            Figure::ClockTenths => {
                let tenths = up(n, 10.0);
                clock(tenths / 10, Some(tenths % 10), out);
            }
            Figure::Countdown => {
                let tenths = up(n, 10.0);
                if (tenths as f64) < TENTHS_UNDER * 10.0 {
                    let _ = write!(out, "{}.{}", tenths / 10, tenths % 10);
                } else {
                    let _ = write!(out, "{}", up(n, 1.0));
                }
            }
            Figure::Compact => compact(down(n), out),
            Figure::Grouped => {
                if n <= -1.0 {
                    out.push('-');
                }
                grouped(down(n.abs()), out);
            }
        }
    }

    /// `n` written this way.
    pub fn text(self, n: f64) -> String {
        let mut out = String::new();
        self.write(n, &mut out);
        out
    }
}

/// `n` in units of `1 / per`, rounded up (none under zero).
fn up(n: f64, per: f64) -> u64 {
    (n * per - HAIR).ceil().max(0.0) as u64
}

/// `n` rounded down to a whole (none under zero).
fn down(n: f64) -> u64 {
    (n + HAIR).floor().max(0.0) as u64
}

/// Whole seconds as "m:ss" ("h:mm:ss" from an hour), and the tenth after them.
fn clock(seconds: u64, tenth: Option<u64>, out: &mut String) {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let _ = if h > 0 { write!(out, "{h}:{m:02}:{s:02}") } else { write!(out, "{m}:{s:02}") };
    if let Some(t) = tenth {
        let _ = write!(out, ".{t}");
    }
}

fn compact(n: u64, out: &mut String) {
    let (unit, of) = match n {
        0..1_000 => {
            let _ = write!(out, "{n}");
            return;
        }
        1_000..1_000_000 => ('k', 1_000),
        1_000_000..1_000_000_000 => ('M', 1_000_000),
        _ => ('B', 1_000_000_000),
    };
    let (whole, tenth) = (n / of, n % of * 10 / of);
    let _ = match whole {
        0..10 if tenth > 0 => write!(out, "{whole}.{tenth}{unit}"),
        _ => write!(out, "{whole}{unit}"),
    };
}

fn grouped(n: u64, out: &mut String) {
    let digits = n.to_string();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_names_each_figure() {
        assert_eq!(Figure::parse("1"), Some(Figure::Decimals(1)));
        assert_eq!(Figure::parse("clock"), Some(Figure::Clock));
        assert_eq!(Figure::parse("clock.1"), Some(Figure::ClockTenths));
        assert_eq!(Figure::parse("countdown"), Some(Figure::Countdown));
        assert_eq!(Figure::parse("compact"), Some(Figure::Compact));
        assert_eq!(Figure::parse("grouped"), Some(Figure::Grouped));
        assert_eq!(Figure::parse("hours"), None);
    }

    #[test]
    fn a_clock_reads_zero_only_once_nothing_is_left() {
        let clock = |s| Figure::Clock.text(s);
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(0.01), "0:01");
        assert_eq!(clock(59.0), "0:59");
        assert_eq!(clock(72.0), "1:12");
        assert_eq!(clock(479.5), "8:00");
        assert_eq!(clock(3600.0), "1:00:00");
        assert_eq!(clock(3725.0), "1:02:05");
        assert_eq!(clock(-4.0), "0:00");
        let tenths = |s| Figure::ClockTenths.text(s);
        assert_eq!(tenths(0.0), "0:00.0");
        // 738 ticks at 60 a second: 12.3 s, a binary fraction either side of it.
        assert_eq!(tenths(738.0 / 60.0), "0:12.3");
        assert_eq!(tenths(12.31), "0:12.4");
        assert_eq!(tenths(75.0), "1:15.0");
    }

    #[test]
    fn a_countdown_shows_tenths_only_in_its_last_ten_seconds() {
        let countdown = |s| Figure::Countdown.text(s);
        assert_eq!(countdown(0.0), "0.0");
        assert_eq!(countdown(0.01), "0.1");
        assert_eq!(countdown(2.65), "2.7");
        assert_eq!(countdown(9.9), "9.9");
        assert_eq!(countdown(9.95), "10");
        assert_eq!(countdown(23.2), "24");
        assert_eq!(countdown(-1.0), "0.0");
    }

    #[test]
    fn a_compact_count_never_reads_more_than_there_is_in_four_characters() {
        let compact = |n| Figure::Compact.text(n);
        assert_eq!(compact(5.0), "5");
        assert_eq!(compact(999.0), "999");
        assert_eq!(compact(5_000.0), "5k");
        assert_eq!(compact(9_999.0), "9.9k");
        assert_eq!(compact(10_000.0), "10k");
        assert_eq!(compact(12_550.0), "12k");
        assert_eq!(compact(999_999.0), "999k");
        assert_eq!(compact(1_250_000.0), "1.2M");
        assert_eq!(compact(4_200_000_000.0), "4.2B");
        assert!((0..40).map(|k| compact(7f64.powi(k).min(u32::MAX as f64))).all(|p| p.chars().count() <= 4));
    }

    #[test]
    fn a_grouped_count_puts_a_comma_between_its_thousands() {
        let grouped = |n| Figure::Grouped.text(n);
        assert_eq!(grouped(0.0), "0");
        assert_eq!(grouped(999.0), "999");
        assert_eq!(grouped(1_000.0), "1,000");
        assert_eq!(grouped(12_345.0), "12,345");
        assert_eq!(grouped(1_234_567.9), "1,234,567");
        assert_eq!(grouped(-12_345.0), "-12,345");
    }

    #[test]
    fn decimals_round_to_the_nearest() {
        assert_eq!(Figure::Decimals(0).text(2.6), "3");
        assert_eq!(Figure::Decimals(1).text(2.26), "2.3");
        assert_eq!(Figure::Decimals(2).text(-0.5), "-0.50");
    }
}
