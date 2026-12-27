'use strict';

// Run with pnpm exec node <path-to-this-file> from a project with Jest installed.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');
const createAssertions = require('../crates/rjest-runtime/src/assertions.cjs');
const { dependencies } = require('../crates/rjest-runtime/src/modules.cjs');
const fromProject = dependencies(process.cwd());

function open(testPath = __filename, updateSnapshot = false, projectRequire = fromProject) {
  return createAssertions({
    testPath,
    updateSnapshot,
    projectRequire,
    globalObject: globalThis,
  });
}

test('ordinary assertions stay lightweight and assertion counts reset after failures', () => {
  const loaded = [];
  const a = open(undefined, false, (name) => {
    loaded.push(name);
    return fromProject(name);
  });
  try {
    a.beforeTest('suite first');
    a.expect.assertions(2);
    a.expect(a.expect.getState().currentTestName).toBe('suite first');
    assert.throws(a.afterTest, /two assertions|2 assertions/);
    a.beforeTest('suite second');
    a.expect.hasAssertions();
    assert.throws(a.afterTest, /at least one assertion/);
    a.beforeTest('suite third');
    assert.throws(() => a.expect(1).toBe(2));
    a.afterTest();
    assert.equal(a.finish().matched, 0);
    assert.deepEqual(loaded, ['expect']);
  } finally {
    a.dispose();
  }
});

test('custom matchers stay in their own file', () => {
  const first = open();
  try {
    first.expect.extend({
      toBeFive: (value) => ({ pass: value === 5, message: () => 'expected 5' }),
    });
    first.expect(5).toBeFive();
  } finally {
    first.dispose();
  }
  const second = open();
  try {
    assert.equal(second.expect(5).toBeFive, undefined);
    assert.equal(second.expect.toBeFive, undefined);
    assert.equal(second.expect.not.toBeFive, undefined);
  } finally {
    second.dispose();
  }
});

test('async fake time, mocks, spies and replaced properties are scoped to a file', async () => {
  const original = { setTimeout, Date };
  const object = {
    value: 1,
    get result() {
      return this.value;
    },
  };
  const a = open();
  const { expect, jest } = a;
  try {
    a.beforeTest('clock');
    const fileJest = Object.create(jest);
    assert.equal(fileJest.useFakeTimers({ now: 100 }).setSystemTime(new Date(200)), fileJest);
    const fn = jest.fn().mockResolvedValue(10);
    const spy = jest.spyOn(object, 'result', 'get');
    jest.replaceProperty(object, 'value', 2);
    setTimeout(async () => fn(await Promise.resolve(object.result)), 5);
    expect(jest.getTimerCount()).toBe(1);
    await jest.advanceTimersByTimeAsync(5);
    expect(jest.now()).toBe(205);
    expect(Date.now()).toBe(205);
    expect(jest.getRealSystemTime()).toBeGreaterThan(205);
    expect(spy).toHaveBeenCalledTimes(1);
    expect(jest.mocked(fn)).toHaveBeenCalledWith(2);
    jest.clearAllMocks();
    expect(fn).not.toHaveBeenCalled();
    await expect(fn()).resolves.toBe(10);
    jest.resetAllMocks();
    expect(fn()).toBeUndefined();
    a.afterTest();
  } finally {
    a.dispose();
  }
  assert.equal(globalThis.setTimeout, original.setTimeout);
  assert.equal(globalThis.Date, original.Date);
  assert.equal(object.result, 1);
  assert.equal(object.value, 1);
});

test('snapshots only change on update, and obsolete keys fail even without a matcher', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-assertions-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const file = path.join(dir, 'demo.spec.js');
  function run(value, update, fails = false) {
    const a = open(file, update);
    try {
      a.beforeTest('suite test');
      if (value) a.expect({ value }).toMatchSnapshot('hint');
      a.expect('ok').toMatchInlineSnapshot('"ok"');
      if (fails) assert.throws(a.afterTest, /snapshot/i);
      else a.afterTest();
      return a.finish();
    } finally {
      a.dispose();
    }
  }
  assert.equal(run('a', false, true).unmatched, 1);
  assert.equal(run('a', true).added, 1);
  assert.equal(run('b', false, true).unmatched, 1);
  assert.equal(run('a', false).matched, 2);
  assert.equal(run('b', true).updated, 1);
  assert.equal(run('b', false).matched, 2);
  const empty = open(file);
  try {
    assert.throws(empty.finish, /Obsolete snapshots: suite test: hint 1/);
  } finally {
    empty.dispose();
  }
});
