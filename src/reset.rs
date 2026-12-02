//! Reset-time extraction and resolution.
//!
//! The grammar lives in [`crate::parse`]; this module owns the public types,
//! the anchor scan, and the conversion from a parsed expression to an absolute
//! instant in a timezone.

use chrono::{
    DateTime, Datelike, Duration, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, SecondsFormat,
    TimeZone, Utc,
};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use std::fmt;

use crate::parse::{self, Meridiem, Parsed};

/// Why the reset hint was understood, for auditing and corpus tagging.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// `resets in 1h 20m`
    Relative,
    /// `resets 3:45pm`
    Clock,
    /// `resets Mon 12:00am`
    Weekday,
    /// `try again at Jul 8th, 2026 10:59 AM`
    Date,
    /// `2026-12-01T15:45:00Z`
    Iso,
}

/// How much the parser trusted the evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    /// Parsed, but a field was inferred (for example a missing year).
    Low,
    /// Parsed from a complete expression or an explicit anchor.
    Medium,
    /// Parsed from an explicit anchor with a complete date/time or duration.
    High,
}

/// One reset hint resolved to an instant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reset {
    /// Absolute instant in UTC.
    pub at: DateTime<Utc>,
    /// How the expression was understood.
    pub kind: Kind,
    /// IANA name of the timezone used to resolve wall-clock text.
    pub zone: String,
    /// Parser confidence.
    pub confidence: Confidence,
    /// The matched terminal text, shortened.
    pub evidence: String,
    /// The anchor that led to the expression, when extraction found one.
    pub anchor: Option<String>,
    /// `at - now`, in whole seconds (may be negative for a stale banner).
    pub in_seconds: i64,
}

impl Reset {
    /// RFC 3339 with seconds precision, always `Z`.
    pub fn at_rfc3339(&self) -> String {
        self.at.to_rfc3339_opts(SecondsFormat::Secs, true)
    }
}

/// Caller-supplied clock and timezone. Nothing here reads the ambient clock.
#[derive(Debug, Clone, Copy)]
pub struct Context {
    /// The instant wall-clock expressions are resolved against.
    pub now: DateTime<Utc>,
    /// The timezone used when the text does not name one.
    pub zone: Tz,
}

impl Context {
    /// Build a context from an explicit instant and zone.
    pub fn new(now: DateTime<Utc>, zone: Tz) -> Self {
        Self { now, zone }
    }

    /// Build a context in UTC.
    pub fn utc(now: DateTime<Utc>) -> Self {
        Self { now, zone: Tz::UTC }
    }
}

/// Machine-readable failure kinds. These are stable API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// The text contained no reset hint.
    NoMatch,
    /// The expression looked like a time but could not be resolved.
    InvalidExpression,
    /// The requested timezone is unknown.
    InvalidZone,
    /// The supplied `now` is not a valid instant.
    InvalidNow,
}

/// An agent-first error: kind, message, and an actionable hint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Error {
    /// Stable category.
    pub kind: ErrorKind,
    /// Human-readable explanation.
    pub message: String,
    /// What the caller can do next.
    pub hint: String,
}

impl Error {
    /// Construct an error.
    pub fn new(kind: ErrorKind, message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            hint: hint.into(),
        }
    }

    /// The stable kind as a string slice.
    pub fn kind_str(&self) -> &'static str {
        match self.kind {
            ErrorKind::NoMatch => "no_match",
            ErrorKind::InvalidExpression => "invalid_expression",
            ErrorKind::InvalidZone => "invalid_zone",
            ErrorKind::InvalidNow => "invalid_now",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind_str(), self.message)
    }
}

impl std::error::Error for Error {}

/// Resolve the timezone names agents actually print, plus IANA names.
///
/// Aliases: `UTC`, `GMT`, `Z`, `PT/EST/...`; anything else is passed to
/// `chrono-tz`.
pub fn zone_from_name(name: &str) -> Option<Tz> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let upper = trimmed.to_ascii_uppercase();
    let iana = match upper.as_str() {
        "UTC" | "GMT" | "Z" => return Some(Tz::UTC),
        "PT" | "PST" | "PDT" => "America/Los_Angeles",
        "ET" | "EST" | "EDT" => "America/New_York",
        "CT" | "CST" | "CDT" => "America/Chicago",
        "MT" | "MST" | "MDT" => "America/Denver",
        _ => trimmed,
    };
    iana.parse::<Tz>().ok()
}

