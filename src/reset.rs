//! Reset-time extraction and resolution.
//!
//! The grammar lives in the private parse module; this module owns the public types,
//! the anchor scan, and the conversion from a parsed expression to an absolute
//! instant in a timezone.

use serde::{Deserialize, Serialize};
use std::fmt;
use time::format_description::well_known::Rfc3339;
use time::{Date, Duration, Month, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};
use time_tz::{Offset, OffsetResult, PrimitiveDateTimeExt, TimeZone, Tz};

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
    /// Absolute instant, always in UTC.
    #[serde(with = "time::serde::rfc3339")]
    pub at: OffsetDateTime,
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
        self.at.format(&Rfc3339).unwrap_or_default()
    }

    /// The instant as Unix seconds.
    pub fn at_unix(&self) -> i64 {
        self.at.unix_timestamp()
    }

    /// The instant as Unix milliseconds.
    pub fn at_unix_millis(&self) -> i64 {
        i64::try_from(self.at.unix_timestamp_nanos() / 1_000_000).unwrap_or(i64::MAX)
    }
}

/// Caller-supplied clock and timezone. Nothing here reads the ambient clock.
#[derive(Debug, Clone, Copy)]
pub struct Context {
    /// The instant wall-clock expressions are resolved against.
    pub now: OffsetDateTime,
    /// The timezone used when the text does not name one.
    pub zone: &'static Tz,
}

impl Context {
    /// Build a context from an explicit instant and zone.
    pub fn new(now: OffsetDateTime, zone: &'static Tz) -> Self {
        Self { now, zone }
    }

    /// Build a context from an instant and an IANA/alias zone name.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::InvalidZone`] if `zone` is not recognized by
    /// [`zone_from_name`].
    pub fn from_name(now: OffsetDateTime, zone: &str) -> Result<Self, Error> {
        let zone = zone_from_name(zone).ok_or_else(|| {
            Error::new(
                ErrorKind::InvalidZone,
                format!("unknown timezone {zone:?}"),
                "use `UTC`, `Europe/Vilnius`, or a common alias such as `PT`",
            )
        })?;
        Ok(Self { now, zone })
    }

    /// Build a context from Unix seconds and an IANA/alias zone name.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::InvalidNow`] if `now_unix` is out of range for
    /// [`OffsetDateTime`], or [`ErrorKind::InvalidZone`] if `zone` is unknown.
    pub fn from_unix(now_unix: i64, zone: &str) -> Result<Self, Error> {
        let now = OffsetDateTime::from_unix_timestamp(now_unix).map_err(|_| {
            Error::new(
                ErrorKind::InvalidNow,
                format!("{now_unix} is not a valid Unix timestamp"),
                "pass seconds since the epoch",
            )
        })?;
        Self::from_name(now, zone)
    }

    /// Build a context in UTC.
    pub fn utc(now: OffsetDateTime) -> Self {
        Self {
            now,
            zone: zone_from_name("UTC").expect("UTC is in the tz database"),
        }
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
/// Supported case-insensitive aliases: `UTC`, `GMT`, `Z`, `PT`/`PST`/`PDT`
/// (`America/Los_Angeles`), `ET`/`EST`/`EDT` (`America/New_York`),
/// `CT`/`CST`/`CDT` (`America/Chicago`), and `MT`/`MST`/`MDT`
/// (`America/Denver`). Any other name is looked up in the `time-tz` database.
pub fn zone_from_name(name: &str) -> Option<&'static Tz> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let upper = trimmed.to_ascii_uppercase();
    let iana = match upper.as_str() {
        "UTC" | "GMT" | "Z" => "UTC",
        "PT" | "PST" | "PDT" => "America/Los_Angeles",
        "ET" | "EST" | "EDT" => "America/New_York",
        "CT" | "CST" | "CDT" => "America/Chicago",
        "MT" | "MST" | "MDT" => "America/Denver",
        _ => trimmed,
    };
    time_tz::timezones::get_by_name(iana)
}

/// Extract the last reset hint in `text`.
///
/// Strips ANSI CSI/OSC escape sequences, then scans for agent-printed anchors
/// (`resets`, `try again at`, …) and parses a bounded tail after each match.
/// The latest successful anchor wins because terminal history is oldest-first.
/// Inputs larger than 256 KiB return `None` to keep work bounded.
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
            if idx > 0 && lower.as_bytes()[idx - 1].is_ascii_alphanumeric() {
                continue;
            }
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
            if best.as_ref().is_none_or(|(best_idx, _)| idx > *best_idx) {
                best = Some((idx, reset));
            }
        }
    }
    best.map(|(_, reset)| reset)
}

