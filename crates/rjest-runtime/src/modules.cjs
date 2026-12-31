'use strict';
const { readFileSync, readdirSync, statSync } = require('node:fs');
const path = require('node:path');
const { createRequire, isBuiltin } = require('node:module');
const vm = require('node:vm');

// Jest exposes Node's DOMException across a realm boundary. Preserve that
// instanceof distinction without changing Node's own Error prototype or
// splitting built-in and package errors across separate VM contexts.
const testError = function Error(...args) {
  return Reflect.construct(globalThis.Error, args, new.target ?? Error);
};
Object.setPrototypeOf(testError, Error);
Object.setPrototypeOf(testError.prototype, Error.prototype);
Object.defineProperty(testError, Symbol.hasInstance, {
  value(value) {
    if (this !== testError) return Function.prototype[Symbol.hasInstance].call(this, value);
    return value instanceof Error && !(value instanceof DOMException);
  },
});

// Keep compiled functions, never module exports. Every test file gets its own
// module graph. Compare the actual bytes so same-size edits with identical
// timestamps are visible immediately, even on coarse filesystems.
const compiled = new Map();
const maxCompiledModules = 2048;
function compile(file, entry, code, transform) {
  const contents = file === entry ? Buffer.from(code) : readFileSync(file);
  const cached = compiled.get(file);
  compiled.delete(file);
  if (cached && cached.contents.equals(contents)) {
    compiled.set(file, cached);
    return cached.fn;
  }
  const source = file === entry ? code : transform(file);
  const fn = compileSource(source, file);
  if (compiled.size >= maxCompiledModules) compiled.delete(compiled.keys().next().value);
  compiled.set(file, { contents, fn });
  return fn;
}

function compileSource(source, file) {
  return vm.compileFunction(
    source,
    ['exports', 'require', 'module', '__filename', '__dirname', 'jest', 'Error'],
    { filename: file },
  );
}

// pnpm keeps Jest's internal dependencies private to each package. Walk
// dependency edges using resolution only, without loading a second runner.
function dependencies(root) {
  const project = createRequire(path.join(root, 'package.json'));
  const parents = {
    '@jest/core': 'jest',
    '@jest/reporters': '@jest/core',
    'jest-util': '@jest/reporters',
    'istanbul-lib-instrument': '@jest/reporters',
    'istanbul-lib-coverage': '@jest/reporters',
    'istanbul-lib-report': '@jest/reporters',
    'istanbul-reports': '@jest/reporters',
    'jest-runtime': '@jest/core',
    'jest-config': '@jest/core',
    'jest-circus': 'jest-config',
    '@jest/expect': 'jest-circus',
    expect: '@jest/expect',
    'jest-each': 'jest-circus',
    'jest-snapshot': 'jest-runtime',
    'jest-mock': 'jest-runtime',
    '@jest/fake-timers': 'jest-runtime',
  };
  const locations = new Map();
  function resolve(name) {
    if (!locations.has(name)) {
      let filename;
      try {
        filename = project.resolve(name);
      } catch (err) {
        if (!Object.hasOwn(parents, name)) throw err;
        filename = createRequire(resolve(parents[name])).resolve(name);
      }
      locations.set(name, filename);
    }
    return locations.get(name);
  }
  return (name) => project(resolve(name));
}

function resolveFile(req, id, parent, directories) {
  if (isBuiltin(id)) {
    // Some built-ins exist only with the node: prefix.
    const bare = id.replace(/^node:/, '');
    return isBuiltin(bare) ? bare : id;
  }
  // Node's CommonJS resolver throws for extensionless TS imports. Read each
  // directory once per suite instead of allocating an error for every edge.
  if (id.startsWith('.') || path.isAbsolute(id)) {
    const base = path.resolve(path.dirname(parent), id);
    const dir = path.dirname(base);
    if (!directories.has(dir)) {
      try {
        directories.set(
          dir,
          new Set(
            readdirSync(dir, { withFileTypes: true })
              .filter((item) => item.isFile())
              .map((item) => item.name),
          ),
        );
      } catch {
        directories.set(dir, new Set());
      }
    }
    const names = directories.get(dir);
    const name = path.basename(base);
    if (
      !names.has(name) &&
      !names.has(name + '.js') &&
      !names.has(name + '.json') &&
      !names.has(name + '.node')
    ) {
      for (const ext of ['.ts', '.tsx', '.jsx']) if (names.has(name + ext)) return base + ext;
    }
  }
  try {
    return req.resolve(id);
  } catch (error) {
    if (error.code !== 'MODULE_NOT_FOUND' || !(id.startsWith('.') || path.isAbsolute(id)))
      throw error;
    const base = path.resolve(path.dirname(parent), id);
    for (const suffix of ['.ts', '.tsx', '.jsx', '/index.ts', '/index.tsx', '/index.jsx']) {
      if (statSync(base + suffix, { throwIfNoEntry: false })?.isFile())
        return path.normalize(base + suffix);
    }
    throw error;
  }
}

function rules(entries) {
  return Object.entries(entries ?? {}).map(([pattern, value]) => [
    new RegExp(pattern),
    Array.isArray(value) ? value : [value],
  ]);
}

