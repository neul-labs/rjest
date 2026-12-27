const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

test('config.ci fails on a missing snapshot instead of writing it', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-ci-'));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  t.after(() => {
    fs.unlinkSync(worker);
    fs.rmSync(dir, { recursive: true, force: true });
  });
  const code = `test('snap', () => expect({ a: 1 }).toMatchSnapshot());`;
  const run = (config) => {
    const child = spawnSync(process.execPath, [worker], {
      env: { ...process.env, NODE_PATH: '', CI: '' },
      input: JSON.stringify({ type: 'run', path: path.join(dir, 'demo.test.js'), code, config }) + '\n',
      encoding: 'utf8',
    });
    assert.equal(child.status, 0, child.stderr);
    return JSON.parse(child.stdout);
  };
  const result = run({ ci: true });
  assert.equal(result.passed, false);
  assert.equal(result.snapshot_summary.added, 0);
  assert.equal(result.snapshot_summary.unmatched, 1);
  assert.equal(fs.existsSync(path.join(dir, '__snapshots__', 'demo.test.js.snap')), false);
});
