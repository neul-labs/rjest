# rjest-install

[![PyPI version](https://img.shields.io/pypi/v/rjest-install.svg)](https://pypi.org/project/rjest-install/)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)
[![CI](https://github.com/neul-labs/rjest/actions/workflows/ci.yml/badge.svg)](https://github.com/neul-labs/rjest/actions/workflows/ci.yml)

> **A blazing-fast, drop-in replacement for Jest.** Install via pip and re-run your tests in ~150 ms with the daemon warm, versus ~14 s for a fresh Jest run on the same suite ([benchmark](https://github.com/neul-labs/rjest/blob/main/BENCHMARK.md)).

**[Website](https://rjest.neullabs.com)** · **[Documentation](https://docs.neullabs.com/rjest)** · **[GitHub](https://github.com/neul-labs/rjest)**

`rjest-install` is the official PyPI distribution of **rjest**, a Rust-based test runner that keeps a background daemon (`jestd`) alive across invocations. It reads your existing `jest.config.*` files with zero configuration changes and supports the same CLI flags you already use (`--watch`, `--coverage`, `--runInBand`, `--testNamePattern`, `--json`, `--machine`).

## Why rjest?

- **~95x faster warm runs than a fresh Jest run** — ~150 ms vs ~14 s on a 136-test TypeScript suite
- **Zero config** — reads `jest.config.js`, `jest.config.ts`, or `package.json` Jest settings automatically
- **Drop-in replacement** — same CLI flags, test syntax, matchers, and snapshot format
- **Built for AI agents** — structured JSON and `--machine` output for fast feedback loops
- **Persistent caching** — SWC transforms cached on disk via `sled`; survive restarts

## Installation

```bash
pip install rjest-install
```

Requires Python 3.8+ and a Rust binary (downloaded automatically on first run, or install via cargo / Homebrew).

## Quick Start

```bash
# Run all tests (daemon starts automatically)
jest

# Watch mode
jest --watch

# Coverage
jest --coverage

# Filter by test name
jest --testNamePattern="add"

# Structured JSON output for CI / AI agents
jest --json
jest --machine
```

## How It Works

1. **Daemon (`jestd`)** — a Rust process that runs in the background, parsing Jest config once, building a dependency graph, and pre-warming Node.js workers.
2. **SWC Transforms** — TypeScript/JSX is compiled natively in Rust and cached by content hash (blake3). No Babel or `ts-jest` needed.
3. **Worker Pool** — persistent Node.js processes execute tests in a VM context, avoiding repeated V8 cold-start overhead.
4. **CLI Shim** — forwards commands to the daemon over low-latency IPC (`nng`), then renders Jest-style output.

## Architecture

```
┌─────────────┐     IPC (nng)      ┌──────────────┐
│   jest CLI  │  ◄──────────────►  │    jestd     │
│  (rjest)    │                    │   (Rust)     │
└─────────────┘                    └──────┬───────┘
                                        │
                     ┌──────────────────┼──────────────────┐
                     │                  │                  │
                ┌────▼────┐      ┌────▼────┐      ┌────▼────┐
                │ Worker 1│      │ Worker 2│      │ Worker N│
                │ (Node)  │      │ (Node)  │      │ (Node)  │
                └─────────┘      └─────────┘      └─────────┘
```

## Daemon Management

```bash
# Check if the daemon is running
jest --daemon-status

# Stop the daemon (caches persist on disk)
jest --daemon-stop

# Force a cold restart
jest --daemon-restart
```

## Compatibility

- **Python**: 3.8+
- **Node.js**: 16+ (for running tests)
- **Platforms**: macOS (Intel & Apple Silicon), Linux (x86_64 & aarch64), Windows (x86_64)
- **Config files**: `jest.config.js`, `jest.config.ts`, `jest.config.mjs`, `package.json`
- **Matchers**: `toBe`, `toEqual`, `toThrow`, `toHaveBeenCalled`, `resolves`, `rejects`, etc.
- **Features**: snapshots, fake timers, `jest.fn()`, `jest.mock()`, coverage (Istanbul), watch mode

See the [compatibility matrix](https://github.com/neul-labs/rjest/blob/main/docs/compatibility.md) for full details.

## Performance

| Metric | rjest | Jest | Speedup |
| --- | --- | --- | --- |
| Cold start | 9.2s | 14.2s | 1.5x |
| Warm run (daemon running) | **~150ms** | 14.2s | **~95x** |

Measured on a 136-test TypeScript suite ([BENCHMARK.md](https://github.com/neul-labs/rjest/blob/main/BENCHMARK.md)). Jest timings are fresh `jest` runs, not `--watch` re-runs; a like-for-like comparison is tracked in [#3](https://github.com/neul-labs/rjest/issues/3).

## AI Agent Usage

```bash
# Fast, structured output for automated workflows
jest --onlyChanged --machine

# Filter by test name pattern
jest --testNamePattern="authentication" --json
```

## Other Installation Methods

- **npm**: `npm install -D rjest-install`
- **Homebrew**: `brew tap neul-labs/tap && brew install rjest`
- **Cargo**: `cargo install rjest-cli jestd`

## Documentation

- [Full Documentation](https://docs.neullabs.com/rjest)
- [Architecture](https://github.com/neul-labs/rjest/blob/main/docs/architecture.md)
- [Compatibility](https://github.com/neul-labs/rjest/blob/main/docs/compatibility.md)
- [Performance](https://github.com/neul-labs/rjest/blob/main/docs/performance.md)
- [Changelog](https://github.com/neul-labs/rjest/blob/main/CHANGELOG.md)

## Contributing

Contributions are welcome! Please open an issue or PR on the [main repository](https://github.com/neul-labs/rjest).

## Part of the Neul Labs toolchain

Explore the rest of the Neul Labs developer tools:

| Project | Description |
| --- | --- |
| [rpytest](https://github.com/neul-labs/rpytest) | Run your pytest suite faster. Change nothing. |
| [rninja](https://github.com/neul-labs/rninja) | Drop-in Ninja replacement with built-in caching. |
| [gity](https://github.com/neul-labs/gity) | Make large Git repositories feel instant. |
| [stkd](https://github.com/neul-labs/stkd) | Stacked diffs for GitHub and GitLab. |
| [grite](https://github.com/neul-labs/grite) | The issue tracker that lives in your repo. Built for AI agents. |

Learn more at [neullabs.com](https://www.neullabs.com).

## License

MIT
