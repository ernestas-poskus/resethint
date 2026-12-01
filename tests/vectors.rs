//! End-to-end vectors from real coding-agent terminals.

use resethint::{extract, parse_expr, Confidence, Context, Kind};

fn ctx(now: &str) -> Context {
    Context::new(now.parse().unwrap(), "UTC".parse().unwrap())
}

fn ctx_tz(now: &str, zone: &str) -> Context {
    Context::new(now.parse().unwrap(), zone.parse().unwrap())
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
fn cli_emits_agent_first_json() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_resethint"))
        .args([
            "reset",
            "extract",
            "You've hit your session limit · resets 3:45pm",
            "--now",
            "2026-12-01T10:00:00Z",
        ])
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], true);
    assert_eq!(json["reset"]["at"], "2026-12-01T15:45:00Z");
    assert_eq!(json["reset"]["kind"], "clock");
}

#[test]
fn cli_no_match_uses_exit_3_and_json_error() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_resethint"))
        .args(["reset", "extract", "no reset here"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], false);
    assert_eq!(json["error"]["kind"], "no_match");
}

#[test]
fn cli_reads_stdin_when_text_is_omitted() {
    use std::io::Write;
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_resethint"))
        .args(["reset", "extract", "--now", "2026-12-01T10:00:00Z"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"resets in 1h 20m\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["reset"]["at"], "2026-12-01T11:20:00Z");
}
