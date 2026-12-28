const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

test('fallback expect supports call and return mock matchers', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-mock-'));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  t.after(() => {
    fs.unlinkSync(worker);
    fs.rmdirSync(dir);
  });
  const request = {
    type: 'run',
    path: path.join(dir, 'mock.test.js'),
    code: `
      const fn = jest.fn((x) => x * 2);
      fn(1);
      fn(2);
      test('calls', () => {
        expect(fn).toHaveBeenLastCalledWith(2);
        expect(fn).toHaveBeenNthCalledWith(1, 1);
        expect(fn).toBeCalledWith(2);
        expect(fn).lastCalledWith(2);
        expect(fn).nthCalledWith(2, 2);
        expect(fn).not.toHaveBeenLastCalledWith(3);
      });
      test('returns', () => {
        expect(fn).toHaveReturned();
        expect(fn).toHaveReturnedTimes(2);
        expect(fn).toHaveReturnedWith(4);
        expect(fn).toHaveLastReturnedWith(4);
        expect(fn).toHaveNthReturnedWith(1, 2);
        expect(fn).not.toHaveReturnedWith(5);
      });
      test('failures', () => {
        expect(fn).toHaveBeenLastCalledWith(1);
        expect(fn).toHaveReturnedWith(99);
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
