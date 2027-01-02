# rjest Benchmarks

Benchmarks comparing rjest against upstream Jest on a TypeScript test suite.

## Test Suite

- **Files**: 3 test files (`utils.test.ts`, `snapshot.test.ts`, `fuzzy.test.ts`)
- **Tests**: 136 individual tests
- **Features**: TypeScript, snapshot testing, mocks, async tests
- **Location**: `tests/fixtures/basic-ts`

## Results Summary

| Metric | rjest | Jest | Improvement |
|--------|-------|------|-------------|
| Cold start | 9,200ms | 14,200ms | 1.5× faster |
| Warm run | 150ms | 14,200ms | **95× faster** |
| Daemon memory | 17MB | — | — |
| Total memory (daemon + workers) | 212MB | 108MB | +96% |

## What the headline figures compare

The summary and detailed figures predate the `benchmarks/run.sh` harness and were
recorded on Linux 6.14.0-37-generic on 2026-01-03. CPU model, Node and Jest versions,
and Jest's transform cache state were not recorded for these figures.

"Warm run" means the rjest CLI with the daemon and workers already running. The
Jest column is a fresh `jest` process per run. No Jest `--watch` re-run was measured:
the ~95× headline compares a warm daemon with a fresh Jest start, not `jest --watch`.
It uses the 150ms summary figure; the detailed warm runs average 100ms.

The current harness ([`benchmarks/run.mjs`](benchmarks/run.mjs)) records Node, Jest
and hyperfine versions, CPU model and logical core count. It times "Jest warm"
(primed transform cache) and "Jest no cache" (`--no-cache`) separately, with one
worker. It has no `jest --watch` comparison yet; adding one and regenerating these
tables from a harness run remain open in [#3](https://github.com/neul-labs/rjest/issues/3).

## Detailed Results

### Timing

```
Cold Start (daemon startup + first test run)
------------------------------------------------
  Run 1: 9220ms
  Run 2: 9530ms
  Run 3: 8597ms
  Run 4: 9167ms
  Run 5: 9409ms
  Average: 9185ms

Warm Run (daemon + workers already hot)
------------------------------------------------
  Run 1: 101ms
  Run 2: 96ms
  Run 3: 124ms
  Run 4: 82ms
  Run 5: 95ms
  Average: 100ms (can vary 80-200ms)

Upstream Jest
------------------------------------------------
  Run 1: 13698ms
  Run 2: 14041ms
  Run 3: 13554ms
  Run 4: 14402ms
  Run 5: 15117ms
  Average: 14162ms
```

### Memory

```
rjest:
  Daemon RSS:        ~17 MB
  Total (+ workers): ~212 MB

Jest:
  Peak RSS:          ~108 MB
```

## Key Takeaways

### Speed

- **95× faster** on warm runs than a fresh Jest run (~150ms vs ~14,200ms)
- Cold starts are now faster than Jest (9.2s vs 14.2s)
- Warm runs complete in **under 200 milliseconds** for 136 tests

### Memory Trade-off

rjest uses more memory (~212MB) than a single Jest run (~108MB) because:
- The daemon process stays resident (~17MB)
- 4 Node worker processes are kept warm (~50MB each)
- Transform caches are held in memory

This trade-off enables the 95× speedup on subsequent runs.

### Memory Management

To reduce memory when not actively testing:
- Workers idle for 60+ seconds are automatically killed
- Run `jest --daemon-stop` to fully shut down
- Transform caches persist on disk, so restarts don't lose compilation work

## Why rjest is Faster

1. **No repeated bootstrap**: Jest reloads Node, parses config, and crawls the filesystem on every run. rjest does this once.

2. **Cached transforms**: TypeScript/JSX compilation results are cached by content hash. Unchanged files never recompile.

3. **Pre-warmed workers**: Node workers stay alive with V8 already JIT-compiled, eliminating process startup latency.

4. **Native SWC**: TypeScript compilation uses Rust-native SWC instead of Node-based Babel (10-100× faster compilation).

5. **Low-latency IPC**: CLI-to-daemon communication uses nng Unix domain sockets instead of spawning processes.

## Running Benchmarks

Use a clean checkout on Linux or macOS with Rust, Node.js 24 and hyperfine 1.21.
The fixture installs replace their local `node_modules` directories.

```bash
cargo build --release --locked
cargo install hyperfine --version 1.21.0 --locked
npm ci --prefix tests/fixtures/basic-ts --ignore-scripts
npm ci --prefix tests/fixtures/large-suite --ignore-scripts

./benchmarks/run.sh basic-ts
./benchmarks/run.sh large-suite
./benchmarks/run.sh monorepo
```

The default fixture is `basic-ts`. Each run writes `<fixture>.json` in the current
directory. Pass a second argument to choose a different output file. To include
Vitest and Bun, put `vitest` and `bun` on PATH. The harness reports missing tools
and skips those baselines. The **Fixture benchmarks** workflow runs only on manual
dispatch and uploads the three JSON files with both optional runners enabled.

Before timing, every mode must pass the same positive number of tests. Jest uses
SWC for `basic-ts`, Babel for `large-suite` and both package configs for `monorepo`
with the Jest binary from `basic-ts`. Each runner uses the same test sources in
temporary directories. For `basic-ts`, Jest and Bun use the checked-in Jest
snapshots without the extra rjest keys. Vitest uses those same expected values
with its own key separator and exposes `vi` as `jest` for mock calls.

Hyperfine runs one warmup and five samples per command. The cold command stops
the private rjest daemon before each sample, outside the timed interval. This
measures daemon startup with persistent transforms still available. The warm
command reuses that daemon. Jest runs with a primed transform cache and again
with `--no-cache`. The harness limits rjest, Jest and Vitest to one test worker
and runs `bun test` with its defaults.

Each file contains hyperfine results, test count, tool versions, CPU model and
logical core count. On Linux, `rssKiB.daemon` and `rssKiB.total` record resident
memory for the daemon alone and with its workers after the warm test-count
check. If unavailable, `rssKiB` is `null`. Hyperfine records per-command peak
memory separately in `memory_usage_byte`. The figures above predate this harness.

## Environment

- **Platform**: Linux 6.14.0-37-generic
- **Date**: 2026-01-03
- **Build**: Release (optimized)
- **Tests**: 136 (3 test files)
