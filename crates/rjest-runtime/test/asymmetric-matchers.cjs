const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

test('fallback expect supports asymmetric matchers', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-asym-'));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  t.after(() => { fs.unlinkSync(worker); fs.rmdirSync(dir); });
  const request = {
    type: 'run',
    path: path.join(dir, 'asym.test.js'),
    code: `
      test('matches', () => {
        expect({ id: 1, at: new Date() }).toEqual({ id: 1, at: expect.any(Date) });
        expect('hello world').toEqual(expect.stringContaining('world'));
        expect('hello world').toEqual(expect.stringMatching(/^hello/));
        expect(42).toEqual(expect.anything());
        expect([1, 2, 3]).toEqual(expect.arrayContaining([2, 3]));
        expect({ a: 1, b: 2 }).toEqual(expect.objectContaining({ a: 1 }));
        expect({ a: 1 }).toEqual(expect.not.objectContaining({ b: 2 }));
        const fn = jest.fn();
        fn({ a: 1, b: 2 });
        expect(fn).toHaveBeenCalledWith(expect.objectContaining({ a: 1 }));
      });
      test('fails', () => {
        expect('hello').toEqual(expect.stringContaining('world'));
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
  assert.deepEqual(result.tests.map(t => t.status), ['passed', 'failed']);
});
