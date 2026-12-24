const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

test('fallback expect supports extend and assertion counts', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-extend-'));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  t.after(() => { fs.unlinkSync(worker); fs.rmdirSync(dir); });
  const request = {
    type: 'run',
    path: path.join(dir, 'extend.test.js'),
    code: `
      expect.extend({
        toBeWithinRange(received, floor, ceiling) {
          return {
            pass: received >= floor && received <= ceiling,
            message: () => 'out of range',
          };
        },
      });
      test('custom matcher', () => {
        expect(5).toBeWithinRange(1, 10);
        expect(15).not.toBeWithinRange(1, 10);
        expect.assertions(2);
      });
      test('assertion count fails', () => {
        expect.assertions(2);
        expect(1).toBe(1);
      });
      test('has assertions fails', () => {
        expect.hasAssertions();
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
  assert.deepEqual(result.tests.map(t => t.status), ['passed', 'failed', 'failed']);
});
