//! The winnow grammar for reset expressions.
//!
//! Two entry points: [`parse_prefix`] parses an expression at the start of a
//! tail (extraction) and [`parse_whole`] requires the input to be consumed
//! (explicit expression). All parsers backtrack cleanly, so alternatives can be
//! tried in order without leaking input.

use time::format_description::well_known::Rfc3339;
use time::macros::format_description;
use time::{Date, OffsetDateTime, PrimitiveDateTime, Time, Weekday};
use time_tz::Tz;
use winnow::ascii::{digit1, space0};
use winnow::combinator::{alt, opt, preceded};
use winnow::error::{ContextError, ErrMode};
use winnow::prelude::*;
use winnow::token::take_while;

use crate::reset::zone_from_name;

type PResult<T> = ModalResult<T, ContextError>;

/// Intermediate AST for a parsed reset expression, before calendar resolution.
///
/// Resolved against a caller-supplied [`crate::Context`] in [`crate::reset`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Parsed {
    Relative {
        seconds: i64,
    },
    Clock {
        hour: u32,
        minute: u32,
        second: u32,
        meridiem: Option<Meridiem>,
        zone: Option<&'static Tz>,
    },
    Weekday {
        weekday: Weekday,
        hour: u32,
        minute: u32,
        second: u32,
        meridiem: Option<Meridiem>,
        zone: Option<&'static Tz>,
    },
    Date {
        year: Option<i32>,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
        meridiem: Option<Meridiem>,
        zone: Option<&'static Tz>,
    },
    Iso {
        at: OffsetDateTime,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Meridiem {
    Am,
    Pm,
}

fn fail<T>() -> PResult<T> {
    Err(ErrMode::Backtrack(ContextError::new()))
}

/// Case-insensitive literal, the one combinator winnow 0.7 does not ship.
fn kw<'i>(word: &'static str) -> impl FnMut(&mut &'i str) -> PResult<()> {
    move |input: &mut &'i str| {
        let stream = *input;
        if stream.len() >= word.len()
            && stream.as_bytes()[..word.len()].eq_ignore_ascii_case(word.as_bytes())
        {
            *input = &stream[word.len()..];
            Ok(())
        } else {
            fail()
        }
    }
}

fn number(input: &mut &str) -> PResult<u32> {
    digit1.parse_to::<u32>().parse_next(input)
}

fn year4(input: &mut &str) -> PResult<i32> {
    let stream = *input;
    if stream.len() >= 4 && stream.as_bytes()[..4].iter().all(u8::is_ascii_digit) {
        let year = stream[..4]
            .parse::<i32>()
            .map_err(|_| ErrMode::Backtrack(ContextError::new()))?;
        *input = &stream[4..];
        Ok(year)
    } else {
        fail()
    }
}

fn month(input: &mut &str) -> PResult<u32> {
    let m = alt((
        alt((
            kw("january").value(1),
            kw("jan").value(1),
            kw("february").value(2),
            kw("feb").value(2),
            kw("march").value(3),
            kw("mar").value(3),
            kw("april").value(4),
            kw("apr").value(4),
            kw("may").value(5),
            kw("june").value(6),
            kw("jun").value(6),
        )),
        alt((
            kw("july").value(7),
            kw("jul").value(7),
            kw("august").value(8),
            kw("aug").value(8),
            kw("september").value(9),
            kw("sept").value(9),
            kw("sep").value(9),
            kw("october").value(10),
            kw("oct").value(10),
            kw("november").value(11),
            kw("nov").value(11),
            kw("december").value(12),
            kw("dec").value(12),
        )),
    ))
    .parse_next(input)?;
    let _ = opt(kw(".")).parse_next(input)?;
    Ok(m)
}

fn weekday(input: &mut &str) -> PResult<Weekday> {
    let day = alt((
        kw("monday").value(Weekday::Monday),
        kw("mon").value(Weekday::Monday),
        kw("tuesday").value(Weekday::Tuesday),
        kw("tues").value(Weekday::Tuesday),
        kw("tue").value(Weekday::Tuesday),
        kw("wednesday").value(Weekday::Wednesday),
        kw("wed").value(Weekday::Wednesday),
        kw("thursday").value(Weekday::Thursday),
        kw("thurs").value(Weekday::Thursday),
        kw("thur").value(Weekday::Thursday),
        kw("thu").value(Weekday::Thursday),
        kw("friday").value(Weekday::Friday),
        kw("fri").value(Weekday::Friday),
        kw("saturday").value(Weekday::Saturday),
        kw("sat").value(Weekday::Saturday),
        kw("sunday").value(Weekday::Sunday),
        kw("sun").value(Weekday::Sunday),
    ))
    .parse_next(input)?;
    let _ = opt(kw(".")).parse_next(input)?;
    Ok(day)
}

