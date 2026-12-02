# Changelog

All notable changes to `resethint` are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Changed

- Calendar backend moved from `chrono`/`chrono-tz` to `time`/`time-tz`;
  `Reset.at` is now `time::OffsetDateTime`, and `Context` gains
  `from_name`/`from_unix` constructors. MSRV is now 1.88.

## [0.1.0] - 2026-12-01

### Added

- `extract` and `parse_expr` for agent reset hints: clock times, weekdays,
  month dates, ISO/RFC 3339, relative durations, and timezone suffixes.
- Next-occurrence resolution against an explicit `Context { now, zone }`.
- `Confidence`, `Kind`, `evidence`, and `anchor` metadata for auditing and
  corpus tagging.
- ANSI stripping, bounded input, and panic-free handling of arbitrary Unicode.
