# Running rjest in CI

rjest's speed comes from a warm daemon. CI jobs start cold, so the first run
pays the worker start-up cost and later runs in the same job are fast. This page
covers what to expect in CI, how to cache the transform cache between jobs, and
how to keep output machine-readable.

## GitHub Actions

```yaml
name: tests

on:
  push:
  pull_request:

jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: actions/setup-node@v4
        with:
          node-version: 20

      - name: Install dependencies
        run: npm ci

      - name: Cache rjest transform cache
        uses: actions/cache@v4
        with:
          path: ~/.cache/rjest
          key: rjest-${{ runner.os }}-${{ hashFiles('package-lock.json') }}
          restore-keys: rjest-${{ runner.os }}-

      - name: Run tests
        run: npx rjest --json > test-results.json

      - name: Upload results
        if: always()
        uses: actions/upload-artifact@v4
        with:
          name: test-results
          path: test-results.json
```

`rjest --json` writes structured results to stdout, so redirecting or
uploading it keeps the payload separate from progress lines.

## GitLab CI

```yaml
test:
  image: node:20
  cache:
    key: rjest-$CI_COMMIT_REF_SLUG
    paths:
      - .cache/rjest
  variables:
    XDG_CACHE_HOME: $CI_PROJECT_DIR/.cache
  script:
    - npm ci
    - npx rjest --json > test-results.json
  artifacts:
    when: always
    paths:
      - test-results.json
```

The cache directory follows the platform's cache dir (`dirs::cache_dir()`):
`~/.cache/rjest` on Linux, `~/Library/Caches/rjest` on macOS. Pointing
`XDG_CACHE_HOME` at a project-local directory (as above) makes it easy for CI
caches to pick it up.

## Workers

`RJEST_MAX_WORKERS` sets the upper bound on worker processes; the effective
count is the smallest of `--maxWorkers`/config, `RJEST_MAX_WORKERS`, and the
hard cap of 16. On small CI runners set it lower, for example:

```yaml
env:
  RJEST_MAX_WORKERS: "2"
```

## Exit codes

| Code | Meaning |
|------|---------|
| 0 | All tests passed (or no tests found with `--passWithNoTests`) |
| 1 | One or more tests failed, or no tests were found without `--passWithNoTests` |
| Other non-zero | Daemon, config, transform, or worker error |

`--bail` stops scheduling new test files after the first failed suite, which
keeps failing CI jobs short.

## Coverage

The daemon does not collect coverage yet. Use the upstream Jest fallback when a
CI job needs a coverage report:

```bash
npx rjest --coverage --fallback-to-jest
```

## Coming soon

These are tracked as open issues and are not implemented yet:

- `--ci` (fail on new snapshots instead of writing them) — [#114](https://github.com/neul-labs/rjest/issues/114)
- `--shard` (split test files across CI machines) — [#101](https://github.com/neul-labs/rjest/issues/101)
- JUnit / GitHub Actions annotations reporter — [#102](https://github.com/neul-labs/rjest/issues/102)
