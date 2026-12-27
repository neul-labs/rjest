const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

test('config.test_timeout fails a slow test', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-timeout-'));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  t.after(() => {
    fs.unlinkSync(worker);
    fs.rmSync(dir, { recursive: true, force: true });
  });
  const code = `test('slow', async () => { await new Promise((r) => setTimeout(r, 200)); });`;
  const child = spawnSync(process.execPath, [worker], {
    env: { ...process.env, NODE_PATH: '' },
    input: JSON.stringify({
      type: 'run',
      path: path.join(dir, 'slow.test.js'),
      code,
      config: { test_timeout: 30 },
    }) + '\n',
    encoding: 'utf8',
    timeout: 10000,
  });
  assert.equal(child.status, 0, child.stderr);
  const result = JSON.parse(child.stdout);
  assert.equal(result.tests[0].status, 'failed');
});
