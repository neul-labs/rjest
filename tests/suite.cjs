'use strict';

// Run with pnpm exec node <path-to-this-file> from a project with Jest installed.
const assert = require('node:assert/strict');
const check = require('node:test');
const createSuite = require('../crates/rjest-runtime/src/suite.cjs');
const { dependencies } = require('../crates/rjest-runtime/src/modules.cjs');

check(
  'collection precedes execution, hooks surround each test and callbacks see its full name',
  async () => {
    const events = [];
    const log = (event) => async () => {
      await Promise.resolve();
      events.push(event);
    };
    const suite = createSuite({
      beforeTest: (name) => log('start ' + name)(),
      afterTest: (name) => log('finish ' + name)(),
    });
    const { describe, it, beforeEach, afterEach, beforeAll, afterAll } = suite.globals;
    describe('outer', () => {
      beforeAll(log('outer setup'));
      afterAll(log('outer cleanup'));
      describe('inner', () => {
        it('one', async function () {
          await log('one')();
          assert.equal(this.used, false);
          this.used = true;
        });
        beforeEach(log('inner before'));
        afterEach(log('inner after 1'));
        afterEach(log('inner after 2'));
        afterAll(log('inner cleanup'));
      });
      it('two', log('two'));
    });
    beforeEach(function () {
      assert.equal(this.used, undefined);
      this.used = false;
      events.push('before');
    });
    afterEach(log('after'));
    assert.deepEqual(events, []);
    assert.deepEqual(
      (await suite.run()).map((t) => t.status),
      ['passed', 'passed'],
    );
    assert.deepEqual(events, [
      'outer setup',
      'start outer inner one',
      'before',
      'inner before',
      'one',
      'inner after 1',
      'inner after 2',
      'after',
      'finish outer inner one',
      'inner cleanup',
      'start outer two',
      'before',
      'two',
      'after',
      'finish outer two',
      'outer cleanup',
    ]);
  },
);

check(
  'focus and case-insensitive name filtering suppress inactive hooks and keep report order',
  async () => {
    const suite = createSuite({ testNamePattern: '^SUITE ' });
    const { describe, test, beforeAll, afterAll, xdescribe, fit, xit } = suite.globals;
    const events = [];
    const never = () => {
      events.push('unexpected');
    };
    describe('suite', () => {
      beforeAll(never);
      test('unfocused', never);
      afterAll(never);
    });
    xdescribe('suite', () => fit('disabled', never));
    describe.only('unmatched', () => {
      beforeAll(never);
      test('filtered', never);
    });
    describe.only('suite', () => {
      describe('nested', () =>
        test('selected', () => {
          events.push('selected');
        }));
      xit('skip', never);
      test.todo('later');
    });
    assert.deepEqual(
      (await suite.run()).map((t) => [t.name, t.status]),
      [
        ['suite unfocused', 'skipped'],
        ['suite disabled', 'skipped'],
        ['unmatched filtered', 'skipped'],
        ['suite nested selected', 'passed'],
        ['suite skip', 'skipped'],
        ['suite later', 'todo'],
      ],
    );
    assert.deepEqual(events, ['selected']);
  },
);

