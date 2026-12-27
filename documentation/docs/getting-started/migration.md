# Migration from Jest

rjest is designed as a drop-in replacement for Jest. Most projects can migrate with minimal changes.

## Compatibility

### Fully Supported

- All standard matchers (`toBe`, `toEqual`, `toContain`, etc.)
- Mock functions (`jest.fn()`, `jest.spyOn()`)
- Snapshot testing
- Async testing (Promises, async/await)
- `describe`, `test`, `it` blocks
- `beforeAll`, `afterAll`, `beforeEach`, `afterEach` hooks
- `--testNamePattern` / `-t` filtering
- JSON output (`--json`)
- TypeScript and JSX out of the box

### Partially Supported

| Feature | Status | Notes |
|---------|--------|-------|
| `jest.mock()` | Basic | Module mocking works; factory functions supported |
| Fake timers | Basic | `useFakeTimers()`, `advanceTimersByTime()`, `runAllTimers()` |
| Coverage (`--coverage`) | Planned | CLI flag accepted; instrumentation is roadmap status "Planned" in [`docs/compatibility.md`][compat] |
| Watch mode | Basic | File watching and incremental re-runs work; interactive Jest watch UI commands are not implemented |
| `--watchAll` | Planned | Currently behaves like `--watch` |
| `--onlyChanged` / `--findRelatedTests` | Planned | CLI flags accepted; full dependency-graph resolution is roadmap status "Planned" |

[compat]: https://github.com/neul-labs/rjest/blob/main/docs/compatibility.md

### Not Yet Supported

- Interactive watch-mode keyboard commands
- Custom reporters (only the default reporter is wired up)
- `jest.requireActual()` / `jest.isolateModules()`
- `testEnvironment` values other than `node` (jsdom is roadmap status "Partial")
- `globalSetup` / `globalTeardown`
- Multi-project `projects` arrays (roadmap status "Planned")
- `automock` / `createMockFromModule` (use `--fallback-to-jest` for these)

## Migration Steps

### Step 1: Install rjest

The recommended path for Node.js projects is npm:

```bash
npm install -D rjest-install
```

Or build from source:

```bash
git clone https://github.com/neul-labs/rjest.git
cd rjest
cargo build --release

# Add to PATH
export PATH="$PATH:$(pwd)/target/release"
```

See [Installation](installation.md) for all supported channels (npm,
Homebrew, Cargo, PyPI).

### Step 2: Verify Configuration

rjest reads your existing `jest.config.js`:

```javascript title="jest.config.js"
module.exports = {
  // These options are supported
  testMatch: ['**/*.test.ts', '**/*.test.tsx'],
  moduleFileExtensions: ['ts', 'tsx', 'js', 'jsx', 'json'],
  testPathIgnorePatterns: ['/node_modules/'],

  // These can be removed (built-in to rjest)
  // transform: { ... },  // Not needed - native SWC
  // preset: 'ts-jest',   // Not needed
};
```

### Step 3: Remove Transform Configuration

rjest has built-in TypeScript/JSX support via SWC. Remove these:

```javascript title="jest.config.js"
module.exports = {
  // REMOVE these - not needed with rjest
  // transform: {
  //   '^.+\\.tsx?$': 'ts-jest',
  // },
  // preset: 'ts-jest',
  // globals: {
  //   'ts-jest': { ... }
  // },
};
```

### Step 4: Run Tests

```bash
# Run all tests
jest

# If you see issues, try with verbose output
jest --verbose
```

## Coming from ts-jest

ts-jest type-checks files and reads `tsconfig.json` including `paths`. rjest
parses `.ts`, `.tsx`, `.mts` and `.cts` with SWC and strips types without
type-checking (types are parsed and stripped by `strip` in
`crates/jestd/src/transform/mod.rs`); `preset: 'ts-jest'` is not read and
`transform` for TypeScript/TSX is not needed. `tsconfig.json` `paths` also are
not applied: map them with `moduleNameMapper` instead.

Before:

```javascript title="jest.config.js (ts-jest)"
module.exports = {
  preset: 'ts-jest',
  testEnvironment: 'node',
  transform: { '^.+\.tsx?$': 'ts-jest' },
  globals: { 'ts-jest': { tsconfig: 'tsconfig.test.json' } },
};
```

After:

```javascript title="jest.config.js (rjest)"
module.exports = {
  testEnvironment: 'node',
  moduleNameMapper: {
    '^@/(.*)$': '<rootDir>/src/$1',
  },
};
```

What changes:

- Type errors no longer fail the run; run `tsc --noEmit` separately if you need
  type-checking.
- `isolatedModules` is effectively always on (each file is transformed alone by
  SWC).
- `tsconfig.json` `paths` need matching `moduleNameMapper` entries;
  `jsxImportSource`/custom JSX factories beyond the parsed JSX syntax are not
  applied.
- Decorators are parsed (`decorators: true` in `syntax_for`), but
  `emitDecoratorMetadata` is not emitted.

## Coming from babel-jest

rjest transforms `.ts`, `.tsx`, `.jsx`, `.mts` and `.cts` with SWC and leaves
plain `.js` untouched (`transform_with_native_swc` returns the source as-is).
Babel plugins, presets and `babel.config.js` are not applied. If your project
depends on a Babel plugin, keep those files on Jest with
`--fallback-to-jest` or map the fixture to Jest.

Before:

```javascript title="jest.config.js (babel-jest)"
module.exports = {
  transform: { '^.+\.[jt]sx?$': 'babel-jest' },
};
```

After:

```javascript title="jest.config.js (rjest)"
module.exports = {
  // JSX/TS transforms are built in; remove babel-jest.
};
```

What changes:

- Babel plugins (decorator metadata, macros, `styled-components`, custom
  presets) are not applied; only SWC's TypeScript/JSX transform runs.
- `.js` files are not transformed, so experimental syntax in plain `.js`
  (decorators, etc.) must move to `.ts`/`.jsx` or stay on Jest.
- Use `npx rjest --fallback-to-jest` for a suite that still needs Babel.

## Common Migration Issues

### Issue: "Cannot use import statement outside a module"

This error means rjest isn't transforming your TypeScript files.

**Solution**: Ensure the daemon is running with the latest code:

```bash
jest --daemon-stop
jest
```

### Issue: Tests Pass in Jest but Fail in rjest

Check if you're using unsupported features:

```typescript
// These may not work yet
jest.requireActual('./module');
jest.isolateModules(() => { ... });
```

### Issue: Mock Not Working

Ensure you're using supported mock patterns:

```typescript
// Supported
const mockFn = jest.fn();
const mockFn = jest.fn().mockReturnValue(42);
const mockFn = jest.fn().mockResolvedValue('data');

// Supported
jest.spyOn(object, 'method');

// Basic support
jest.mock('./module');
```

### Issue: Snapshot Mismatch

Snapshot format is compatible, but if you see mismatches:

```bash
# Update snapshots
jest -u
```

## Running Both Jest and rjest

During migration, you can run both:

```json title="package.json"
{
  "scripts": {
    "test": "jest",
    "test:fast": "rjest"
  }
}
```

## Performance Comparison

After migration, you should see significant speedups:

| Scenario | Jest | rjest | Speedup |
|----------|------|-------|---------|
| Cold start | ~14s | ~9s | 1.5x |
| Warm run | ~14s | ~100ms | **95x** |

## Getting Help

If you encounter issues:

1. Check [Troubleshooting](../advanced/troubleshooting.md)
2. Run with `RUST_LOG=debug jest` for verbose output
3. File an issue on GitHub
