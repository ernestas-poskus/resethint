//! End-to-end vectors from real coding-agent terminals.

use resethint::{extract, parse_expr, Confidence, Context, Kind};
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

fn odt(raw: &str) -> OffsetDateTime {
    OffsetDateTime::parse(raw, &Rfc3339).expect("rfc3339")
}

fn ctx(now: &str) -> Context {
    Context::from_name(odt(now), "UTC").expect("UTC")
}

fn ctx_tz(now: &str, zone: &str) -> Context {
    Context::from_name(odt(now), zone).expect("zone")
}

fn at(now: &str, text: &str) -> String {
    extract(text, &ctx(now)).unwrap().at_rfc3339()
}

#[test]
fn claude_session_limit() {
    let reset = extract(
        "You've hit your session limit · resets 3:45pm",
        &ctx("2026-12-01T10:00:00Z"),
    )
    .unwrap();
    assert_eq!(reset.at_rfc3339(), "2026-12-01T15:45:00Z");
    assert_eq!(reset.kind, Kind::Clock);
    assert_eq!(reset.confidence, Confidence::High);
    assert_eq!(reset.anchor.as_deref(), Some("resets"));
}

#[test]
fn claude_weekly_limit_rolls_to_next_monday() {
    // 2026-12-01 is a Tuesday.
    assert_eq!(
        at(
            "2026-12-01T10:00:00Z",
            "You've hit your weekly limit · resets Mon 12:00am"
        ),
        "2026-12-07T00:00:00Z"
    );
}

#[test]
fn claude_model_limit() {
    assert_eq!(
        at(
            "2026-12-01T10:00:00Z",
            "You've hit your Opus limit · resets 3:45pm"
        ),
        "2026-12-01T15:45:00Z"
    );
}

#[test]
fn claude_warning_is_not_a_stop() {
    assert_eq!(
        at(
            "2026-12-01T10:00:00Z",
            "You've used 85% of your session limit · resets 3:45pm"
        ),
        "2026-12-01T15:45:00Z"
    );
}

#[test]
fn codex_clock_reset() {
    assert_eq!(
        at(
            "2026-12-01T10:00:00Z",
            "You've hit your usage limit. Upgrade to Pro or try again at 11:42 AM."
        ),
        "2026-12-01T11:42:00Z"
    );
}

#[test]
fn codex_dated_reset() {
    assert_eq!(
        at(
            "2026-12-01T10:00:00Z",
            "You've hit your usage limit. Visit https://chatgpt.com/codex/settings/usage or try again at Dec 4th, 2026 11:31 AM."
        ),
        "2026-12-04T11:31:00Z"
    );
}

#[test]
fn date_without_year_rolls_forward() {
    let reset = extract(
        "try again at Jul 8th 10:59 AM",
        &ctx("2026-12-01T10:00:00Z"),
    )
    .unwrap();
    assert_eq!(reset.at_rfc3339(), "2027-07-08T10:59:00Z");
    assert_eq!(reset.confidence, Confidence::Medium);
}

#[test]
fn relative_reset() {
    assert_eq!(
        at("2026-12-01T10:00:00Z", "resets in 1h 20m"),
        "2026-12-01T11:20:00Z"
    );
    assert_eq!(
        at("2026-12-01T10:00:00Z", "try again in 20s"),
        "2026-12-01T10:00:20Z"
    );
}

#[test]
fn iso_reset() {
    assert_eq!(
        at("2026-12-01T10:00:00Z", "resets at 2026-12-01T15:45:00Z"),
        "2026-12-01T15:45:00Z"
    );
    assert_eq!(
        at("2026-12-01T10:00:00Z", "resets 2026-12-01T15:45:00+02:00"),
        "2026-12-01T13:45:00Z"
    );
}

#[test]
fn explicit_zone_wins_over_context() {
    assert_eq!(
        at("2026-12-01T10:00:00Z", "resets 3pm (UTC)"),
        "2026-12-01T15:00:00Z"
    );
    assert_eq!(
        at("2026-12-01T10:00:00Z", "resets 3pm ET"),
        "2026-12-01T20:00:00Z"
    );
}

