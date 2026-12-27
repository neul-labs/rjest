'use strict';

const fs = require('node:fs');
const path = require('node:path');

const realNow = Date.now;
const snapshotMatchers = [
  'toMatchSnapshot',
  'toMatchInlineSnapshot',
  'toThrowErrorMatchingSnapshot',
  'toThrowErrorMatchingInlineSnapshot',
];

module.exports = function createAssertions({
  projectRequire,
  testPath,
  updateSnapshot,
  globalObject,
}) {
  const { expect } = projectRequire('expect');
  const rootDir = path.dirname(testPath);
  const snapshotPath = path.join(rootDir, '__snapshots__', path.basename(testPath) + '.snap');
  let snapshots, snapshotState, mocker, timers;
  let addedSerializers = 0;

  // Standalone expect keeps extensions in a process-wide registry with no public reset.
  // Use per-file copies so custom matchers and their closures don't outlive the suite.
  const registry = globalObject[Symbol.for('$$jest-matchers-object')];
  const original = { ...registry };
  const statics = [
    [expect, { ...expect }],
    [expect.not, { ...expect.not }],
  ];
  registry.matchers = Object.assign(Object.create(null), registry.matchers);
  registry.customEqualityTesters = [...registry.customEqualityTesters];
  registry.state = { ...registry.state, testPath, suppressedErrors: [] };

  function loadSnapshots() {
    if (!snapshotState) {
      snapshots = projectRequire('jest-snapshot');
      snapshotState = new snapshots.SnapshotState(snapshotPath, {
        rootDir,
        updateSnapshot: updateSnapshot ? 'all' : 'none',
        snapshotFormat: { escapeString: false, printBasicPrototype: false },
      });
      expect.setState({ snapshotState });
    }
    return snapshots;
  }

  // expect copies the matcher context before calling us, including on the first snapshot.
  const matchers = {};
  for (const name of snapshotMatchers) {
    matchers[name] = function (...args) {
      const matcher = loadSnapshots()[name];
      this.snapshotState = snapshotState;
      return matcher.apply(this, args);
    };
  }
  expect.extend(matchers);
  expect.addSnapshotSerializer = (serializer) => {
    loadSnapshots().addSerializer(serializer);
    addedSerializers++;
  };

  function beforeTest(fullName) {
    expect.setState({
      currentTestName: fullName,
      assertionCalls: 0,
      numPassingAsserts: 0,
      expectedAssertionsNumber: null,
      isExpectingAssertions: false,
      suppressedErrors: [],
    });
  }

  function afterTest() {
    // Snapshot matchers defer failures so multiple snapshots can run in one test.
    const { suppressedErrors } = expect.getState();
    const counts = expect.extractExpectedAssertionsErrors();
    expect.setState({ currentTestName: undefined, suppressedErrors: [] });
    if (suppressedErrors.length) throw suppressedErrors[0];
    if (counts.length) throw counts[0].error;
  }

  function finish(tests = []) {
    // A suite that removed every snapshot assertion can still have an obsolete file.
    if (!snapshotState && fs.existsSync(snapshotPath)) loadSnapshots();
    if (!snapshotState) return { matched: 0, added: 0, updated: 0, unmatched: 0 };
    for (const test of tests) {
      if (test.status === 'skipped' || test.status === 'todo')
        snapshotState.markSnapshotsAsCheckedForTest(test.name);
    }
    const unchecked = snapshotState.getUncheckedKeys();
    if (unchecked.length) throw new Error('Obsolete snapshots: ' + unchecked.join(', '));
    if (updateSnapshot) snapshotState.save();
    const { matched, added, updated, unmatched } = snapshotState;
    return { matched, added, updated, unmatched };
  }

  function getMocker() {
    return (mocker ??= new (projectRequire('jest-mock').ModuleMocker)(globalObject));
  }

  function getTimers() {
    return (timers ??= new (projectRequire('@jest/fake-timers').ModernFakeTimers)({
      global: globalObject,
      config: { rootDir, fakeTimers: {}, testMatch: [], testRegex: [] },
    }));
  }

  const jest = {
    // The test and the timer implementation share the same patched Node global.
    getRealSystemTime: realNow,
    now: () => (timers ? timers.now() : realNow()),
    getTimerCount: () => getTimers().getTimerCount(),
    useFakeTimers(options = {}) {
      // Unlike a VM, this worker shares its event loop with Node. Freezing
      // host microtasks can stall streams while a test advances the clock.
      const doNotFake = new Set(['nextTick', 'queueMicrotask', ...(options.doNotFake ?? [])]);
      getTimers().useFakeTimers({ ...options, doNotFake: [...doNotFake] });
      return this ?? jest;
    },
    useRealTimers() {
      timers?.useRealTimers();
      return this ?? jest;
    },
  };
  for (const method of ['fn', 'spyOn', 'isMockFunction', 'mocked']) {
    jest[method] = (...args) => getMocker()[method](...args);
  }
  jest.replaceProperty = (object, key, value) => {
    // SWC exposes named constants as live getters. Replace the getter for
    // the duration of the mock and let the normal spy registry restore it.
    const descriptor = object?.__esModule && Object.getOwnPropertyDescriptor(object, key);
    if (
      descriptor?.configurable &&
      descriptor.get &&
      !descriptor.set &&
      typeof object[key] !== 'function'
    ) {
      const spy = getMocker().spyOn(object, key, 'get').mockReturnValue(value);
      return {
        replaceValue(next) {
          spy.mockReturnValue(next);
          return this;
        },
        restore() {
          spy.mockRestore();
        },
      };
    }
    return getMocker().replaceProperty(object, key, value);
  };
  for (const method of ['clearAllMocks', 'resetAllMocks', 'restoreAllMocks']) {
    jest[method] = function () {
      mocker?.[method]();
      return this ?? jest;
    };
  }
  for (const method of [
    'setSystemTime',
    'setTimerTickMode',
    'clearAllTimers',
    'runAllTicks',
    'runAllTimers',
    'runOnlyPendingTimers',
    'advanceTimersByTime',
    'advanceTimersToNextTimer',
    'advanceTimersToNextFrame',
  ]) {
    jest[method] = function (...args) {
      getTimers()[method](...args);
      return this ?? jest;
    };
  }
  for (const method of [
    'runAllTimersAsync',
    'runOnlyPendingTimersAsync',
    'advanceTimersByTimeAsync',
    'advanceTimersToNextTimerAsync',
  ]) {
    jest[method] = (...args) => getTimers()[method](...args);
  }

  function dispose() {
    try {
      mocker?.restoreAllMocks();
    } finally {
      timers?.dispose();
      if (addedSerializers) snapshots.getSerializers().splice(0, addedSerializers);
      Object.assign(registry, original);
      for (const [target, saved] of statics) {
        for (const name of Object.keys(target)) {
          if (!Object.hasOwn(saved, name)) delete target[name];
        }
        Object.assign(target, saved);
      }
    }
  }

  function mockExports(value) {
    const mocker = getMocker();
    const metadata = mocker.getMetadata(value);
    if (!metadata) throw new Error('Cannot generate mock metadata for module exports');
    return mocker.generateFromMetadata(metadata);
  }
  return { expect, jest, beforeTest, afterTest, finish, dispose, mockExports };
};