/// Parse a bare expression, requiring the whole input to be consumed.
///
/// # Errors
///
/// - [`ErrorKind::NoMatch`] if `expr` is empty or whitespace-only.
/// - [`ErrorKind::InvalidExpression`] if `expr` cannot be parsed or resolves
///   to an invalid calendar date.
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
    let in_seconds = |at: OffsetDateTime| (at - ctx.now).whole_seconds();
    match parsed {
        Parsed::Relative { seconds } => {
            let at = ctx
                .now
                .checked_add(Duration::seconds(seconds))?
                .to_offset(UtcOffset::UTC);
            Some(Reset {
                at,
                kind: Kind::Relative,
                zone: "UTC".to_string(),
                confidence: Confidence::High,
                evidence: String::new(),
                anchor: None,
                in_seconds: in_seconds(at),
            })
        }
        Parsed::Iso { at } => {
            let at = at.to_offset(UtcOffset::UTC);
            Some(Reset {
                at,
                kind: Kind::Iso,
                zone: "UTC".to_string(),
                confidence: Confidence::High,
                evidence: String::new(),
                anchor: None,
                in_seconds: in_seconds(at),
            })
        }
        Parsed::Clock {
            hour,
            minute,
            second,
            meridiem,
            zone,
        } => {
            let zone = zone.unwrap_or(ctx.zone);
            let (hour, minute, second) = to_24h(hour, minute, second, meridiem)?;
            let time = Time::from_hms(hour, minute, second).ok()?;
            let mut date = local_at(zone, ctx.now).date();
            let mut at = resolve_local_after(zone, PrimitiveDateTime::new(date, time), ctx.now)?;
            if at <= ctx.now {
                date = date.next_day()?;
                at = resolve_local_after(zone, PrimitiveDateTime::new(date, time), ctx.now)?;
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
            let time = Time::from_hms(hour, minute, second).ok()?;
            let mut date = local_at(zone, ctx.now).date();
            for _ in 0..=7 {
                if date.weekday() == weekday {
                    let at =
                        resolve_local_after(zone, PrimitiveDateTime::new(date, time), ctx.now)?;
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
                date = date.next_day()?;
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
            let time = Time::from_hms(hour, minute, second).ok()?;
            let month = Month::try_from(month as u8).ok()?;
            let day = u8::try_from(day).ok()?;
            let now_local = local_at(zone, ctx.now);
            let (at, confidence) = match year {
                Some(year_value) => {
                    let date = Date::from_calendar_date(year_value, month, day).ok()?;
                    let at = resolve_local(zone, PrimitiveDateTime::new(date, time))?;
                    (at, Confidence::High)
                }
                None => {
                    let mut found = None;
                    // Search up to 8 years forward to handle Feb 29 across non-leap century years.
                    for offset in 0..=8 {
                        let Ok(date) =
                            Date::from_calendar_date(now_local.year() + offset, month, day)
                        else {
                            continue;
                        };
                        if let Some(at) =
                            resolve_local_after(zone, PrimitiveDateTime::new(date, time), ctx.now)
                        {
                            if at > ctx.now {
                                found = Some(at);
                                break;
                            }
                        }
                    }
                    (found?, Confidence::Medium)
                }
            };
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

fn local_at(zone: &Tz, instant: OffsetDateTime) -> OffsetDateTime {
    instant.to_offset(zone.get_offset_utc(&instant).to_utc())
}

/// Resolve a wall-clock `PrimitiveDateTime` in `zone` to UTC.
///
/// Ambiguous fall-back times pick the earliest occurrence; non-existent times
/// inside a DST spring-forward gap advance by one hour.
fn resolve_local(zone: &Tz, local: PrimitiveDateTime) -> Option<OffsetDateTime> {
    resolve_local_with(zone, local, |first, second| first.min(second))
}

/// Resolve a wall-clock `PrimitiveDateTime` in `zone` to UTC, preferring the
/// earliest ambiguous fall-back occurrence that is strictly after `after`.
fn resolve_local_after(
    zone: &Tz,
    local: PrimitiveDateTime,
    after: OffsetDateTime,
) -> Option<OffsetDateTime> {
    resolve_local_with(zone, local, |first, second| {
        let (earlier, later) = if first <= second {
            (first, second)
        } else {
            (second, first)
        };
        if earlier > after {
            earlier
        } else if later > after {
            later
        } else {
            earlier
        }
    })
}

fn resolve_local_with(
    zone: &Tz,
    local: PrimitiveDateTime,
    pick_ambiguous: impl Fn(OffsetDateTime, OffsetDateTime) -> OffsetDateTime,
) -> Option<OffsetDateTime> {
    match local.assume_timezone(zone) {
        OffsetResult::Some(at) => Some(at.to_offset(UtcOffset::UTC)),
        OffsetResult::Ambiguous(first, second) => {
            Some(pick_ambiguous(first, second).to_offset(UtcOffset::UTC))
        }
        OffsetResult::None => {
            // DST gap: move to the first valid instant after the skip.
            let shifted = local.checked_add(Duration::hours(1))?;
            match shifted.assume_timezone(zone) {
                OffsetResult::Some(at) => Some(at.to_offset(UtcOffset::UTC)),
                OffsetResult::Ambiguous(first, second) => {
                    Some(pick_ambiguous(first, second).to_offset(UtcOffset::UTC))
                }
                OffsetResult::None => None,
            }
        }
    }
}

fn to_24h(hour: u32, minute: u32, second: u32, meridiem: Option<Meridiem>) -> Option<(u8, u8, u8)> {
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
    Some((
        u8::try_from(hour).ok()?,
        u8::try_from(minute).ok()?,
        u8::try_from(second).ok()?,
    ))
}

/// Cap the unparsed slice after an anchor to 120 bytes or the next
/// line/banner separator (`\n`, `\r`, `·`) to keep parsing strictly bounded.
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

    fn odt(raw: &str) -> OffsetDateTime {
        OffsetDateTime::parse(raw, &Rfc3339).expect("rfc3339")
    }

    fn ctx() -> Context {
        Context::utc(odt("2026-12-01T10:00:00Z"))
    }

    #[test]
    fn ansi_is_stripped() {
        let text = "\u{1b}[1mYou've hit your session limit\u{1b}[0m · resets 3:45pm";
        assert!(extract(text, &ctx()).is_some());
    }

    #[test]
    fn stale_date_is_returned_as_is() {
        let reset = parse_expr("2025-01-01T00:00:00Z", &ctx()).unwrap();
        assert!(reset.in_seconds < 0);
    }
}
