# AGENTS.md

Guidance for coding agents (and humans) working on rjest, a Jest-compatible test runner written in Rust. The CLI binary is called `jest`; the daemon is `jestd`.

## Commands

These mirror `.github/workflows/ci.yml`.

```sh
cargo fmt --all --check                                   # format check (fix with: cargo fmt --all)
cargo clippy --all-features --all-targets -- -D warnings  # lint; warnings are errors
cargo doc --no-deps --all-features
cargo test --all-features --workspace --lib --bins        # what CI runs
cargo build --release --all-features                      # produces target/release/jest and target/release/jestd
node --test crates/rjest-runtime/test/*.cjs               # rjest-runtime JavaScript tests
```

Integration tests in `crates/jestd/tests/` are currently all `#[ignore]`d (see the board). Run one file with `cargo test -p jestd --test daemon_startup -- --ignored`.

Compatibility check against upstream Jest (needs Node and a release build): `tests/compatibility.sh`.

## Layout

- `crates/rjest-cli`: the `jest` CLI (`args.rs` flags, `client.rs` nng client, `daemon.rs` daemon lifecycle, `output.rs` rendering, fallback to upstream Jest in `main.rs`)
- `crates/jestd`: the daemon: `server.rs`, test `discovery/`, SWC `transform/`, Node `worker/` pool, `watch/`, `git.rs` (changed files), `config/`
- `crates/rjest-protocol`: request and response types shared by CLI and daemon
- `crates/rjest-runtime`: JavaScript run inside Node workers (`src/worker.js`, `src/load-config.js`); not a Cargo crate
- `crates/rjest-bench`: benchmarks
- `packages/npm`, `packages/pypi`: installer wrappers published by the release workflow
- `docs/`: design notes and `docs/compatibility.md` (flag support matrix); `documentation/`: the user docs site

## Conventions

- rjest is meant to be a drop-in for Jest: flag names (`--runInBand`, `--onlyChanged`, ...), output and exit codes should match Jest. The process exits 1 when any test fails.
- `--json` and `--machine` currently both print the daemon's `RunResponse` (from `rjest-protocol`) as JSON on stdout; see `crates/rjest-cli/src/output.rs`. Keep that output parseable: no log lines on stdout in these modes.
- CLI and daemon communicate over nng using `rjest-protocol` types. Change both sides together.
- When you add or change a flag, update `docs/compatibility.md`.
- Add unit tests next to the code in a `#[cfg(test)] mod tests` block.

## Do not touch

- Benchmark figures and performance claims in `README.md` and `BENCHMARK.md`, unless the change comes with a reproducible benchmark run.
- `.github/workflows/release.yml`, the version and tagging logic in `ci.yml`, version numbers, and `packages/` publishing metadata: releases are handled by the maintainers.
- `LICENSE`.

## Picking work

- Open work is on the roadmap board: https://github.com/orgs/neul-labs/projects/1
- Issues labelled `agent-ready` name the files involved and have "Done when" criteria. Start there.
- Comment on the issue to claim it, keep the PR to one issue, and say in the PR that an agent helped.
- See `CONTRIBUTING.md` for the PR flow.