#[test]
fn context_zone_used_when_text_has_none() {
    let reset = extract(
        "resets 3pm",
        &ctx_tz("2026-12-01T10:00:00Z", "Europe/Vilnius"),
    )
    .unwrap();
    assert_eq!(reset.at_rfc3339(), "2026-12-01T13:00:00Z");
    assert_eq!(reset.zone, "Europe/Vilnius");
}

#[test]
fn twelve_am_and_pm() {
    assert_eq!(
        at("2026-12-01T10:00:00Z", "resets 12:00am"),
        "2026-12-02T00:00:00Z"
    );
    assert_eq!(
        at("2026-12-01T10:00:00Z", "resets 12:00pm"),
        "2026-12-01T12:00:00Z"
    );
}

#[test]
fn last_hint_wins_in_terminal_history() {
    let text = "old: resets 1am\nstill here\nnow: resets 3:45pm";
    assert_eq!(at("2026-12-01T10:00:00Z", text), "2026-12-01T15:45:00Z");
}

#[test]
fn ansi_sequences_do_not_break_extraction() {
    let text = "\u{1b}[1mYou've hit your session limit\u{1b}[0m · resets 3:45pm";
    assert_eq!(at("2026-12-01T10:00:00Z", text), "2026-12-01T15:45:00Z");
}

#[test]
fn limit_messages_without_a_reset_are_not_matches() {
    for text in [
        "API Error: Server is temporarily limiting requests (not your usage limit)",
        "Usage limit reached · wrapping up.",
        "Usage limit reset · Continuing automatically",
        "You've hit your session limit",
        "rate limited, try again later",
        "resets in 1",
    ] {
        assert!(
            extract(text, &ctx("2026-12-01T10:00:00Z")).is_none(),
            "{text:?}"
        );
    }
}

#[test]
fn parse_expr_reports_no_match_and_invalid_input() {
    let ctx = ctx("2026-12-01T10:00:00Z");
    assert_eq!(parse_expr("", &ctx).unwrap_err().kind_str(), "no_match");
    assert_eq!(
        parse_expr("soonish", &ctx).unwrap_err().kind_str(),
        "invalid_expression"
    );
    assert_eq!(
        parse_expr("3:45pm", &ctx).unwrap().at_rfc3339(),
        "2026-12-01T15:45:00Z"
    );
}

#[test]
fn stale_dates_are_returned_with_negative_seconds() {
    let reset = parse_expr("2025-01-01T00:00:00Z", &ctx("2026-12-01T10:00:00Z")).unwrap();
    assert!(reset.in_seconds < 0);
}

#[test]
fn arbitrary_unicode_never_panics() {
    let ctx = ctx("2026-12-01T10:00:00Z");
    let long = "😀".repeat(1000);
    let inputs = [
        "💥 resets 💥",
        "résets 3:45pm",
        "Resets 3:45 PM — ok",
        long.as_str(),
        "\u{0}\u{1}\u{1b}[31mresets 3pm",
        "resets 99:99",
        "resets Feb 30th 10:00 AM",
    ];
    for input in inputs {
        let _ = extract(input, &ctx);
        let _ = parse_expr(input, &ctx);
    }
}

#[test]
fn claude_usage_limit_reached_variants() {
    assert_eq!(
        at(
            "2026-12-01T10:00:00Z",
            "Claude usage limit reached. Resets at 2pm"
        ),
        "2026-12-01T14:00:00Z"
    );
    assert_eq!(
        at(
            "2026-12-01T10:00:00Z",
            "Claude usage limit reached. Your limit will reset at 2pm (America/New_York)"
        ),
        "2026-12-01T19:00:00Z"
    );
    assert_eq!(
        at(
            "2026-12-01T10:00:00Z",
            "5-hour limit reached - resets 3pm (UTC)"
        ),
        "2026-12-01T15:00:00Z"
    );
    assert_eq!(
        at(
            "2026-12-01T10:00:00Z",
            "You've hit your limit · resets 12pm"
        ),
        "2026-12-01T12:00:00Z"
    );
}