fn meridiem(input: &mut &str) -> PResult<Meridiem> {
    alt((
        kw("a.m.").value(Meridiem::Am),
        kw("p.m.").value(Meridiem::Pm),
        kw("am").value(Meridiem::Am),
        kw("pm").value(Meridiem::Pm),
    ))
    .parse_next(input)
}

fn time_of_day(input: &mut &str) -> PResult<(u32, u32, u32, Option<Meridiem>)> {
    let hour = number(input)?;
    let mut minute = 0;
    let mut second = 0;
    if opt(kw(":")).parse_next(input)?.is_some() {
        minute = number(input)?;
        if opt(kw(":")).parse_next(input)?.is_some() {
            second = number(input)?;
        }
    }
    let meridiem = opt(preceded(space0, meridiem)).parse_next(input)?;
    if minute > 59 || second > 59 {
        return fail();
    }
    match meridiem {
        Some(_) if !(1..=12).contains(&hour) => fail(),
        None if hour > 23 => fail(),
        _ => Ok((hour, minute, second, meridiem)),
    }
}

/// Reject bare integers (e.g. `4` in `"4h 58m"`) so they are not mistaken
/// for a 24-hour clock hour; require either a colon or an AM/PM meridiem.
fn time_of_day_checked(input: &mut &str) -> PResult<(u32, u32, u32, Option<Meridiem>)> {
    let start = *input;
    let parsed = time_of_day(input)?;
    let consumed = &start[..start.len() - input.len()];
    if parsed.3.is_none() && !consumed.contains(':') {
        return fail();
    }
    Ok(parsed)
}

fn ordinal_suffix(input: &mut &str) -> PResult<()> {
    alt((kw("st"), kw("nd"), kw("rd"), kw("th"))).parse_next(input)
}

fn duration_unit(input: &mut &str) -> PResult<i64> {
    alt((
        kw("weeks").value(604_800),
        kw("week").value(604_800),
        kw("w").value(604_800),
        kw("days").value(86_400),
        kw("day").value(86_400),
        kw("d").value(86_400),
        kw("hours").value(3_600),
        kw("hour").value(3_600),
        kw("hrs").value(3_600),
        kw("hr").value(3_600),
        kw("h").value(3_600),
        kw("minutes").value(60),
        kw("minute").value(60),
        kw("mins").value(60),
        kw("min").value(60),
        kw("m").value(60),
        kw("seconds").value(1),
        kw("second").value(1),
        kw("secs").value(1),
        kw("sec").value(1),
        kw("s").value(1),
    ))
    .parse_next(input)
}

/// Parse a relative duration (`in 1h 20m`, `after 20s`, `4h 58m`).
///
/// Caps at 6 components and 10 years to bound work and reject absurd inputs.
fn relative(input: &mut &str) -> PResult<Parsed> {
    let _ = opt(alt((kw("in"), kw("after")))).parse_next(input)?;
    let _ = space0.parse_next(input)?;
    let mut total: i64 = 0;
    let mut parts = 0;
    loop {
        let before = *input;
        let Some(value) = opt(number).parse_next(input)? else {
            break;
        };
        let _ = space0.parse_next(input)?;
        let Some(unit) = opt(duration_unit).parse_next(input)? else {
            *input = before;
            break;
        };
        total = total.saturating_add((value as i64).saturating_mul(unit));
        parts += 1;
        let _ = space0.parse_next(input)?;
        if parts == 6 {
            break;
        }
    }
    if parts == 0 || total <= 0 || total > 10 * 365 * 86_400 {
        return fail();
    }
    Ok(Parsed::Relative { seconds: total })
}

/// Optionally parse a trailing timezone (`ET`, `(UTC)`, `Europe/Vilnius`).
///
/// Rolls back cleanly if the token is not a recognized zone so normal prose
/// after a time (e.g. `3pm today`) is left untouched.
fn zone_opt(input: &mut &str) -> PResult<Option<&'static Tz>> {
    let checkpoint = *input;
    let _ = space0.parse_next(input)?;
    let parenthesized = opt(kw("(")).parse_next(input)?.is_some();
    let name = match opt(take_while(1.., |c: char| {
        c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '+' | '-')
    }))
    .parse_next(input)?
    {
        Some(name) => name,
        None => {
            *input = checkpoint;
            return Ok(None);
        }
    };
    if parenthesized && opt(kw(")")).parse_next(input)?.is_none() {
        *input = checkpoint;
        return Ok(None);
    }
    match zone_from_name(name) {
        Some(zone) => Ok(Some(zone)),
        None => {
            *input = checkpoint;
            Ok(None)
        }
    }
}

