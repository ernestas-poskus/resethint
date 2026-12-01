//! # resethint
//!
//! Agent-first parsing for coding-agent stop reasons and reset times — the
//! orchestrator core for [`herdr-core`](https://github.com/herdrdev/herdr-core)
//! (`hc`).
//!
//! `resethint` is deliberately small and deterministic:
//!
//! - It parses **human-readable reset hints** found in agent terminals:
//!   `resets 3:45pm`, `resets in 1h 20m`, `try again at Jul 8th, 2026 10:59 AM`,
//!   `resets Mon 12:00am`, `2026-12-01T15:45:00Z`.
//! - Times without a date resolve to the **next occurrence** in a caller-supplied
//!   timezone. The clock is always explicit in the library API.
//! - The library is panic-free on arbitrary terminal text, and every failure
//!   has a stable, serializable error kind.
//!
//! `resethint` is a library only. The `ohc` binary owns the agent-first CLI;
//! it calls [`extract`] and emits the JSON contract.
//!
//! ## Agent-first contract
//!
//! | Property | Guarantee |
//! | --- | --- |
//! | Determinism | `Context` carries `now` and `zone`; nothing reads the ambient clock in library calls |
//! | Serializable | `Reset`, `Kind`, `Confidence`, and `Error` derive `Serialize` for `ohc`'s JSON CLI |
//! | Bounded work | input is capped, extraction scans a bounded tail, no regex backtracking |
//! | Panic-free | `#![forbid(unsafe_code)]`; arbitrary Unicode and random bytes are tested |
//!
//! ## Example
//!
//! ```
//! use chrono::{TimeZone, Utc};
//! use chrono_tz::Tz;
//! use resethint::{extract, Context};
//!
//! let ctx = Context::new(
//!     Utc.with_ymd_and_hms(2026, 12, 1, 10, 0, 0).unwrap(),
//!     "UTC".parse::<Tz>().unwrap(),
//! );
//! let reset = extract("You've hit your session limit · resets 3:45pm", &ctx).unwrap();
//! assert_eq!(reset.at.to_rfc3339(), "2026-12-01T15:45:00+00:00");
//! ```
//!
//! `ohc` — the orchestrator that wraps `hc` — will use this crate for its reset timers; the crate stays independent so other agent tools can use it.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod parse;
pub mod reset;

pub use reset::{
    extract, parse_expr, zone_from_name, Confidence, Context, Error, ErrorKind, Kind, Reset,
};
