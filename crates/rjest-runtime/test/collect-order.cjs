const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

function runWorker(code, t, prefix) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  t.after(() => { fs.unlinkSync(worker); fs.rmdirSync(dir); });
  const request = { type: 'run', path: path.join(dir, 'demo.test.js'), code, config: {} };
  const child = spawnSync(process.execPath, [worker], {
    env: { ...process.env, NODE_PATH: '' },
    input: JSON.stringify(request) + '\n',
    encoding: 'utf8',
  });
  assert.equal(child.status, 0, child.stderr);
  return JSON.parse(child.stdout);
}

test('test.only skips the other tests', (t) => {
  const result = runWorker(`
    test('a', () => expect(1).toBe(1));
    test.only('b', () => expect(1).toBe(1));
    test('c', () => expect(1).toBe(1));
  `, t, 'rjest-only-');
  const statuses = Object.fromEntries(result.tests.map(x => [x.name, x.status]));
  assert.equal(statuses['a'], 'skipped');
  assert.equal(statuses['b'], 'passed');
  assert.equal(statuses['c'], 'skipped');
});

test('hooks run in Jest order and are awaited', (t) => {
  const result = runWorker(`
    const events = [];
    describe('outer', () => {
      beforeAll(async () => { await Promise.resolve(); events.push('outer beforeAll'); });
      beforeEach(() => { events.push('outer beforeEach'); });
      afterEach(() => { events.push('outer afterEach'); });
      afterAll(() => { events.push('outer afterAll'); });
      describe('inner', () => {
        beforeAll(() => { events.push('inner beforeAll'); });
        beforeEach(() => { events.push('inner beforeEach'); });
        afterEach(() => { events.push('inner afterEach'); });
        afterAll(() => { events.push('inner afterAll'); });
        test('t', () => { events.push('test'); });
      });
    });
    test('order', () => {
      expect(events).toEqual([
        'outer beforeAll', 'inner beforeAll',
        'outer beforeEach', 'inner beforeEach', 'test',
        'inner afterEach', 'outer afterEach',
        'inner afterAll', 'outer afterAll',
      ]);
    });
  `, t, 'rjest-hooks-');
  assert.deepEqual(result.tests.map(x => x.status), ['passed', 'passed']);
});

test('async tests are awaited before the next test', (t) => {
  const result = runWorker(`
    let value = 0;
    test('first', async () => {
      await new Promise((resolve) => setTimeout(resolve, 5));
      value = 1;
    });
    test('second', () => { expect(value).toBe(1); });
  `, t, 'rjest-async-');
  assert.deepEqual(result.tests.map(x => x.status), ['passed', 'passed']);
});