/// Consume leading prepositions (`at`, `on`, `by`, `around`, `about`, `from`)
/// that frequently sit between an anchor and the time expression.
fn strip_connectors(input: &mut &str) {
    loop {
        let before = *input;
        let _ = space0::<_, ContextError>.parse_next(input);
        let connector = opt(alt((
            kw("at"),
            kw("on"),
            kw("by"),
            kw("around"),
            kw("about"),
            kw("from"),
        )))
        .parse_next(input);
        match connector {
            Ok(Some(())) => {
                let _ = space0::<_, ContextError>.parse_next(input);
            }
            _ => {
                *input = before;
                break;
            }
        }
    }
}

fn clock(input: &mut &str) -> PResult<Parsed> {
    strip_connectors(input);
    let (hour, minute, second, meridiem) = time_of_day_checked(input)?;
    let zone = zone_opt(input)?;
    Ok(Parsed::Clock {
        hour,
        minute,
        second,
        meridiem,
        zone,
    })
}

fn weekday_time(input: &mut &str) -> PResult<Parsed> {
    strip_connectors(input);
    let day = weekday(input)?;
    let _ = space0.parse_next(input)?;
    let _ = opt(kw(",")).parse_next(input)?;
    let _ = space0.parse_next(input)?;
    let _ = opt(kw("at")).parse_next(input)?;
    let _ = space0.parse_next(input)?;
    let (hour, minute, second, meridiem) = time_of_day_checked(input)?;
    let zone = zone_opt(input)?;
    Ok(Parsed::Weekday {
        weekday: day,
        hour,
        minute,
        second,
        meridiem,
        zone,
    })
}

fn date_time(input: &mut &str) -> PResult<Parsed> {
    strip_connectors(input);
    let month = month(input)?;
    let _ = space0.parse_next(input)?;
    let day = number(input)?;
    let _ = opt(ordinal_suffix).parse_next(input)?;
    let _ = opt(kw(",")).parse_next(input)?;
    let _ = space0.parse_next(input)?;
    let year = opt(year4).parse_next(input)?;
    let _ = space0.parse_next(input)?;
    let _ = opt(kw(",")).parse_next(input)?;
    let _ = space0.parse_next(input)?;
    let _ = opt(kw("at")).parse_next(input)?;
    let _ = space0.parse_next(input)?;
    let time = opt(time_of_day_checked).parse_next(input)?;
    let zone = zone_opt(input)?;
    if !(1..=31).contains(&day) {
        return fail();
    }
    let (hour, minute, second, meridiem) = time.unwrap_or((0, 0, 0, None));
    Ok(Parsed::Date {
        year,
        month,
        day,
        hour,
        minute,
        second,
        meridiem,
        zone,
    })
}

fn iso(input: &mut &str) -> PResult<Parsed> {
    strip_connectors(input);
    let stream = *input;
    let end = stream
        .find(|c: char| c.is_whitespace() || matches!(c, ')' | '·' | ',' | ';'))
        .unwrap_or(stream.len());
    if end < 10 {
        return fail();
    }
    let mut token = stream[..end].trim_end_matches(['.', ',', ';']).to_string();
    let mut consumed = end;
    let datetime = format_description!("[year]-[month]-[day]T[hour]:[minute]:[second]");
    let datetime_minutes = format_description!("[year]-[month]-[day]T[hour]:[minute]");
    let date_only = format_description!("[year]-[month]-[day]");
    let mut bad_time = false;
    // `2026-12-01 15:45` is common in logs; join the date and time tokens.
    if token.len() == 10 {
        if let Some(rest) = stream[end..].strip_prefix(' ') {
            let time_end = rest
                .find(|c: char| c.is_whitespace() || matches!(c, ')' | '·' | ',' | ';'))
                .unwrap_or(rest.len());
            let time = rest[..time_end].trim_end_matches(['.', ',', ';']);
            let looks_like_time =
                time.contains(':') && time.chars().next().is_some_and(|c| c.is_ascii_digit());
            if looks_like_time {
                let candidate = format!("{token}T{time}");
                if OffsetDateTime::parse(&candidate, &Rfc3339).is_ok()
                    || PrimitiveDateTime::parse(&candidate, datetime).is_ok()
                    || PrimitiveDateTime::parse(&candidate, datetime_minutes).is_ok()
                {
                    token = candidate;
                    consumed = end + 1 + time_end;
                } else {
                    bad_time = true;
                }
            }
        }
    }
    if bad_time {
        return fail();
    }
    let at = OffsetDateTime::parse(&token, &Rfc3339)
        .ok()
        .or_else(|| {
            PrimitiveDateTime::parse(&token, datetime)
                .ok()
                .map(|value| value.assume_utc())
        })
        .or_else(|| {
            PrimitiveDateTime::parse(&token, datetime_minutes)
                .ok()
                .map(|value| value.assume_utc())
        })
        .or_else(|| {
            Date::parse(&token, date_only)
                .ok()
                .map(|date| PrimitiveDateTime::new(date, Time::MIDNIGHT).assume_utc())
        });
    match at {
        Some(at) => {
            *input = &stream[consumed..];
            Ok(Parsed::Iso { at })
        }
        None => fail(),
    }
}

