//! `resethint` CLI: agent-first, JSON by default, stable exit codes.

use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};
use clap::{error::ErrorKind as ClapErrorKind, Parser, Subcommand};
use resethint::{extract, parse_expr, zone_from_name, Context, Error, ErrorKind, Kind, Reset};
use serde::Serialize;
use std::io::Read;

const EXIT_OK: i32 = 0;
const EXIT_NO_MATCH: i32 = 3;
const EXIT_USAGE: i32 = 64;
const EXIT_INPUT: i32 = 65;

#[derive(Debug, Parser)]
#[command(
    name = "resethint",
    version,
    about = "Extract reset times from coding-agent output — deterministic, timezone-aware, agent-first",
    long_about = "Parse the reset hints coding agents print in terminals.\n\n\
                  JSON is the default so agents can consume it directly; pass --human for people.\n\n\
                  Exit codes: 0 parsed, 3 no reset hint, 64 bad invocation, 65 bad input."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Parse reset hints from agent output
    Reset {
        #[command(subcommand)]
        command: ResetCommand,
    },
}

#[derive(Debug, Subcommand)]
enum ResetCommand {
    /// Find the last reset hint in terminal text (stdin when TEXT is omitted)
    Extract {
        /// Terminal text; input is read from stdin when omitted
        #[arg(value_name = "TEXT", num_args = 0..)]
        text: Vec<String>,
        /// Resolve against this instant instead of the wall clock (RFC 3339)
        #[arg(long, value_name = "RFC3339")]
        now: Option<String>,
        /// Timezone for wall-clock text that names none
        #[arg(long, value_name = "ZONE", default_value = "UTC")]
        tz: String,
        /// Human-readable output instead of JSON
        #[arg(long)]
        human: bool,
        /// Pretty-print JSON
        #[arg(long)]
        pretty: bool,
    },
    /// Parse a bare time expression
    Parse {
        /// The expression, for example `3:45pm` or `in 1h 20m`
        #[arg(value_name = "EXPR", num_args = 0..)]
        text: Vec<String>,
        /// Resolve against this instant instead of the wall clock (RFC 3339)
        #[arg(long, value_name = "RFC3339")]
        now: Option<String>,
        /// Timezone for wall-clock text that names none
        #[arg(long, value_name = "ZONE", default_value = "UTC")]
        tz: String,
        /// Human-readable output instead of JSON
        #[arg(long)]
        human: bool,
        /// Pretty-print JSON
        #[arg(long)]
        pretty: bool,
    },
}

#[derive(Serialize)]
struct OkOut {
    ok: bool,
    reset: ResetOut,
}

#[derive(Serialize)]
struct ResetOut {
    at: String,
    at_unix: i64,
    kind: &'static str,
    zone: String,
    confidence: &'static str,
    in_seconds: i64,
    evidence: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    anchor: Option<String>,
}

#[derive(Serialize)]
struct ErrOut {
    ok: bool,
    error: Error,
}

fn kind_str(kind: Kind) -> &'static str {
    match kind {
        Kind::Relative => "relative",
        Kind::Clock => "clock",
        Kind::Weekday => "weekday",
        Kind::Date => "date",
        Kind::Iso => "iso",
    }
}

fn confidence_str(confidence: resethint::Confidence) -> &'static str {
    match confidence {
        resethint::Confidence::Low => "low",
        resethint::Confidence::Medium => "medium",
        resethint::Confidence::High => "high",
    }
}

fn print_ok(reset: &Reset, pretty: bool) {
    let out = OkOut {
        ok: true,
        reset: ResetOut {
            at: reset.at_rfc3339(),
            at_unix: reset.at.timestamp(),
            kind: kind_str(reset.kind),
            zone: reset.zone.clone(),
            confidence: confidence_str(reset.confidence),
            in_seconds: reset.in_seconds,
            evidence: reset.evidence.clone(),
            anchor: reset.anchor.clone(),
        },
    };
    if pretty {
        println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
    } else {
        println!("{}", serde_json::to_string(&out).unwrap_or_default());
    }
}

