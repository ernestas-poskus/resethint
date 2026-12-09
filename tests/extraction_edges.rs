//! Extraction behavior around terminal history, control sequences, and limits.

use resethint::{extract, parse_expr, Context};
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

fn context() -> Context {
    Context::utc(OffsetDateTime::parse("2026-12-01T10:00:00Z", &Rfc3339).unwrap())
}

#[test]
fn every_anchor_accepts_its_expected_expression() {
    let ctx = context();
    for anchor in [
        "continues automatically at",
        "continue automatically at",
        "until your limit resets at",
        "limit resets",
        "resets at",
        "reset at",
        "try again at",
        "available at",
        "unlocks at",
        "resets",
        "reset",
    ] {
        let text = format!("{anchor} 3pm");
        assert_eq!(
            extract(&text, &ctx).unwrap().at_rfc3339(),
            "2026-12-01T15:00:00Z",
            "{text}"
        );
    }
    for anchor in [
        "resets in",
        "reset in",
        "try again in",
        "retry after",
        "retry in",
    ] {
        let text = format!("{anchor} 20m");
        assert_eq!(extract(&text, &ctx).unwrap().in_seconds, 1_200, "{text}");
    }
}

#[test]
fn latest_successful_hint_wins_regardless_of_anchor_order_or_timestamp() {
    let ctx = context();
    for text in [
        "resets 5pm\ntry again at 11am",
        "try again at 5pm\nresets 11am",
        "resets 5pm\nresets 11am\nresets tomorrow",
        "resets 5pm\rtry again at 11am",
    ] {
        assert_eq!(
            extract(text, &ctx).unwrap().at_rfc3339(),
            "2026-12-01T11:00:00Z",
            "{text:?}"
        );
    }
}

#[test]
fn separators_and_case_do_not_change_resolution() {
    let ctx = context();
    for text in [
        "RESETS: 3PM",
        "resets — 3pm",
        "resets – 3pm",
        "resets · 3pm",
        "resets, 3pm",
        "resets\t3pm",
    ] {
        assert_eq!(
            extract(text, &ctx).unwrap().at_rfc3339(),
            "2026-12-01T15:00:00Z",
            "{text}"
        );
    }
}

#[test]
fn control_sequences_can_split_anchors_and_expressions() {
    let ctx = context();
    for text in [
        "re\u{1b}[31msets\u{1b}[0m 3\u{1b}[1mpm\u{1b}[0m",
        "\u{1b}]0;resets 1am\u{7}resets 3pm",
        "\u{1b}]0;resets 1am\u{1b}\\resets 3pm",
        "resets \u{1b}]8;;https://example.test\u{7}3pm\u{1b}]8;;\u{7}",
    ] {
        let reset = extract(text, &ctx).unwrap();
        assert_eq!(reset.at_rfc3339(), "2026-12-01T15:00:00Z", "{text:?}");
        assert_eq!(reset.evidence, "resets 3pm");
    }
}

#[test]
fn incomplete_control_sequences_are_safe() {
    let ctx = context();
    for text in [
        "\u{1b}",
        "\u{1b}[",
        "\u{1b}]",
        "\u{1b}]hidden resets 3pm",
        "\u{1b}[31",
    ] {
        assert!(extract(text, &ctx).is_none(), "{text:?}");
    }
    assert_eq!(
        extract("resets 3pm\u{1b}", &ctx).unwrap().evidence,
        "resets 3pm"
    );
}

#[test]
fn extraction_requires_an_anchor_and_an_expression_boundary() {
    let ctx = context();
    for text in [
        "3pm",
        "2026-12-01T15:00:00Z",
        "resets 3pmjunk",
        "resets 15:00:99",
        "resets in 1hourglass",
        "resets 24:00",
        "resets tomorrow",
        "resets 999999999999999999999h",
    ] {
        assert!(extract(text, &ctx).is_none(), "{text}");
    }
    assert!(extract("resets 3pm (more details follow)", &ctx).is_some());
    assert!(parse_expr("3pm (more details follow)", &ctx).is_err());
}

#[test]
fn input_size_limit_is_inclusive_and_measured_in_bytes() {
    let ctx = context();
    let suffix = "resets 3pm";
    let mut text = " ".repeat(256 * 1024 - suffix.len());
    text.push_str(suffix);
    assert!(extract(&text, &ctx).is_some());
    text.push(' ');
    assert!(extract(&text, &ctx).is_none());

    let text = format!("{} {suffix}", "界".repeat(90_000));
    assert!(extract(&text, &ctx).is_none());
}

#[test]
fn expression_scan_stops_at_terminal_line_and_annotation_boundaries() {
    let ctx = context();
    for separator in ["\n", "\r", "·"] {
        let text = format!("resets Mon {separator}12am");
        assert!(extract(&text, &ctx).is_none(), "{text:?}");
    }
    let text = format!("resets Mon {}12am", " ".repeat(121));
    assert!(extract(&text, &ctx).is_none());
}

#[test]
fn evidence_is_one_clean_line_truncated_on_character_boundaries() {
    let ctx = context();
    let text = format!(
        "界🙂 prefix \u{1b}[31mresets 3pm\u{1b}[0m {}\nnext line",
        "界".repeat(110)
    );
    let reset = extract(&text, &ctx).unwrap();
    let expected = format!(
        "{}…",
        format!("resets 3pm {}", "界".repeat(110))
            .chars()
            .take(100)
            .collect::<String>()
    );
    assert_eq!(reset.evidence, expected);
    assert_eq!(reset.evidence.chars().count(), 101);
    assert_eq!(reset.anchor.as_deref(), Some("resets"));
}

#[test]
fn unicode_around_anchor_offsets_preserves_the_instant() {
    let ctx = context();
    // Exercise byte offsets with characters of every UTF-8 width and Unicode case forms.
    for codepoint in [
        0x00, 0x7f, 0x80, 0xff, 0x130, 0x17f, 0x7ff, 0x800, 0x200b, 0x2028, 0xffff, 0x10000,
        0x1f642, 0x10ffff,
    ] {
        let ch = char::from_u32(codepoint).unwrap();
        let text = format!("{ch}resets 3pm {ch}");
        assert_eq!(
            extract(&text, &ctx).unwrap().at_rfc3339(),
            "2026-12-01T15:00:00Z",
            "U+{codepoint:04X}"
        );
    }
}

#[test]
fn anchor_must_start_on_word_boundary() {
    let ctx = context();
    for text in [
        "preset 3pm",
        "presets 3pm",
        "preset at 3pm",
        "presets in 20m",
        "unreset 3pm",
    ] {
        assert!(extract(text, &ctx).is_none(), "{text:?}");
    }
}

#[test]
fn specific_anchor_wins_over_shorter_prefix_at_same_offset() {
    let ctx = context();
    for (text, expected_anchor) in [
        ("resets at 3pm", "resets at"),
        ("resets in 20m", "resets in"),
        ("reset at 3pm", "reset at"),
        ("reset in 20m", "reset in"),
    ] {
        let reset = extract(text, &ctx).unwrap();
        assert_eq!(reset.anchor.as_deref(), Some(expected_anchor), "{text:?}");
    }
}
