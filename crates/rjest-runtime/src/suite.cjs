'use strict';

// Keep deadlines and durations independent of the test's fake clock.
const { setTimeout: startTimer, clearTimeout: stopTimer } = require('node:timers');
const { performance } = require('node:perf_hooks');

function invoke({ fn, timeout, kind }, context, defaultTimeout) {
  const ms = timeout ?? defaultTimeout;
  let timer;
  return new Promise((resolve, reject) => {
    timer = startTimer(() => reject(new Error(`Exceeded timeout of ${ms} ms for ${kind}`)), ms);
    if (!fn.length) {
      const value = fn.call(context);
      if (kind === 'test' && value !== undefined && typeof value?.then !== 'function') {
        throw new Error('Tests must return a promise or undefined');
      }
      // Resolving directly with a pending promise would lock out the timeout.
      Promise.resolve(value).then(resolve, reject);
      return;
    }

    let called = false;
    function done(error) {
      if (called) return reject(new Error('Expected done to be called only once'));
      called = true;
      // A synchronous done() must not hide a subsequent throw or invalid return.
      Promise.resolve().then(() => (error == null ? resolve() : reject(error)));
    }
    done.fail = (error) => done(error ?? new Error('done.fail()'));
    const value = fn.call(context, done);
    if (value !== undefined) {
      Promise.resolve(value).catch(() => {});
      throw new Error('A function taking done must not also return a value or promise');
    }
  }).finally(() => stopTimer(timer));
}

function result(name, errors, start) {
  const duration_ms = Math.round(performance.now() - start);
  if (!errors.length) return { name, status: 'passed', duration_ms };
  const message = errors.map((e) => String(e?.message ?? e)).join('\n\n');
  const stack = errors.map((e) => String(e?.stack ?? e?.message ?? e)).join('\n\n');
  return { name, status: 'failed', duration_ms, error: { message, stack } };
}

function block(name, mode) {
  return {
    name,
    mode,
    children: [],
    beforeAll: [],
    beforeEach: [],
    afterEach: [],
    afterAll: [],
  };
}

module.exports = function createSuite({
  projectRequire,
  testNamePattern,
  testTimeout = 5000,
  beforeTest,
  afterTest,
}) {
  const pattern = testNamePattern ? new RegExp(testNamePattern, 'i') : null;
  const root = block('');
  const results = [];
  let current = root;
  let started = false;
  let focused = false;
  let count = 0;

  function checkRegistration() {
    if (started) throw new Error('Tests and hooks must be defined before the suite starts');
  }

  function fullName(name) {
    if (typeof name === 'function' && name.name) name = name.name;
    if (typeof name !== 'string' && typeof name !== 'number') {
      throw new TypeError('Expected a string, number or named function as the test or suite name');
    }
    return current === root ? String(name) : `${current.name} ${name}`;
  }

  function register(kind, mode) {
    function add(title, fn, timeout) {
      checkRegistration();
      const name = fullName(title);
      if (mode === 'todo') {
        if (arguments.length !== 1) throw new TypeError('test.todo takes only a name');
      } else if (typeof fn !== 'function') {
        throw new TypeError(`${kind} "${name}" requires a function`);
      }

      if (kind === 'test') {
        current.children.push({ name, fn, timeout, kind, mode });
        if (current.mode !== 'skip' && (mode === 'only' || (!mode && current.mode === 'only'))) {
          focused = true;
        }
        count++;
        return;
      }

      const parent = current;
      current = block(name, parent.mode === 'skip' ? 'skip' : (mode ?? parent.mode));
      parent.children.push(current);
      const previousCount = count;
      try {
        const value = fn();
        if (value !== undefined) {
          Promise.resolve(value).catch(() => {});
          throw new Error('describe callbacks must be synchronous and return undefined');
        }
        if (count === previousCount && current.hasHooks) {
          throw new Error(`Hooks in "${name}" require at least one test`);
        }
      } finally {
        current = parent;
      }
    }
    if (mode !== 'todo') {
      add.each = (...args) => projectRequire('jest-each').bind(add, kind === 'test')(...args);
    }
    return add;
  }

  function hook(kind) {
    return (fn, timeout) => {
      checkRegistration();
      if (typeof fn !== 'function') throw new TypeError(`${kind} requires a function`);
      current.hasHooks = true;
      current[kind].push({ kind, fn, timeout });
    };
  }

  const describe = register('describe');
  const test = register('test');
  describe.only = register('describe', 'only');
  describe.skip = register('describe', 'skip');
  test.only = register('test', 'only');
  test.skip = register('test', 'skip');
  test.todo = register('test', 'todo');

  // Decide which blocks need hooks only after all .only declarations are known.
  function select(group) {
    const only =
      group.mode === 'only' && !group.children.some((c) => c.kind === 'test' && c.mode === 'only');
    for (const child of group.children) {
      if (child.children) {
        select(child);
        if (child.active) group.active = true;
      } else if (
        group.mode === 'skip' ||
        child.mode === 'skip' ||
        (focused && !only && !child.mode) ||
        (pattern && !pattern.test(child.name))
      ) {
        child.status = 'skipped';
      } else if (child.mode === 'todo') {
        child.status = 'todo';
      } else {
        group.active = true;
      }
    }
  }

  async function runHooks(hooks, errors, context) {
    for (const step of hooks) {
      if (step.kind === 'beforeEach' && errors.length) break;
      try {
        await invoke(step, context, testTimeout);
      } catch (error) {
        errors.push(error);
      }
    }
  }

  async function runTest(item, setupErrors, before, after) {
    const start = performance.now();
    const context = Object.create(null);
    const errors = [...setupErrors];
    try {
      await beforeTest?.(item.name);
      await runHooks(before, errors, context);
      if (!errors.length) await invoke(item, context, testTimeout);
    } catch (error) {
      errors.push(error);
    }
    await runHooks(after, errors, context);
    try {
      await afterTest?.(item.name);
    } catch (error) {
      errors.push(error);
    }
    results.push(result(item.name, errors, start));
  }

  async function runBlock(group, setupErrors = [], before = [], after = []) {
    const errors = [...setupErrors];
    if (group.active) await runHooks(group.beforeAll, errors);
    const beforeEach = before.concat(group.beforeEach);
    const afterEach = group.afterEach.concat(after);
    for (const child of group.children) {
      if (child.children) {
        await runBlock(child, errors, beforeEach, afterEach);
      } else if (child.status) {
        results.push({
          name: child.name,
          status: child.status,
          duration_ms: 0,
        });
      } else {
        await runTest(child, errors, beforeEach, afterEach);
      }
    }

    // afterAll runs outside any test. Report its failures even if every test passed.
    if (group.active && group.afterAll.length) {
      const start = performance.now();
      const cleanup = [];
      await runHooks(group.afterAll, cleanup);
      if (cleanup.length)
        results.push(result(`${group.name} afterAll hook`.trim(), cleanup, start));
    }
  }

  async function run() {
    checkRegistration();
    started = true;
    if (!count) {
      const error = new Error('Your test suite must contain at least one test.');
      return [result('Test suite', [error], performance.now())];
    }
    select(root);
    await runBlock(root);
    return results;
  }

  return {
    globals: {
      describe,
      fdescribe: describe.only,
      xdescribe: describe.skip,
      test,
      it: test,
      fit: test.only,
      xit: test.skip,
      xtest: test.skip,
      beforeAll: hook('beforeAll'),
      afterAll: hook('afterAll'),
      beforeEach: hook('beforeEach'),
      afterEach: hook('afterEach'),
    },
    run,
    setTimeout(ms) {
      testTimeout = ms;
    },
  };
};
