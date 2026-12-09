//! Public API contracts and calendar boundaries, independent of agent wording.

use resethint::{extract, parse_expr, zone_from_name, Confidence, Context, Error, ErrorKind, Kind};
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};
use time_tz::TimeZone;

fn instant(raw: &str) -> OffsetDateTime {
    OffsetDateTime::parse(raw, &Rfc3339).unwrap()
}

fn context(now: &str, zone: &str) -> Context {
    Context::from_name(instant(now), zone).unwrap()
}

#[test]
fn clock_rollover_is_strict_and_crosses_calendar_boundaries() {
    for (now, expression, expected) in [
        ("2026-12-01T15:45:00Z", "15:45", "2026-12-02T15:45:00Z"),
        ("2026-12-01T15:44:59Z", "15:45", "2026-12-01T15:45:00Z"),
        ("2026-12-31T23:59:59Z", "00:00", "2027-01-01T00:00:00Z"),
        ("2028-02-28T23:59:59Z", "00:00", "2028-02-29T00:00:00Z"),
        ("2027-02-28T23:59:59Z", "00:00", "2027-03-01T00:00:00Z"),
    ] {
        let reset = parse_expr(expression, &context(now, "UTC")).unwrap();
        assert_eq!(reset.at, instant(expected), "{now}: {expression}");
        assert!(reset.in_seconds > 0);
    }
}

#[test]
fn weekday_can_be_today_or_next_week() {
    // December 1, 2026 is Tuesday.
    for (expression, expected) in [
        ("Tue 10:00:01", "2026-12-01T10:00:01Z"),
        ("Tuesday at 10:00", "2026-12-08T10:00:00Z"),
        ("Tue 9am", "2026-12-08T09:00:00Z"),
        ("Wednesday, at 12am", "2026-12-02T00:00:00Z"),
    ] {
        let reset = parse_expr(expression, &context("2026-12-01T10:00:00Z", "UTC")).unwrap();
        assert_eq!(reset.at, instant(expected), "{expression}");
        assert_eq!(reset.kind, Kind::Weekday);
    }
}

#[test]
fn local_date_controls_clock_and_year_rollover() {
    for (now, zone, expression, expected) in [
        (
            "2026-12-01T23:30:00Z",
            "Asia/Tokyo",
            "9am",
            "2026-12-02T00:00:00Z",
        ),
        (
            "2026-12-01T01:00:00Z",
            "America/Los_Angeles",
            "6pm",
            "2026-12-01T02:00:00Z",
        ),
        (
            "2026-12-31T23:30:00Z",
            "Asia/Tokyo",
            "Jan 1 9am",
            "2027-01-01T00:00:00Z",
        ),
    ] {
        let reset = parse_expr(expression, &context(now, zone)).unwrap();
        assert_eq!(reset.at, instant(expected), "{zone}: {expression}");
        assert_eq!(reset.zone, zone);
    }
}

#[test]
fn explicit_calendar_dates_validate_leap_years_and_keep_stale_instants() {
    let ctx = context("2026-12-01T10:00:00Z", "UTC");
    for (expression, expected) in [
        ("Feb 29, 2028 12pm", "2028-02-29T12:00:00Z"),
        ("Dec 1, 2026 10am", "2026-12-01T10:00:00Z"),
        ("Jan 1, 2025", "2025-01-01T00:00:00Z"),
    ] {
        let reset = parse_expr(expression, &ctx).unwrap();
        assert_eq!(reset.at, instant(expected), "{expression}");
        assert_eq!(reset.kind, Kind::Date);
        assert_eq!(reset.confidence, Confidence::High);
    }
    for expression in [
        "Feb 29, 2027 12pm",
        "Apr 31, 2026 3pm",
        "Jan 0, 2026",
        "Jan 32, 2026",
    ] {
        assert_eq!(
            parse_expr(expression, &ctx).unwrap_err().kind,
            ErrorKind::InvalidExpression,
            "{expression}"
        );
    }
}

#[test]
fn yearless_date_at_now_moves_to_next_year() {
    let ctx = context("2026-12-01T10:00:00Z", "UTC");
    let reset = parse_expr("Dec 1 10am", &ctx).unwrap();
    assert_eq!(reset.at, instant("2027-12-01T10:00:00Z"));
    assert_eq!(reset.confidence, Confidence::Medium);
}