/// Extract the last reset hint in `text`.
///
/// The scan looks for agent-printed anchors (`resets`, `try again at`, …) and
/// parses the text that follows each one. The latest successful anchor wins,
/// because terminal history is oldest-first.
pub fn extract(text: &str, ctx: &Context) -> Option<Reset> {
    if text.len() > 256 * 1024 {
        return None;
    }
    let clean = strip_ansi(text);
    let lower = clean.to_ascii_lowercase();

    const ANCHORS: &[&str] = &[
        "continues automatically at",
        "continue automatically at",
        "until your limit resets at",
        "limit resets",
        "resets in",
        "resets at",
        "reset in",
        "reset at",
        "try again at",
        "try again in",
        "retry after",
        "retry in",
        "available at",
        "unlocks at",
        "resets",
        "reset",
    ];

    let mut best: Option<(usize, Reset)> = None;
    for anchor in ANCHORS {
        for (idx, _) in lower.match_indices(anchor) {
            let after = idx + anchor.len();
            let tail = clean[after..].trim_start_matches(|c: char| {
                c.is_whitespace() || matches!(c, ':' | '-' | '—' | '–' | '·' | ',')
            });
            let tail = bounded_tail(tail);
            let Some(parsed) = parse::parse_prefix(tail) else {
                continue;
            };
            let Some(mut reset) = resolve(parsed, ctx) else {
                continue;
            };
            reset.anchor = Some((*anchor).to_string());
            reset.evidence = evidence(&clean[idx..]);
            if best.as_ref().map_or(true, |(best_idx, _)| idx >= *best_idx) {
                best = Some((idx, reset));
            }
        }
    }
    best.map(|(_, reset)| reset)
}

/// Parse a bare expression, requiring the whole input to be consumed.
pub fn parse_expr(expr: &str, ctx: &Context) -> Result<Reset, Error> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return Err(Error::new(
            ErrorKind::NoMatch,
            "empty expression",
            "pass a time such as `3:45pm`, `in 1h 20m`, or `2026-12-01T15:45:00Z`",
        ));
    }
    let parsed = parse::parse_whole(trimmed).ok_or_else(|| {
        Error::new(
            ErrorKind::InvalidExpression,
            format!("could not parse {trimmed:?} as a time"),
            "try `3:45pm`, `Mon 12:00am`, `Jul 8th, 2026 10:59 AM`, `in 1h 20m`, or RFC 3339",
        )
    })?;
    resolve(parsed, ctx).ok_or_else(|| {
        Error::new(
            ErrorKind::InvalidExpression,
            format!("{trimmed:?} is not a valid date in this calendar"),
            "check the day of month and the timezone (for example, a DST gap)",
        )
    })
}

fn resolve(parsed: Parsed, ctx: &Context) -> Option<Reset> {
    let in_seconds = |at: DateTime<Utc>| (at - ctx.now).num_seconds();
    match parsed {
        Parsed::Relative { seconds } => {
            let at = ctx.now.checked_add_signed(Duration::seconds(seconds))?;
            Some(Reset {
                at,
                kind: Kind::Relative,
                zone: ctx.zone.name().to_string(),
                confidence: Confidence::High,
                evidence: String::new(),
                anchor: None,
                in_seconds: in_seconds(at),
            })
        }
        Parsed::Iso { at } => Some(Reset {
            at,
            kind: Kind::Iso,
            zone: "UTC".to_string(),
            confidence: Confidence::High,
            evidence: String::new(),
            anchor: None,
            in_seconds: in_seconds(at),
        }),
        Parsed::Clock {
            hour,
            minute,
            second,
            meridiem,
            zone,
        } => {
            let zone = zone.unwrap_or(ctx.zone);
            let (hour, minute, second) = to_24h(hour, minute, second, meridiem)?;
            let now_local = ctx.now.with_timezone(&zone);
            let time = NaiveTime::from_hms_opt(hour, minute, second)?;
            let mut date = now_local.date_naive();
            let mut at = resolve_local(zone, date.and_time(time))?;
            if at <= ctx.now {
                date = date.succ_opt()?;
                at = resolve_local(zone, date.and_time(time))?;
            }
            Some(Reset {
                at,
                kind: Kind::Clock,
                zone: zone.name().to_string(),
                confidence: Confidence::High,
                evidence: String::new(),
                anchor: None,
                in_seconds: in_seconds(at),
            })
        }
        Parsed::Weekday {
            weekday,
            hour,
            minute,
            second,
            meridiem,
            zone,
        } => {
            let zone = zone.unwrap_or(ctx.zone);
            let (hour, minute, second) = to_24h(hour, minute, second, meridiem)?;
            let time = NaiveTime::from_hms_opt(hour, minute, second)?;
            let now_local = ctx.now.with_timezone(&zone);
            let mut date = now_local.date_naive();
            for _ in 0..=7 {
                if date.weekday() == weekday {
                    let at = resolve_local(zone, date.and_time(time))?;
                    if at > ctx.now {
                        return Some(Reset {
                            at,
                            kind: Kind::Weekday,
                            zone: zone.name().to_string(),
                            confidence: Confidence::High,
                            evidence: String::new(),
                            anchor: None,
                            in_seconds: in_seconds(at),
                        });
                    }
                }
                date = date.succ_opt()?;
            }
            None
        }
        Parsed::Date {
            year,
            month,
            day,
            hour,
            minute,
            second,
            meridiem,
            zone,
        } => {
            let zone = zone.unwrap_or(ctx.zone);
            let (hour, minute, second) = to_24h(hour, minute, second, meridiem)?;
            let time = NaiveTime::from_hms_opt(hour, minute, second)?;
            let now_local = ctx.now.with_timezone(&zone);
            let year_opt = year;
            let year = year_opt.unwrap_or_else(|| now_local.year());
            let mut date = NaiveDate::from_ymd_opt(year, month, day)?;
            let mut at = resolve_local(zone, date.and_time(time))?;
            let confidence = if year_opt.is_none() {
                Confidence::Medium
            } else {
                Confidence::High
            };
            if year_opt.is_none() && at <= ctx.now {
                date = NaiveDate::from_ymd_opt(year + 1, month, day)?;
                at = resolve_local(zone, date.and_time(time))?;
            }
            Some(Reset {
                at,
                kind: Kind::Date,
                zone: zone.name().to_string(),
                confidence,
                evidence: String::new(),
                anchor: None,
                in_seconds: in_seconds(at),
            })
        }
    }
}

