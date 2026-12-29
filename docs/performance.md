# Performance Guide

This guide captures realistic expectations for how much faster `rjest` can be compared to traditional Jest workflows. The daemon uses native SWC transforms, persistent caching, and a pool of pre-warmed Node workers to minimize latency.

## Benchmark results

Measured on the `tests/fixtures/basic-ts` suite with 3 test files containing 136 tests total (TypeScript with snapshot tests):

| Metric | rjest | Jest | Speedup |
| --- | --- | --- | --- |
| Cold start | 9.2s | 14.2s | 1.5× |
| Warm run | **~150ms** | 14.2s | **~95×** |
| Memory (daemon + workers) | 212MB | 108MB peak | — |

The warm run speedup is the key advantage: once the daemon and workers are warmed up, the summary reports **~150 milliseconds**, while the detailed runs average **~100 milliseconds**. The ~95× headline uses the summary figure. The Jest baseline is a fresh `jest` process per run, not a `--watch` re-run.

See [BENCHMARK.md](../BENCHMARK.md) for detailed benchmark methodology and raw results.

## Cold vs. warm runs

- **Cold daemon run:** First invocation after starting the daemon must spawn workers, warm up their V8 runtimes, parse config, discover tests, and compile everything. Cold starts were 1.5× faster than Jest on this suite (9.2s vs 14.2s).
- **Warm daemon run:** Once caches are populated and workers are hot, subsequent runs only recompile files whose content hash changed. Workers stay alive with V8 already JIT-compiled, yielding **~95× speedups** versus a fresh Jest run (~150ms vs 14.2s in the summary).

## Scenario estimates

These are qualitative estimates, not backed by a benchmark; timings and speedups have not been measured for these scenarios.

| Scenario | Jest today | `rjest` warm |
| --- | --- | --- |
| **Iterating on a single test file** | Rebootstrap, retransform | Only changed files recompiled |
| **Large suite, most files unchanged** | Full suite each time | Parallel execution, cached transforms |

These estimates assume TypeScript/React applications where transform cost and Jest bootstrap dominate run time. The speedup is most dramatic for small-to-medium test suites where Jest's startup overhead is the bottleneck.

## Why repeated runs get faster

1. **No repeated bootstrap:** Loading Jest, parsing config, and crawling the filesystem happens once. Later runs simply reuse the in-memory graph.
2. **Cached transforms:** SWC outputs are keyed by content hash, so editing one module re-emits just that module and its dependents.
3. **Persistent workers:** Node workers remain live, keeping fake timers, expect libraries, and module state ready, which eliminates process launch latency.
4. **Targeted execution:** The daemon can run “tests affected by these files” or “last failures only,” letting agents avoid rerunning entire suites unnecessarily.
5. **Purpose-built tooling:** `async-nng` keeps CLI↔daemon messaging latency low, `sled` makes cache lookups and writes effectively instant even across restarts, and `ryv` coordinates asynchronous tasks so transform, watch, and scheduling work never block one another.

## Optimizations implemented

### Native SWC transforms
TypeScript and JSX are compiled using Rust-native SWC instead of Node-based Babel or ts-jest. This provides:
- Faster compilation (10-100× faster than Babel)
- No Node process spawning for transforms
- Parallelized compilation using rayon

### Two-tier transform cache
Transform results are cached at two levels:
1. **In-memory LRU cache** (1000 entries) for hot files
2. **On-disk sled database** for persistence across daemon restarts

Cache keys are content hashes (blake3), so unchanged files never recompile.

### Worker pool management
Workers are persistent Node processes that stay alive across test runs:
- **Pre-warming**: Workers receive a warmup request on startup to pre-initialize V8, load core modules, and JIT-compile common code paths
- **Dynamic scaling**: Limited to 4 workers maximum to balance parallelism vs. memory
- **Idle timeout**: Workers unused for 60 seconds are killed to free memory
- **Automatic recycling**: Workers are respawned after 1000 tests to prevent memory bloat

### Low-latency IPC
CLI-to-daemon communication uses nng (nanomsg-next-gen) sockets:
- Unix domain sockets for minimal latency
- Binary-efficient message passing
- Request-reply pattern with JSON payloads

### Parallel test execution
Test files run in parallel across the worker pool:
- Work-stealing job queue distributes tests to available workers
- Arc-wrapped shared state avoids unnecessary cloning
- Results collected in original order for consistent output

## Memory management

The daemon trades memory for speed. Memory usage reported in [BENCHMARK.md](../BENCHMARK.md):
- **Daemon process**: ~17MB (Rust binary + caches)
- **Per worker**: ~50MB (Node + Jest runtime)
- **Total with 4 workers**: ~212MB

To reduce memory usage:
- Stop the daemon when not actively testing: `jest --daemon-stop`
- Idle workers are automatically cleaned up after 60 seconds of inactivity
- Transform caches persist on disk, so restarting the daemon doesn't lose compilation work

## Guidance for users and agents

- Expect the **first** run to feel similar to a fresh Jest execution; measure gains on the second and third runs.
- Favor targeted commands (`jest path/to/test`, `--onlyChanged`, "tests affected by edited files") to exploit the dependency graph.
- Use machine-readable output (`--json` or `--machine`) when integrating with AI agents so they can quickly respond to per-test results without parsing human-oriented logs.
- Keep the daemon alive during active development or automated refactors; shutting it down discards caches and forfeits the speed advantage.

## Running benchmarks

Follow the [fixture setup](../BENCHMARK.md#running-benchmarks) before running the harness.

```bash
./benchmarks/run.sh basic-ts
```

The harness checks test counts before timing cold and warm rjest, Jest with
and without its transform cache, and any available Vitest and Bun baselines.
The resulting `basic-ts.json` contains hyperfine samples and machine details.
Linux results also report the warm daemon's RSS and the total with its workers.