#[test]
fn yearless_leap_day_rolls_to_next_leap_year() {
    for (now, expression, expected) in [
        ("2026-12-01T10:00:00Z", "Feb 29 10am", "2028-02-29T10:00:00Z"),
        ("2028-03-01T10:00:00Z", "Feb 29 10am", "2032-02-29T10:00:00Z"),
        ("2096-03-01T10:00:00Z", "Feb 29 10am", "2104-02-29T10:00:00Z"),
    ] {
        let reset = parse_expr(expression, &context(now, "UTC")).unwrap();
        assert_eq!(reset.at, instant(expected), "{now}: {expression}");
        assert_eq!(reset.confidence, Confidence::Medium);
    }
}

#[test]
fn explicit_zone_overrides_a_non_utc_context() {
    let ctx = context("2026-12-01T10:00:00Z", "Asia/Tokyo");
    for expression in ["3pm UTC", "3pm (UTC)", "3pm Europe/London"] {
        let reset = parse_expr(expression, &ctx).unwrap();
        assert_eq!(reset.at, instant("2026-12-01T15:00:00Z"), "{expression}");
    }
}

#[test]
fn seasonal_aliases_follow_their_iana_zone() {
    for (now, expected) in [
        ("2026-01-01T10:00:00Z", "2026-01-01T23:00:00Z"),
        ("2026-07-01T10:00:00Z", "2026-07-01T22:00:00Z"),
    ] {
        let ctx = context(now, "UTC");
        for alias in ["PT", "PST", "PDT"] {
            let reset = parse_expr(&format!("3pm {alias}"), &ctx).unwrap();
            assert_eq!(reset.at, instant(expected), "{now}: {alias}");
            assert_eq!(reset.zone, "America/Los_Angeles");
        }
    }
}

#[test]
fn dst_fold_chooses_earlier_instant_when_both_are_future() {
    let ctx = context("2026-11-01T04:00:00Z", "America/New_York");
    for expression in ["1:30am", "Sun 1:30am", "Nov 1, 2026 1:30am"] {
        let reset = parse_expr(expression, &ctx).unwrap();
        assert_eq!(reset.at, instant("2026-11-01T05:30:00Z"), "{expression}");
    }
}

#[test]
fn dst_fold_chooses_second_occurrence_when_now_is_between_them() {
    // 2026-11-01 1:30am EDT is 05:30Z; 1:30am EST is 06:30Z.
    let ctx = context("2026-11-01T05:45:00Z", "America/New_York");
    for expression in ["1:30am", "Sun 1:30am", "Nov 1 1:30am"] {
        let reset = parse_expr(expression, &ctx).unwrap();
        assert_eq!(reset.at, instant("2026-11-01T06:30:00Z"), "{expression}");
    }
}

#[test]
fn relative_duration_measures_elapsed_time_across_dst() {
    for (now, expected) in [
        ("2026-03-08T06:30:00Z", "2026-03-08T08:30:00Z"),
        ("2026-11-01T04:30:00Z", "2026-11-01T06:30:00Z"),
    ] {
        let reset = parse_expr("in 2h", &context(now, "America/New_York")).unwrap();
        assert_eq!(reset.at, instant(expected));
        assert_eq!(reset.in_seconds, 7_200);
        assert_eq!(reset.zone, "UTC");
    }
}

#[test]
fn duration_units_and_limits() {
    let ctx = context("2026-12-01T10:00:00Z", "UTC");
    for (expression, seconds) in [
        ("1week 2days 3hrs 4mins 5secs", 788_645),
        ("1w2d3h4m5s", 788_645),
        ("after 1 hour 1 minute 1 second", 3_661),
        ("IN 2 HOURS", 7_200),
        ("0h 1s", 1),
        ("3650d", 315_360_000),
    ] {
        let reset = parse_expr(expression, &ctx).unwrap();
        assert_eq!(reset.in_seconds, seconds, "{expression}");
        assert_eq!(reset.kind, Kind::Relative);
    }
    for expression in [
        "0s",
        "-1h",
        "1.5h",
        "3650d1s",
        "4294967295w",
        "4294967296s",
        "1s1s1s1s1s1s1s",
    ] {
        assert_eq!(
            parse_expr(expression, &ctx).unwrap_err().kind,
            ErrorKind::InvalidExpression,
            "{expression}"
        );
    }
}