/// Ensure the match did not stop mid-token (e.g. `4` inside `4h` or `3:45`
/// before `:99`).
fn boundary(rest: &str) -> bool {
    rest.chars()
        .next()
        .is_none_or(|c| !c.is_ascii_alphanumeric() && c != ':')
}

/// Parse an expression at the start of `input`, ignoring any trailing text.
///
/// Tried in specificity order: ISO timestamps and full dates first, then
/// weekday+time, relative durations, and bare clock times last.
pub(crate) fn parse_prefix(input: &str) -> Option<Parsed> {
    let trimmed = input.trim_start_matches(|c: char| {
        c.is_whitespace() || matches!(c, ':' | '-' | '—' | '–' | '·' | ',')
    });
    let parsers: [fn(&mut &str) -> PResult<Parsed>; 5] =
        [iso, date_time, weekday_time, relative, clock];
    for parser in parsers {
        let mut probe = trimmed;
        if let Ok(parsed) = parser(&mut probe) {
            if boundary(probe) {
                return Some(parsed);
            }
        }
    }
    None
}

/// Parse an expression that must consume the whole input.
pub(crate) fn parse_whole(input: &str) -> Option<Parsed> {
    let parsers: [fn(&mut &str) -> PResult<Parsed>; 5] =
        [iso, date_time, weekday_time, relative, clock];
    for parser in parsers {
        let mut probe = input;
        if let Ok(parsed) = parser(&mut probe) {
            if probe
                .trim_matches(|c: char| c.is_whitespace() || matches!(c, '.' | ',' | ';'))
                .is_empty()
            {
                return Some(parsed);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(input: &str) -> Option<Parsed> {
        parse_whole(input)
    }

    #[test]
    fn relative_durations() {
        assert!(matches!(
            p("in 1h 20m"),
            Some(Parsed::Relative { seconds: 4800 })
        ));
        assert!(matches!(
            p("after 20s"),
            Some(Parsed::Relative { seconds: 20 })
        ));
        assert!(matches!(
            p("1h20m"),
            Some(Parsed::Relative { seconds: 4800 })
        ));
    }

    #[test]
    fn clock_forms() {
        assert!(matches!(
            p("3:45pm"),
            Some(Parsed::Clock {
                hour: 3,
                minute: 45,
                meridiem: Some(Meridiem::Pm),
                ..
            })
        ));
        assert!(matches!(p("15:45"), Some(Parsed::Clock { hour: 15, .. })));
        assert!(matches!(p("1am"), Some(Parsed::Clock { hour: 1, .. })));
    }

    #[test]
    fn weekday_and_date_forms() {
        assert!(matches!(
            p("Mon 12:00am"),
            Some(Parsed::Weekday {
                weekday: Weekday::Monday,
                ..
            })
        ));
        assert!(matches!(
            p("Jul 8th, 2026 10:59 AM"),
            Some(Parsed::Date {
                month: 7,
                day: 8,
                year: Some(2026),
                ..
            })
        ));
        assert!(matches!(
            p("Dec 4th, 2026 11:31 AM"),
            Some(Parsed::Date {
                month: 12,
                day: 4,
                ..
            })
        ));
    }

    #[test]
    fn iso_forms() {
        assert!(matches!(
            p("2026-12-01T15:45:00Z"),
            Some(Parsed::Iso { .. })
        ));
        assert!(matches!(
            p("2026-12-01T15:45:00+02:00"),
            Some(Parsed::Iso { .. })
        ));
    }

    #[test]
    fn boundary_prevents_partial_clock_matches() {
        assert_eq!(
            parse_prefix("4h 58m"),
            Some(Parsed::Relative { seconds: 17_880 })
        );
        assert_eq!(
            parse_prefix("3:45pm · note"),
            Some(Parsed::Clock {
                hour: 3,
                minute: 45,
                second: 0,
                meridiem: Some(Meridiem::Pm),
                zone: None
            })
        );
    }
}
