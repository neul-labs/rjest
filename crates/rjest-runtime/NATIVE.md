# Native transform worker

Set `RJEST_NATIVE_WORKER=1` before starting a fresh daemon to select
`src/native-worker.cjs`. Keep all the runtime scripts together, including
`load-config.js` and `coverage.cjs`. Run the CLI from a Node project with Jest 30 installed.
The experimental worker runs Node tests and uses the project's standalone
assertions, snapshots, mocks, fake timers and table formatting.

The daemon compiles tests and local JavaScript and TypeScript imports with SWC. A worker sends a
transform request over its existing pipes when a synchronous import first
needs code. The daemon checks the file contents and transform version before
reusing a result in memory or on disk. A worker can reuse compiled functions
when the bytes are identical. It creates a new local module graph for each
suite and keeps third-party packages in Node's module cache.

The worker applies `moduleNameMapper` rules in declaration order. It supports
capture groups, `<rootDir>` paths and arrays of fallback targets. Imports,
`require.resolve` and mocks share the resolved module identity. Built-ins
that require the `node:` prefix retain it.

For local assets such as Markdown, the first matching `transform` rule can
provide a synchronous CommonJS transformer. The worker accepts a module name
or a `[name, options]` pair and calls `createTransformer` when provided.
Its `process` method must return JavaScript as a string or a `{ code }`
object. The worker keeps asset exports within one suite and reprocesses
assets in the next suite because transformer options or other inputs can change.

Use `--runTestsByPath` for explicit paths. Each path must be a test under a
configured root. Patterns and full runs use the discovery cache. Repeat
`--testPathIgnorePatterns=REGEX` to exclude matching paths for a single run.
`RJEST_SOCKET` and `RJEST_CACHE_DIR` can isolate a separate daemon and its
transforms. Set the same socket for the CLI and the daemon.

## Configuration and watch mode

Pass `--config path/to/tests.cjs` to select a configuration. Relative paths
inside a config start in its directory. The loader accepts JSON, the Jest
field in a package manifest, and modules that Node can import, including
async configuration factories. A missing or invalid explicit file fails
the command. Cached entries track the selected file and local CommonJS
dependencies. Restart the daemon after changing transitive ESM configuration
dependencies.

`--watch` narrows edits to selected test files when possible. A source
change reruns the selection so a dependency in another directory is covered.
`--watchAll` keeps the entire selection. Both modes refresh configuration
and discovery on edits and retain path filters. Use Ctrl+C to exit.

## Running in CI

Build the CLI and daemon together from the same commit, with the runtime
directory available. On a POSIX runner with the release build on disk,
set `RJEST_BIN_DIR` to its absolute directory and run from the project root.

```sh
set -eu
pnpm install --frozen-lockfile
export RJEST_NATIVE_WORKER=1 RJEST_FALLBACK=0
job_dir=$(mktemp -d)
export RJEST_SOCKET="$job_dir/runner.sock" RJEST_CACHE_DIR="$job_dir/cache"
runner="$RJEST_BIN_DIR/jest"
trap '"$runner" --daemon-stop' EXIT
"$runner" --ci --config ./jest.config.js --maxWorkers=3 --coverage
```

Use a unique socket and cache for each concurrent job. The daemon inherits
its environment when it starts. On Windows choose a unique named pipe for
`RJEST_SOCKET`. The worker defaults to a maximum of four processes and
respects `--runInBand` and lower `--maxWorkers` limits.

`--shard=1/3` selects one of three balanced partitions after path filtering.
Use the same build and selection for every partition. Assignment uses a hash
of the project-relative path and may differ from Jest. Run coverage separately
from shards when enforcing a whole-project threshold. Each invocation writes
its own reports and checks only its own coverage. Use one project per
invocation for sharding or coverage.

## Coverage

`--coverage` or `collectCoverage` enables Istanbul instrumentation of local
source before SWC compilation. The reporting process merges workers and
honors `collectCoverageFrom`, `coveragePathIgnorePatterns`, `coverageDirectory`,
`coverageReporters` and `coverageThreshold`. It includes unimported files
selected by the globs without executing them. Missed thresholds or report
errors fail the command. With `--json`, stdout carries the run response
and stderr carries the human-readable report. The optional `coverage_report`
field contains the same report. Counts may differ from Jest's Babel or V8
providers, especially with generated code and TypeScript decorators.

## Current limits

- SWC uses legacy TypeScript decorators, emitted metadata, CommonJS and
  automatic JSX. It does not type-check. Custom JavaScript and TypeScript
  compilers, asynchronous asset transformers and the full Jest transformer
  context are outside this mode.
- The worker shares Node's global environment. It restores installed test
  globals and mocks. Packages and arbitrary application globals can retain
  state. Fake timers leave host microtasks running for Node streams.
- Module mocks support explicit factories and generated mocks for individual
  imports. Custom environments, global automocking, custom coverage providers
  and resolver plugins are outside this mode.

## Checks

From the repository root, run `cargo test --workspace --locked --lib --bins`.
From a project with Jest installed, run the following with the checkout path
adjusted to your machine.

```sh
cargo build --manifest-path ../rjest/Cargo.toml --release --locked -p rjest-cli -p jestd
pnpm exec node --test ../rjest/tests/native-cli.cjs ../rjest/tests/assertions.cjs ../rjest/tests/suite.cjs ../rjest/tests/native-worker.cjs
```
