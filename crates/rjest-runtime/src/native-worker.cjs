'use strict';
const fs = require('node:fs');
const { performance } = require('node:perf_hooks');
const { setImmediate: nextTurn } = require('node:timers/promises');
const { dependencies, createModules } = require('./modules.cjs');
const createSuite = require('./suite.cjs');
const createAssertions = require('./assertions.cjs');

// Keep stdout exclusively for the protocol. Imports are synchronous, so a
// single reader owns stdin throughout a run, including nested transforms.
process.stdout.write = process.stderr.write.bind(process.stderr);
process.env.NODE_ENV ??= 'test';
process.env.JEST_WORKER_ID ??= '1';

// Accessing a Node stream can switch a Unix pipe into nonblocking mode.
// Retry only the interrupted operation. Abandoning a partial transform
// would leave its reply in the pipe for the next suite.
const waitBuffer = new Int32Array(new SharedArrayBuffer(4));
function pipeIO(operation) {
  let delay = 1;
  for (;;) {
    try {
      return operation();
    } catch (error) {
      if (error.code === 'EINTR') continue;
      if (error.code !== 'EAGAIN' && error.code !== 'EWOULDBLOCK') throw error;
      Atomics.wait(waitBuffer, 0, 0, delay);
      delay = Math.min(delay * 2, 32);
    }
  }
}

function send(value) {
  // JS table labels can contain lone UTF-16 surrogates. Rust strings require
  // Unicode scalar values, so show the offending code unit as an escape.
  const json = JSON.stringify(value, (_, field) => {
    if (typeof field !== 'string') return field;
    return field.replace(/[\uD800-\uDFFF]/gu, (unit) => '\\u' + unit.charCodeAt(0).toString(16));
  });
  const data = Buffer.from(json + '\n');
  for (let offset = 0; offset < data.length;)
    offset += pipeIO(() => fs.writeSync(1, data, offset, data.length - offset));
}
function receive() {
  const chunks = [];
  // The daemon waits for a reply after every line, so the final byte of a
  // frame is always the last byte in a read.
  for (;;) {
    const buf = Buffer.allocUnsafe(65536);
    const n = pipeIO(() => fs.readSync(0, buf, 0, buf.length, null));
    if (!n) return null;
    chunks.push(buf.subarray(0, n));
    if (buf[n - 1] === 10) return JSON.parse(Buffer.concat(chunks).toString());
  }
}
function transform(path, source) {
  send({ type: 'transform', path, source });
  const response = receive();
  if (typeof response?.code !== 'string')
    throw new Error(response?.error ?? 'Missing compiled module ' + path);
  return response.code;
}

const projects = new Map();
async function run({ path, code, config }) {
  const start = performance.now();
  const env = process.env;
  const cwd = process.cwd();
  const descriptors = new Map();
  // A test may attach a rejection handler after advancing the fake clock.
  // At the suite boundary report promises that are still unhandled.
  const pending = new Map();
  const rejected = (error, promise) => pending.set(promise, error);
  const handled = (promise) => pending.delete(promise);
  process.on('unhandledRejection', rejected);
  process.on('rejectionHandled', handled);
  let assertions, snapshot_summary, coverage;
  let tests = [];
  function failure(error) {
    tests.push({
      name: 'Suite execution',
      status: 'failed',
      duration_ms: 0,
      error: { message: String(error?.message ?? error), stack: error?.stack },
    });
  }
  try {
    process.env = { ...env };
    if (config.ci) process.env.CI = 'true';
    if (!projects.has(config.root_dir))
      projects.set(config.root_dir, dependencies(config.root_dir));
    const projectRequire = projects.get(config.root_dir);
    if (config.coverage_dir)
      coverage = require('./coverage.cjs').start(config.coverage_dir, projectRequire);
    assertions = createAssertions({
      projectRequire,
      testPath: path,
      updateSnapshot: config.update_snapshots,
      globalObject: globalThis,
    });
    const { expect, jest } = assertions;
    const suite = createSuite({
      projectRequire,
      testNamePattern: config.test_name_pattern,
      testTimeout: config.test_timeout,
      beforeTest(name) {
        if (config.clear_mocks) jest.clearAllMocks();
        if (config.reset_mocks) jest.resetAllMocks();
        if (config.restore_mocks) jest.restoreAllMocks();
        return assertions.beforeTest(name);
      },
      afterTest: assertions.afterTest,
    });
    const globals = { ...suite.globals, expect };
    const entry = createModules({
      config,
      coverage,
      entry: path,
      code,
      transform,
      globals,
      jest,
      mockExports: assertions.mockExports,
      setTimeout: suite.setTimeout,
    });
    for (const [key, value] of Object.entries({
      ...globals,
      jest: entry.jest,
    })) {
      descriptors.set(key, Object.getOwnPropertyDescriptor(globalThis, key));
      Object.defineProperty(globalThis, key, {
        value,
        configurable: true,
        writable: true,
      });
    }
    for (const file of config.setup_files) {
      const setup = entry.require(file);
      if (typeof setup === 'function') await setup();
    }
    for (const file of config.setup_files_after_env) entry.require(file);
    entry.require(path);
    tests = await suite.run();
    snapshot_summary = assertions.finish(tests);
  } catch (error) {
    failure(error);
  } finally {
    await nextTurn();
    process.off('unhandledRejection', rejected);
    process.off('rejectionHandled', handled);
    for (const error of pending.values()) failure(error);
    try {
      assertions?.dispose();
    } catch (error) {
      failure(error);
    }
    try {
      coverage?.finish();
    } catch (error) {
      failure(error);
    }
    process.env = env;
    if (process.cwd() !== cwd) process.chdir(cwd);
    for (const [key, descriptor] of descriptors) {
      if (descriptor) Object.defineProperty(globalThis, key, descriptor);
      else delete globalThis[key];
    }
  }
  return {
    type: 'result',
    path,
    tests,
    snapshot_summary,
    passed: !tests.some((t) => t.status === 'failed'),
    duration_ms: Math.round(performance.now() - start),
  };
}

async function main() {
  for (;;) {
    const request = receive();
    if (!request || request.type === 'shutdown') return;
    if (request.type === 'warmup') send({ type: 'warmed' });
    else if (request.type === 'ping') send({ type: 'pong' });
    else if (request.type === 'run') send(await run(request));
    else send({ type: 'error', message: 'Unknown worker request' });
  }
}
main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
