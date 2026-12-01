# resethint

**Extract reset times from coding-agent output.** Deterministic, timezone-aware, and designed for agents first.

Coding agents print things like:

```text
You've hit your session limit · resets 3:45pm
You've hit your usage limit. Try again at Jul 8th, 2026 10:59 AM.
resets in 1h 20m
```

A supervisor needs the absolute instant, not the sentence. `resethint` finds the latest reset hint in terminal text and resolves it to UTC using an explicit clock and timezone. It is the reset-timer layer for [`ohc`](https://github.com/herdrdev/herdr-core) — the orchestrator that wraps `hc` — but it has no `hc` dependency, so any agent tool can use it.

## Why not an existing crate?

| Crate | What it does | Why it is not enough |
| --- | --- | --- |
| `humantime`, `fundu`, `jiff` friendly | durations | no clock times, dates, weekdays, or agent anchors |
| `dateparser`, `speedate` | common/ISO date formats | no `resets 3:45pm`, no "next occurrence", no extraction |
| `chrono-english`, `whichtime`, `nattydate` | natural-language dates | no agent-text extraction, no evidence/confidence, no anchor semantics, heavier or fuzzy |
| `jiff`, `chrono` | date-time primitives | excellent foundation; they do not define this parse |

`resethint` is intentionally small: a winnow grammar, chrono/chrono-tz for calendar math, and no regex.

## Agent-first contract

| Property | Guarantee |
| --- | --- |
| Deterministic | the library takes `Context { now, zone }`; nothing reads the ambient clock |
| Machine output | JSON by default: `{"ok":true,"reset":{…}}` or `{"ok":false,"error":{…}}` |
| Stable exits | `0` parsed, `3` no reset hint, `64` bad invocation, `65` bad input |
| Bounded work | input capped, anchor tail capped at 120 chars, no regex backtracking |
| Panic-free | `#![forbid(unsafe_code)]`; arbitrary Unicode and malformed text are tested |
| Auditable | every result carries `kind`, `zone`, `confidence`, `evidence`, `anchor`, `in_seconds` |

## CLI

```console
$ resethint reset extract "You've hit your session limit · resets 3:45pm" \
    --now 2026-12-01T10:00:00Z
{"ok":true,"reset":{"at":"2026-12-01T15:45:00Z","at_unix":1796139900,"kind":"clock","zone":"UTC","confidence":"high","in_seconds":20700,"evidence":"resets 3:45pm","anchor":"resets"}}
```

`--now` makes runs reproducible; without it the current time is used. `--tz` sets the timezone used when the text names none (default `UTC`). Text can come from stdin:

```console
$ hc read worker --lines 120 | resethint reset extract --now 2026-12-01T10:00:00Z
```

Parse a bare expression:

```console
$ resethint reset parse "Mon 12:00am" --now 2026-12-01T10:00:00Z
$ resethint reset parse "in 1h 20m" --now 2026-12-01T10:00:00Z
```

Exit codes: `0` success, `3` no hint found, `64` usage, `65` invalid `--now`/`--tz`/expression. Errors are JSON on stdout so agents do not have to scrape stderr.

## Library

```rust
use chrono::{TimeZone, Utc};
use resethint::{extract, Context};

let ctx = Context::utc(Utc.with_ymd_and_hms(2026, 12, 1, 10, 0, 0).unwrap());
let reset = extract("You've hit your session limit · resets 3:45pm", &ctx).unwrap();

assert_eq!(reset.at_rfc3339(), "2026-12-01T15:45:00Z");
assert_eq!(reset.in_seconds, 20_700);
```

`extract` is infallible and returns `Option<Reset>`; malformed input cannot panic. `parse_expr` returns a structured [`Error`] with a stable `kind` (`no_match`, `invalid_expression`, `invalid_zone`, `invalid_now`) and a hint.

## Supported grammar

| Form | Example |
| --- | --- |
| Relative | `in 1h 20m`, `after 20s`, `4h 58m`, `2 days 3 hours` |
| Clock | `3:45pm`, `1am`, `15:45`, `12:00am`, `9:05:30 PM` |
| Weekday + clock | `Mon 12:00am`, `Monday at 3pm`, `Fri 15:45` |
| Month date + clock | `Jul 8th, 2026 10:59 AM`, `Dec 4, 2026 11:31 AM`, `Aug 8 3pm` |
| ISO / RFC 3339 | `2026-12-01T15:45:00Z`, `2026-12-01T15:45:00+02:00`, `2026-12-01` |
| Timezone suffix | `3pm (UTC)`, `3pm ET`, `3pm Europe/Vilnius` |
| Anchors | `resets`, `resets at`, `resets in`, `reset at`, `try again at`, `try again in`, `retry after`, `continues automatically at`, … |

Not supported on purpose: `tomorrow`, holidays, fuzzy spelling, localized text. Agent CLIs print concrete reset hints, and inventing a date from vague prose is worse than returning no match.

## Semantics

- **Latest hint wins.** Terminal history is oldest-first, so the last parseable anchor is the most recent banner.
- **Next occurrence.** A clock or weekday without a date resolves to the next instant strictly after `now` in the chosen zone.
- **Year-less dates roll forward.** `Jul 8th 10:59 AM` in December means next year; confidence drops to `medium`.
- **Explicit zone wins.** `(UTC)` and IANA suffixes override the context zone; common aliases (`PT`, `ET`, `CT`, `MT`) map to IANA zones.
- **DST gaps move forward.** A wall time skipped by a DST jump resolves to the first valid instant after the gap.
- **Stale explicit dates are returned as-is.** A year-pinned past instant yields a negative `in_seconds`; the caller decides.
- **No false positives.** `Server is temporarily limiting requests (not your usage limit)`, `Usage limit reached · wrapping up.`, and `Usage limit reset · Continuing automatically` have no time expression and return no match.
- **ANSI is stripped.** CSI/OSC sequences from TUI capture do not break extraction.

## Status

`0.1.0` — pre-release. The public API is small and may grow, but existing functions and error kinds are intended to stay compatible.

## Used by

`ohc` (orchestrator for `herdr-core`) uses `resethint` to schedule rate-limit resumes. Using `resethint` elsewhere is encouraged; it knows nothing about `hc`.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option. Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion will be dual-licensed as above, without additional terms.