function createModules({ config, coverage, entry, code, transform, globals, jest, setTimeout, mockExports }) {
  const directories = new Map();
  const mapper = rules(config.module_name_mapper);
  const transforms = rules(config.transform);
  const projectFile = path.join(config.root_dir, 'package.json');
  const project = createRequire(projectFile);
  const aliases = new Map();
  function mapped(id) {
    if (aliases.has(id)) return aliases.get(id);
    for (const [pattern, targets] of mapper) {
      const match = pattern.exec(id);
      if (!match) continue;
      for (const target of targets) {
        const name = target.replace(/\$(\d+)/g, (_, index) => match[index] ?? '');
        try {
          const file = resolveFile(project, name, projectFile, directories);
          aliases.set(id, file);
          return file;
        } catch (error) {
          if (error.code !== 'MODULE_NOT_FOUND') throw error;
        }
      }
      throw new Error('Cannot resolve mapped module ' + id + ' using ' + targets.join(', '));
    }
    aliases.set(id, null);
    return null;
  }
  function compileAsset(file, [name, transformerConfig = {}]) {
    const loaded = project(name);
    const plugin = loaded.default ?? loaded;
    const transformer = plugin.createTransformer
      ? plugin.createTransformer(transformerConfig)
      : plugin;
    if (typeof transformer.process !== 'function')
      throw new TypeError('Expected a synchronous process method in ' + name);
    const result = transformer.process(readFileSync(file, 'utf8'), file, {
      config: { rootDir: config.root_dir },
      transformerConfig,
      instrument: false,
      supportsStaticESM: false,
    });
    const source = typeof result === 'string' ? result : result?.code;
    if (typeof source !== 'string')
      throw new TypeError('Expected synchronous JavaScript output from ' + name);
    // Output can depend on options or external inputs beyond the asset bytes.
    return compileSource(source, file);
  }
  let modules = new Map();
  let mocks = new Map();
  const factories = new Map();
  function isolate(callback) {
    const previous = [modules, mocks];
    modules = new Map();
    mocks = new Map();
    function restore() {
      [modules, mocks] = previous;
    }
    try {
      const value = callback();
      if (value?.then) return Promise.resolve(value).finally(restore);
    } catch (error) {
      restore();
      throw error;
    }
    restore();
  }
  function context(filename) {
    const req = createRequire(filename);
    const resolve = (id) => mapped(id) ?? resolveFile(req, id, filename, directories);
    function load(id, actual = false) {
      if (id === '@jest/globals') return { ...globals, jest: api };
      const file = factories.has(id) ? id : resolve(id);
      if (!actual && factories.has(file)) {
        if (!mocks.has(file)) mocks.set(file, factories.get(file)());
        return mocks.get(file);
      }
      if (isBuiltin(file) || file.split(path.sep).includes('node_modules'))
        return req(mapped(id) ?? id);
      const script = /\.[cm]?[jt]sx?$/.test(file);
      const asset = !script && transforms.find(([pattern]) => pattern.test(file));
      if (!script && !asset) return req(file);
      if (modules.has(file)) {
        const existing = modules.get(file);
        if (existing.loaded || !existing.exports?.__esModule) return existing.exports;
        // TypeScript CommonJS exposes undefined for a class read through a
        // circular import before its declaration. SWC emits a live getter.
        // Restrict compatibility handling to that in-progress export.
        return (existing.partial ??= new Proxy(existing.exports, {
          get(target, key, receiver) {
            try {
              return Reflect.get(target, key, receiver);
            } catch (error) {
              if (
                !existing.loaded &&
                error instanceof ReferenceError &&
                /^Cannot access '.+' before initialization$/.test(error.message) &&
                Object.getOwnPropertyDescriptor(target, key)?.get
              )
                return undefined;
              throw error;
            }
          },
        }));
      }
      const mod = { exports: {}, id: file, filename: file, loaded: false };
      modules.set(file, mod);
      try {
        const child = context(file);
        let fn;
        if (asset) fn = compileAsset(file, asset[1]);
        else if (coverage && file !== entry && coverage.includes(file))
          fn = coverage.compile(file, transform, compileSource);
        else fn = compile(file, entry, code, transform);
        mod.require = child.require;
        fn.call(
          mod.exports,
          mod.exports,
          mod.require,
          mod,
          file,
          path.dirname(file),
          child.jest,
          testError,
        );
        mod.loaded = true;
        return mod.exports;
      } catch (error) {
        modules.delete(file);
        throw error;
      }
    }
    function createMockFromModule(id) {
      let generated;
      isolate(() => {
        generated = mockExports(load(id, true));
      });
      return generated;
    }
    function mock(id, factory, options) {
      const key = options?.virtual ? id : resolve(id);
      if (factory === undefined) factory = () => createMockFromModule(id);
      if (typeof factory !== 'function') throw new TypeError('Expected a mock factory for ' + id);
      factories.set(key, factory);
      mocks.delete(key);
      return api;
    }
    function unmock(id) {
      const key = factories.has(id) ? id : resolve(id);
      factories.delete(key);
      mocks.delete(key);
      return api;
    }
    const api = Object.assign(Object.create(jest), {
      mock,
      createMockFromModule,
      doMock: mock,
      unmock,
      dontMock: unmock,
      requireActual: (id) => load(id, true),
      requireMock: (id) => load(id),
      setTimeout(ms) {
        setTimeout(ms);
        return api;
      },
      resetModules() {
        directories.clear();
        aliases.clear();
        modules.clear();
        mocks.clear();
        return api;
      },
      isolateModules(callback) {
        isolate(callback);
        return api;
      },
      async isolateModulesAsync(callback) {
        await isolate(callback);
      },
    });
    const localRequire = Object.assign((id) => load(id), req, {
      resolve: Object.assign(resolve, req.resolve),
    });
    return { require: localRequire, jest: api };
  }
  return context(entry);
}
module.exports = { dependencies, createModules };
