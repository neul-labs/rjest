const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

test('failing assertions report their source location', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-loc-'));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  t.after(() => { fs.unlinkSync(worker); fs.rmdirSync(dir); });
  const testPath = path.join(dir, 'loc.test.js');
  const request = {
    type: 'run',
    path: testPath,
    code: `
      test('fails', () => {
        expect(1).toBe(2);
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
  const location = result.tests[0].error.location;
  assert.equal(location.file, testPath);
  assert.ok(location.line >= 2);
  assert.equal(typeof location.column, 'number');
});
