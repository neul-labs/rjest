const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

test('fallback expect supports toStrictEqual and toMatchObject', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-strict-'));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  t.after(() => { fs.unlinkSync(worker); fs.rmdirSync(dir); });
  const request = {
    type: 'run',
    path: path.join(dir, 'strict.test.js'),
    code: `
      class Foo { constructor() { this.a = 1; } }
      test('strict objects', () => {
        expect({ a: 1, b: undefined }).toStrictEqual({ a: 1, b: undefined });
        expect({ a: 1 }).not.toStrictEqual({ a: 1, b: undefined });
        expect([1, , 3]).not.toStrictEqual([1, undefined, 3]);
        expect(new Foo()).not.toStrictEqual({ a: 1 });
      });
      test('match object', () => {
        expect({ a: 1, b: 2, c: { d: 3 } }).toMatchObject({ b: 2, c: { d: 3 } });
        expect({ a: 1, list: [1, 2] }).toMatchObject({ list: [1, 2] });
        expect({ a: 1 }).not.toMatchObject({ a: 2 });
        expect([1, 2, 3]).not.toMatchObject([1, 2]);
      });
      test('failures', () => {
        expect({ a: 1 }).toMatchObject({ a: 2 });
        expect(new Foo()).toStrictEqual({ a: 1 });
      });
    `,
    config: {},
  };
  const child = spawnSync(process.execPath, [worker], {
    env: { ...process.env, NODE_PATH: '' },
    input: JSON.stringify(request) + '\n',
    encoding: 'utf8',
  });
  assert.equal(child.status, 0, child.stderr);
  const result = JSON.parse(child.stdout);
  assert.deepEqual(result.tests.map(t => t.status), ['passed', 'passed', 'failed']);
});