#[test]
fn invalid_clocks_and_trailing_text_are_rejected() {
    let ctx = context("2026-12-01T10:00:00Z", "UTC");
    for expression in [
        "0am",
        "13pm",
        "24:00",
        "12:60",
        "12:00:60",
        "3pmjunk",
        "3pm tomorrow",
        "3pm (Unknown/Zone)",
        "3pm (UTC",
        "2026-13-01T00:00:00Z",
        "2026-12-01 99:99",
    ] {
        assert_eq!(
            parse_expr(expression, &ctx).unwrap_err().kind,
            ErrorKind::InvalidExpression,
            "{expression}"
        );
    }
    assert!(parse_expr(" \t3pm.;, \n", &ctx).is_ok());
}

#[test]
fn rfc3339_preserves_fractional_instants_and_normalizes_offsets() {
    let ctx = context("2026-12-01T10:00:00.250Z", "Asia/Tokyo");
    let reset = parse_expr("2026-12-01T15:45:00.750+02:00", &ctx).unwrap();
    assert_eq!(reset.at, instant("2026-12-01T13:45:00.750Z"));
    assert_eq!(reset.at.offset(), UtcOffset::UTC);
    assert_eq!(reset.at_unix(), reset.at.unix_timestamp());
    assert_eq!(reset.at_unix_millis(), reset.at_unix() * 1_000 + 750);
    assert_eq!(reset.in_seconds, 13_500);
    assert_eq!(reset.kind, Kind::Iso);
    assert_eq!(reset.zone, "UTC");
    assert!(reset.anchor.is_none());
    assert!(reset.evidence.is_empty());
}

#[test]
fn equivalent_context_constructors_produce_identical_results() {
    let now = instant("2026-12-01T10:00:00Z");
    let zone = zone_from_name("UTC").unwrap();
    let expected = parse_expr("in 20m", &Context::utc(now)).unwrap();
    for ctx in [
        Context::new(now, zone),
        Context::from_name(now, "UTC").unwrap(),
        Context::from_unix(now.unix_timestamp(), "UTC").unwrap(),
    ] {
        assert_eq!(parse_expr("in 20m", &ctx).unwrap(), expected);
    }
}

#[test]
fn zone_lookup_trims_aliases_and_rejects_unknown_names() {
    for (alias, expected) in [
        (" utc ", "Etc/UTC"),
        ("gMt", "Etc/UTC"),
        ("z", "Etc/UTC"),
        ("edt", "America/New_York"),
        ("cSt", "America/Chicago"),
        ("mdt", "America/Denver"),
        (" Europe/Vilnius ", "Europe/Vilnius"),
    ] {
        assert_eq!(zone_from_name(alias).unwrap().name(), expected, "{alias}");
    }
    for zone in ["", " \t ", "Mars/Olympus", "+02:00"] {
        assert!(zone_from_name(zone).is_none(), "{zone}");
    }
}

#[test]
fn errors_have_stable_kinds_and_actionable_details() {
    let now = instant("2026-12-01T10:00:00Z");
    let ctx = Context::utc(now);
    for (error, kind, name) in [
        (
            parse_expr(" \t\n", &ctx).unwrap_err(),
            ErrorKind::NoMatch,
            "no_match",
        ),
        (
            parse_expr("tomorrow", &ctx).unwrap_err(),
            ErrorKind::InvalidExpression,
            "invalid_expression",
        ),
        (
            Context::from_name(now, "Mars/Olympus").unwrap_err(),
            ErrorKind::InvalidZone,
            "invalid_zone",
        ),
        (
            Context::from_unix(i64::MAX, "UTC").unwrap_err(),
            ErrorKind::InvalidNow,
            "invalid_now",
        ),
        (
            Context::from_unix(i64::MIN, "UTC").unwrap_err(),
            ErrorKind::InvalidNow,
            "invalid_now",
        ),
    ] {
        assert_eq!(error.kind, kind);
        assert_eq!(error.kind_str(), name);
        assert!(!error.message.is_empty());
        assert!(!error.hint.is_empty());
        assert_eq!(error.to_string(), format!("{name}: {}", error.message));
        let _: &dyn std::error::Error = &error;
    }
    let error = Error::new(ErrorKind::NoMatch, "message", "hint");
    assert_eq!(error.message, "message");
    assert_eq!(error.hint, "hint");
}

#[test]
fn relative_calendar_overflow_is_an_error_instead_of_a_panic() {
    let ctx = context("9999-12-31T23:59:59Z", "UTC");
    assert_eq!(
        parse_expr("in 1s", &ctx).unwrap_err().kind,
        ErrorKind::InvalidExpression
    );
    assert!(extract("resets in 1s", &ctx).is_none());
    assert_eq!(
        parse_expr("9999-12-31T23:59:59Z", &ctx).unwrap().in_seconds,
        0
    );
}
