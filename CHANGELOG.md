# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- `jest.setTimeout()` is now supported.
- Failures now include the file and line of the failing assertion.
- Added the remaining call and return matchers for mocks to the built-in `expect`.
- `--passWithNoTests`; without it, a run that finds no tests exits with code 1, as in Jest ([#18](https://github.com/neul-labs/rjest/pull/18)).

### Changed
- The docs site now marks options and APIs that rjest does not implement yet.
- Colour output now follows TTY detection, `NO_COLOR` and `--colors`/`--no-colors`.
- Changed and related test selection follows local imports ([#29](https://github.com/neul-labs/rjest/pull/29)).
- Daemon runs warn that `--coverage` is not supported instead of ignoring it silently ([#37](https://github.com/neul-labs/rjest/pull/37)).

### Fixed
- Errors in `setupFiles` or `setupFilesAfterEnv` now fail the test file and identify the setup script.
- `toMatchInlineSnapshot()` with no recorded snapshot now fails with an explanation instead of passing.
- `--bail` and the config's `bail` are honoured by the daemon ([#27](https://github.com/neul-labs/rjest/pull/27)).
- Configs that use `[transformer, options]` entries in `transform`, as ts-jest recommends, now load.
- Snapshot values containing escaped backticks are read correctly ([#31](https://github.com/neul-labs/rjest/pull/31)).
- Edited TypeScript modules are transformed again in warm workers instead of returning the stale transform when their first 24 bytes are unchanged.
- The standalone `toThrow` matcher checks regexes created in the test VM ([#36](https://github.com/neul-labs/rjest/pull/36)).
- The fallback `toEqual`, `toContainEqual` and `toHaveBeenCalledWith` now perform a real deep equality check instead of comparing `JSON.stringify` output.
- `jest --help` points to the real project URL ([#12](https://github.com/neul-labs/rjest/pull/12)).
- `RJEST_FALLBACK=0`, `RJEST_FALLBACK=false` and an empty value no longer force fallback to upstream Jest; only `1`, `true` and `yes` do.

### Documentation
- Aligned performance figures with `BENCHMARK.md` and clarified the warm daemon versus fresh Jest comparison and benchmark methodology ([#3](https://github.com/neul-labs/rjest/issues/3)).

## [0.1.3] - 2026-05-15

### Added
- crates.io Trusted Publishing via OIDC (`rust-lang/crates-io-auth-action`).
- `rjest-install` binary alias for `npx rjest-install` compatibility.

### Changed
- Renamed GitHub Actions workflow from `publish.yml` to `release.yml` to match crates.io Trusted Publishing configuration requirements.
- npm `install.js` now correctly resolves release asset names (`macos-arm64`, `linux-aarch64`, `windows-x86_64`) and checksum lookups.
- `cargo publish` workflow now publishes `rjest-protocol` first, then `jestd`, then `rjest-cli` with 60-second index propagation delays.

### Fixed
- Fixed `rjest-bench/Cargo.toml` path dependency to use workspace reference (resolves `cargo publish` dry-run failure).
- Fixed npm artifact download in release workflow (removed `merge-multiple: true` which flattened directory structure).
- Fixed npm `package.json` `bin` entries to include `rjest-install` for npx resolution.
- Fixed CI cross-compilation for `aarch64-unknown-linux-gnu` by switching from `cross` git install to stable crate.
- Fixed publish workflow `RUSTFLAGS` scope (moved from global env to per-build-step env to avoid breaking `cargo install cross`).

## [0.1.2] - 2026-05-15

### Added
- GitHub release with prebuilt binaries for Linux x86_64/aarch64, macOS x86_64/arm64, and Windows x86_64.
- Homebrew formula generation in release pipeline.

### Changed
- Bumped workspace and package versions to 0.1.2.

### Fixed
- Fixed clippy `collapsible_match` and `needless_return` warnings on Rust 1.95.0.
- Fixed CI build matrix to use `cross` for `aarch64-unknown-linux-gnu` cross-compilation.
- Fixed server-side `needless_return` in `crates/jestd/src/server.rs`.

## [0.1.1] - 2026-05-09

### Added
- Explicit state machines for worker lifecycle, daemon lifecycle, watch sessions, and CLI daemon management.
- Committed PyPI package (`packages/pypi`) for `pip install rjest-install`.
- `CHANGELOG.md` to track releases.
- PyPI publishing via OIDC Trusted Publishing in GitHub Actions.

### Changed
- Updated npm package (`packages/npm`) to `rjest-install` v0.1.1 with correct repository URLs and missing dependencies.
- Updated documentation site with correct repository URLs and expanded installation instructions.
- Homebrew tap README now lists `rjest` as an available formula.

### Fixed
- Fixed worker health checks to correctly report `busy` state instead of hardcoding `false`.
- Fixed watch session race condition where a session could be removed between lock drops.
- Fixed CI/CD pipeline: resolved `cargo fmt` failures, `cargo clippy` warnings, `cargo doc` warnings, and broken integration tests.
- Fixed `.cargo/config.toml` osxcross linkers that broke native macOS builds.
- Fixed CI auto-tagging logic to correctly compare version strings.
- Fixed `build-matrix` artifact upload to include both `jest` and `jestd` binaries.
- Fixed `crates/rjest-bench/Cargo.toml` to use workspace version.

## [0.1.0] - 2025-03-15

### Added
- Initial release of `rjest`, a Rust-based drop-in replacement for Jest.
- Daemon-based architecture with persistent SWC transform caching via `sled`.
- Worker pool for parallel test execution using Node.js child processes.
- CLI shim compatible with common Jest flags (`--watch`, `--coverage`, `--runInBand`, etc.).
- Multi-platform support: Linux (x86_64, aarch64), macOS (x86_64, arm64), Windows (x86_64).

[Unreleased]: https://github.com/neul-labs/rjest/compare/v0.1.3...HEAD
[0.1.3]: https://github.com/neul-labs/rjest/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/neul-labs/rjest/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/neul-labs/rjest/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/neul-labs/rjest/releases/tag/v0.1.0
