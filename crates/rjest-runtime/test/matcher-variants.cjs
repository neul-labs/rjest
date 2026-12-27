const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

test('every matcher supports .not, .resolves and .rejects', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-matchers-'));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  t.after(() => { fs.unlinkSync(worker); fs.rmdirSync(dir); });
  const request = {
    type: 'run',
    path: path.join(dir, 'matchers.test.js'),
    code: `
      test('positive matchers', () => {
        expect(1).toBe(1);
        expect('abc').toMatch(/b/);
        expect([1, 2]).toHaveLength(2);
        expect({ a: 1 }).toHaveProperty('a', 1);
        expect(5).toBeGreaterThan(1);
        expect(() => { throw new Error('boom'); }).toThrow('boom');
      });

      test('not matchers', () => {
        expect('abc').not.toMatch(/z/);
        expect([1, 2]).not.toHaveLength(3);
        expect({ a: 1 }).not.toHaveProperty('b');
        expect({ mock: { calls: [['a']] } }).not.toHaveBeenCalledWith('b');
        expect(5).not.toBeGreaterThan(9);
        expect(() => {}).not.toThrow();
        let failed = false;
        try { expect(1).not.toBe(1); } catch (e) { failed = true; }
        expect(failed).toBe(true);
      });

      test('resolves matchers', async () => {
        await expect(Promise.resolve(1)).resolves.toBeTruthy();
        await expect(Promise.resolve(42)).resolves.toBe(42);
        await expect(Promise.resolve({ a: 1 })).resolves.toEqual({ a: 1 });
      });

      test('rejects matchers', async () => {
        await expect(Promise.reject(new Error('boom msg'))).rejects.toThrow(/boom/);
        await expect(Promise.reject(new Error('boom msg'))).rejects.toThrow('msg');
        await expect(Promise.reject('nope')).rejects.toBe('nope');
        let failed = false;
        try { await expect(Promise.resolve(1)).rejects.toBe(1); } catch (e) { failed = true; }
        expect(failed).toBe(true);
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
  assert.deepEqual(result.tests.map(t => t.status), ['passed', 'passed', 'passed', 'passed']);
});