#[test]
fn codex_dated_resets() {
    assert_eq!(
        at(
            "2026-12-01T10:00:00Z",
            "You've hit your usage limit. Visit https://chatgpt.com/codex/settings/usage or try again at Jul 25th, 2026 5:55 PM."
        ),
        "2026-07-25T17:55:00Z"
    );
    assert_eq!(
        at(
            "2026-12-01T10:00:00Z",
            "You've hit your usage limit. Visit https://chatgpt.com/settings/usage or try again at Dec 2nd, 2026 1:25 AM."
        ),
        "2026-12-02T01:25:00Z"
    );
}

#[test]
fn agy_quota_reset_after() {
    assert_eq!(
        at(
            "2026-12-01T10:00:00Z",
            "RESOURCE_EXHAUSTED (code 429): You have exhausted your capacity on this model. Your quota will reset after 1h29m57s."
        ),
        "2026-12-01T11:29:57Z"
    );
}

#[test]
fn copilot_relative_retries() {
    assert_eq!(
        at(
            "2026-12-01T10:00:00Z",
            "Rate limit reached. Please try again in 30s."
        ),
        "2026-12-01T10:00:30Z"
    );
    assert_eq!(
        at("2026-12-01T10:00:00Z", "Please try again in 2 hours."),
        "2026-12-01T12:00:00Z"
    );
}

#[test]
fn connective_words_and_commas() {
    assert_eq!(
        at("2026-12-01T10:00:00Z", "resets Dec 30 at 3pm"),
        "2026-12-30T15:00:00Z"
    );
    assert_eq!(
        at("2026-12-01T10:00:00Z", "resets Mon at 12:00am"),
        "2026-12-07T00:00:00Z"
    );
    assert_eq!(
        at(
            "2026-12-01T10:00:00Z",
            "try again at Jul 25th, 2026, 5:55 PM"
        ),
        "2026-07-25T17:55:00Z"
    );
}

#[test]
fn dotted_abbreviations_and_thursday_variants() {
    assert_eq!(
        at("2026-12-01T10:00:00Z", "resets Dec. 30 at 3pm"),
        "2026-12-30T15:00:00Z"
    );
    assert_eq!(
        at("2026-12-01T10:00:00Z", "resets Mon. 12:00am"),
        "2026-12-07T00:00:00Z"
    );
    assert_eq!(
        at("2026-12-01T10:00:00Z", "resets Thurs 3pm"),
        "2026-12-03T15:00:00Z"
    );
    assert_eq!(
        at("2026-12-01T10:00:00Z", "resets Thur. 3pm"),
        "2026-12-03T15:00:00Z"
    );
}

#[test]
fn space_separated_iso_datetime() {
    assert_eq!(
        at("2026-12-01T10:00:00Z", "resets at 2026-12-01 15:45"),
        "2026-12-01T15:45:00Z"
    );
}

#[test]
fn meridiem_zone_and_long_relative_forms() {
    assert_eq!(
        at("2026-12-01T10:00:00Z", "resets 3:45 p.m."),
        "2026-12-01T15:45:00Z"
    );
    assert_eq!(
        at("2026-12-01T10:00:00Z", "resets 3pm PT"),
        "2026-12-01T23:00:00Z"
    );
    assert_eq!(
        at("2026-12-01T10:00:00Z", "resets in 1d 2h 3m"),
        "2026-12-02T12:03:00Z"
    );
    assert_eq!(
        at("2026-12-01T10:00:00Z", "resets after 2h"),
        "2026-12-01T12:00:00Z"
    );
}

#[test]
fn incomplete_or_unsupported_times_do_not_match() {
    for text in [
        "Your quota will reset after",
        "Rate limit reached.",
        "resets at noon",
        "resets at 3",
        "resets at 24:00",
        "resets at 2026-12-01 99:99",
    ] {
        assert!(
            extract(text, &ctx("2026-12-01T10:00:00Z")).is_none(),
            "{text:?}"
        );
    }
}