fn print_err(error: &Error, pretty: bool) -> i32 {
    let out = ErrOut {
        ok: false,
        error: error.clone(),
    };
    if pretty {
        println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
    } else {
        println!("{}", serde_json::to_string(&out).unwrap_or_default());
    }
    match error.kind {
        ErrorKind::NoMatch => EXIT_NO_MATCH,
        _ => EXIT_INPUT,
    }
}

fn parse_now(raw: Option<&str>) -> Result<DateTime<Utc>, Error> {
    match raw {
        None => Ok(Utc::now()),
        Some(value) => {
            if let Ok(dt) = DateTime::parse_from_rfc3339(value) {
                return Ok(dt.with_timezone(&Utc));
            }
            if let Ok(naive) = NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S") {
                return Ok(Utc.from_utc_datetime(&naive));
            }
            Err(Error::new(
                ErrorKind::InvalidNow,
                format!("{value:?} is not an RFC 3339 instant"),
                "use `2026-12-01T10:00:00Z` or `2026-12-01T10:00:00+02:00`",
            ))
        }
    }
}

fn context(now: Option<&str>, tz: &str) -> Result<Context, Error> {
    let zone = zone_from_name(tz).ok_or_else(|| {
        Error::new(
            ErrorKind::InvalidZone,
            format!("unknown timezone {tz:?}"),
            "use `UTC`, `Europe/Vilnius`, or a common alias such as `PT`",
        )
    })?;
    Ok(Context::new(parse_now(now)?, zone))
}

fn input_text(parts: &[String]) -> String {
    if !parts.is_empty() {
        return parts.join(" ");
    }
    let mut buf = String::new();
    let _ = std::io::stdin().read_to_string(&mut buf);
    buf
}

fn main() {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => match error.kind() {
            ClapErrorKind::DisplayHelp | ClapErrorKind::DisplayVersion => {
                let _ = error.print();
                std::process::exit(EXIT_OK);
            }
            _ => {
                let _ = error.print();
                std::process::exit(EXIT_USAGE);
            }
        },
    };

    let code = match cli.command {
        Command::Reset { command } => match command {
            ResetCommand::Extract {
                text,
                now,
                tz,
                human,
                pretty,
            } => {
                let ctx = match context(now.as_deref(), &tz) {
                    Ok(ctx) => ctx,
                    Err(error) => std::process::exit(print_err(&error, pretty)),
                };
                let input = input_text(&text);
                match extract(&input, &ctx) {
                    Some(reset) => {
                        if human {
                            println!(
                                "{} ({}, {}, {}) in {}s — {}",
                                reset.at_rfc3339(),
                                kind_str(reset.kind),
                                reset.zone,
                                confidence_str(reset.confidence),
                                reset.in_seconds,
                                reset.evidence
                            );
                        } else {
                            print_ok(&reset, pretty);
                        }
                        EXIT_OK
                    }
                    None => print_err(
                        &Error::new(
                            ErrorKind::NoMatch,
                            "no reset hint found in the text",
                            "pass terminal text containing `resets …`, `try again at …`, or `in 1h 20m`",
                        ),
                        pretty,
                    ),
                }
            }
            ResetCommand::Parse {
                text,
                now,
                tz,
                human,
                pretty,
            } => {
                let ctx = match context(now.as_deref(), &tz) {
                    Ok(ctx) => ctx,
                    Err(error) => std::process::exit(print_err(&error, pretty)),
                };
                let input = input_text(&text);
                match parse_expr(&input, &ctx) {
                    Ok(reset) => {
                        if human {
                            println!(
                                "{} ({}, {}, {}) in {}s",
                                reset.at_rfc3339(),
                                kind_str(reset.kind),
                                reset.zone,
                                confidence_str(reset.confidence),
                                reset.in_seconds
                            );
                        } else {
                            print_ok(&reset, pretty);
                        }
                        EXIT_OK
                    }
                    Err(error) => print_err(&error, pretty),
                }
            }
        },
    };
    std::process::exit(code);
}
