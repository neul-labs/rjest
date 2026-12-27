const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

function run(code, config, t, prefix) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  t.after(() => { fs.unlinkSync(worker); fs.rmdirSync(dir); });
  return spawnSync(process.execPath, [worker], {
    env: { ...process.env, NODE_PATH: '' },
    input: JSON.stringify({ type: 'run', path: path.join(dir, 'silent.test.js'), code, config }) + '\n',
    encoding: 'utf8',
  });
}

test('config.silent hides console output from tests', (t) => {
  const code = `test('logs', () => { console.log('leaky-output'); expect(1).toBe(1); });`;
  const silent = run(code, { silent: true }, t, 'rjest-silent-');
  const result = JSON.parse(silent.stdout);
  assert.deepEqual(result.tests.map(x => x.status), ['passed']);
  assert.ok(!silent.stdout.includes('leaky-output'));
});