fn to_24h(
    hour: u32,
    minute: u32,
    second: u32,
    meridiem: Option<Meridiem>,
) -> Option<(u32, u32, u32)> {
    if minute > 59 || second > 59 {
        return None;
    }
    let hour = match meridiem {
        Some(Meridiem::Am) => {
            if !(1..=12).contains(&hour) {
                return None;
            }
            if hour == 12 {
                0
            } else {
                hour
            }
        }
        Some(Meridiem::Pm) => {
            if !(1..=12).contains(&hour) {
                return None;
            }
            if hour == 12 {
                12
            } else {
                hour + 12
            }
        }
        None => {
            if hour > 23 {
                return None;
            }
            hour
        }
    };
    Some((hour, minute, second))
}

fn resolve_local(zone: Tz, local: NaiveDateTime) -> Option<DateTime<Utc>> {
    match zone.from_local_datetime(&local) {
        LocalResult::Single(dt) => Some(dt.with_timezone(&Utc)),
        LocalResult::Ambiguous(earliest, _) => Some(earliest.with_timezone(&Utc)),
        LocalResult::None => {
            // DST gap: the wall clock skipped this time. Move to the first
            // valid instant after the gap instead of failing the whole parse.
            let shifted = local.checked_add_signed(Duration::hours(1))?;
            zone.from_local_datetime(&shifted)
                .earliest()
                .map(|dt| dt.with_timezone(&Utc))
        }
    }
}

fn bounded_tail(text: &str) -> &str {
    let mut end = text.len();
    for (idx, ch) in text.char_indices() {
        if idx > 120 || ch == '\n' || ch == '\r' || ch == '·' {
            end = idx;
            break;
        }
    }
    &text[..end]
}

fn evidence(text: &str) -> String {
    let line = text.lines().next().unwrap_or(text);
    let mut out: String = line.chars().take(100).collect();
    if line.chars().count() > 100 {
        out.push('…');
    }
    out.trim().to_string()
}

/// Remove CSI/OSC sequences so TUI capture can be parsed as plain text.
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\u{1b}' {
            out.push(ch);
            continue;
        }
        match chars.peek().copied() {
            Some('[') => {
                chars.next();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                chars.next();
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            Some(_) => {
                chars.next();
            }
            None => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ansi_is_stripped() {
        let text = "\u{1b}[1mYou've hit your session limit\u{1b}[0m · resets 3:45pm";
        assert!(extract(text, &ctx()).is_some());
    }

    fn ctx() -> Context {
        Context::utc(Utc.with_ymd_and_hms(2026, 12, 1, 10, 0, 0).unwrap())
    }

    #[test]
    fn stale_date_is_returned_as_is() {
        let r = parse_expr("2025-01-01T00:00:00Z", &ctx()).unwrap();
        assert!(r.in_seconds < 0);
    }
}
