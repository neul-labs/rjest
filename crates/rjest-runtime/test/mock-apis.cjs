const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

test('mock helpers behave like Jest', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-mock-apis-'));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  t.after(() => { fs.unlinkSync(worker); fs.rmdirSync(dir); });
  const request = {
    type: 'run',
    path: path.join(dir, 'mock-apis.test.js'),
    code: `
      test('mock apis', () => {
        const fn = jest.fn((x) => x * 2);
        expect(jest.isMockFunction(fn)).toBe(true);
        expect(jest.isMockFunction(() => {})).toBe(false);
        expect(jest.mocked(fn)).toBe(fn);
        const obj = { m: fn };
        obj.m(2);
        obj.m(3);
        expect(fn.mock.lastCall).toEqual([3]);
        expect(fn.mock.contexts.length).toBe(2);
        expect(fn.getMockImplementation()(4)).toBe(8);
        fn.mockClear();
        expect(fn.mock.lastCall).toBeUndefined();
        expect(fn.mock.contexts.length).toBe(0);
        const ret = jest.fn();
        ret.mockReturnThis();
        const holder = { method: ret };
        expect(holder.method()).toBe(holder);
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
  assert.deepEqual(result.tests.map(t => t.status), ['passed']);
});