check('setup and assertion errors cannot hide failures or prevent cleanup', async () => {
  const events = [];
  const suite = createSuite({
    beforeTest(name) {
      if (name === 'init') throw new Error('init failed');
    },
    async afterTest(name) {
      events.push('finish ' + name);
      if (name === 'bad body') throw new Error('assertions');
    },
  });
  const { describe, test, beforeEach, afterEach, beforeAll, afterAll } = suite.globals;
  const never = () => {
    events.push('unexpected');
  };
  describe('setup', () => {
    beforeAll(async () => {
      throw new Error('all failed');
    });
    beforeEach(never);
    test('one', never);
    test('two', never);
    afterAll(() => {
      events.push('all cleaned');
    });
  });
  describe('each', () => {
    beforeEach(() => {
      throw new Error('each failed');
    });
    beforeEach(never);
    test('three', never);
  });
  test('init', never);
  describe('bad', () => {
    test('body', () => {
      throw 'body failed';
    });
    afterEach(async () => {
      throw new Error('cleanup failed');
    });
    afterAll(() => {
      throw new Error('teardown failed');
    });
  });
  afterEach(() => {
    events.push('clean');
  });
  test('ok', () => {});
  const results = await suite.run();
  assert.deepEqual(
    results.map((t) => t.error?.message),
    [
      'all failed',
      'all failed',
      'each failed',
      'init failed',
      'body failed\n\ncleanup failed\n\nassertions',
      'teardown failed',
      undefined,
    ],
  );
  assert.equal(results.at(-1).status, 'passed');
  assert.deepEqual(events, [
    'clean',
    'finish setup one',
    'clean',
    'finish setup two',
    'all cleaned',
    'clean',
    'finish each three',
    'clean',
    'finish init',
    'clean',
    'finish bad body',
    'clean',
    'finish ok',
  ]);
});

check(
  'done, promises, default and explicit deadlines all settle before the next test',
  { timeout: 5000 },
  async () => {
    const suite = createSuite({ testTimeout: 1000 });
    const { test, describe, beforeEach, afterEach } = suite.globals;
    let cleaned = 0;
    const never = () => new Promise(() => {});
    test('callback', (done) => {
      setImmediate(done);
    }, 1000);
    test('error', (done) => done(new Error('callback error')));
    test('twice', (done) => {
      done();
      done();
    });
    test('throw', (done) => {
      done();
      throw new Error('after done');
    });
    test('mixed', async (done) => done());
    test('invalid', () => 1);
    test('late registration', () => test('nested', () => {}));
    test('hang', never);
    test('missing done', (done) => {}, 8);
    describe('hook', () => {
      beforeEach(never, 9);
      test('hang', () => {});
    });
    afterEach(() => {
      cleaned++;
    });
    suite.setTimeout(7);
    const results = await suite.run();
    assert.equal(cleaned, 10);
    assert.equal(results[0].status, 'passed');
    const failures = [
      /callback error/,
      /only once/,
      /after done/,
      /taking done/,
      /promise or undefined/,
      /defined before/,
      /timeout of 7 ms/,
      /timeout of 8 ms/,
      /timeout of 9 ms for beforeEach/,
    ];
    failures.forEach((pattern, i) => {
      assert.equal(results[i + 1].status, 'failed');
      assert.match(results[i + 1].error.message, pattern);
    });
  },
);

check('empty and invalid collections fail explicitly', async () => {
  const suite = createSuite({});
  assert.throws(() => suite.globals.describe('async', async () => {}), /synchronous/);
  assert.throws(
    () => suite.globals.describe('empty', () => suite.globals.beforeEach(() => {})),
    /at least one test/,
  );
  assert.throws(() => suite.globals.test('missing'), /requires a function/);
  assert.throws(() => createSuite({ testNamePattern: '[' }), SyntaxError);
  assert.equal((await suite.run())[0].status, 'failed');
});

check('each formats tables, preserves arguments and handles done and modifiers', async () => {
  const suite = createSuite({ projectRequire: dependencies(process.cwd()) });
  const { describe, it } = suite.globals;
  const rows = Object.freeze([Object.freeze(['x', 2])]);
  const seen = [];
  describe.each([{ id: 'group' }])('$id $#', ({ id }) => {
    it.only.each(rows)('%# %s %i', (value, n, done) => {
      seen.push([id, value, n]);
      done();
    });
    it.only.each`
      a    | b
      ${1} | ${2}
    `('$a + $b', ({ a, b }) => {
      seen.push(a + b);
    });
    it.skip.each([1])('skip %i', () => assert.fail());
  });
  assert.deepEqual(
    (await suite.run()).map((t) => [t.name, t.status]),
    [
      ['group 0 0 x 2', 'passed'],
      ['group 0 1 + 2', 'passed'],
      ['group 0 skip 1', 'skipped'],
    ],
  );
  assert.deepEqual(seen, [['group', 'x', 2], 3]);
});
