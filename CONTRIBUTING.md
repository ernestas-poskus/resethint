# Contributing to `resethint`

Contributions are welcome — especially new real-world agent reset banners and
edge-case test vectors.

## Development setup

Requires Rust **1.88** or newer (matching `rust-version` in `Cargo.toml`).

```sh
cargo fmt --all --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features
```

## Adding a new vector

1. Add the verbatim agent output (or minimal anonymized snippet) to
   `tests/vectors.rs` with an explicit `Context`.
2. If grammar changes are needed, keep parsers in `src/parse.rs` bounded,
   backtracking-clean, and free of regexes or ambient clock reads.
3. Update `CHANGELOG.md` under `[Unreleased]` for user-visible additions.

## Licensing

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in `resethint` is dual-licensed under **MIT OR Apache-2.0**,
without any additional terms or conditions.
