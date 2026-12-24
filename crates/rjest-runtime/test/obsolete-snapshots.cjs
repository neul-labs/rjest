const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

test('obsolete snapshots are reported and removed with update', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-obsolete-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  const file = path.join(dir, 'demo.test.js');
  const snapshot = path.join(dir, '__snapshots__', 'demo.test.js.snap');
  fs.mkdirSync(path.dirname(snapshot), { recursive: true });
  fs.writeFileSync(snapshot, '// Jest Snapshot v1, https://goo.gl/fbAQLP\n\n' +
    'exports[`kept 1`] = `1`;\n\nexports[`gone 1`] = `2`;\n\n');
  function run(update) {
    const request = {
      type: 'run',
      path: file,
      code: `test('kept', () => expect(1).toMatchSnapshot())`,
      config: { update_snapshots: update },
    };
    const child = spawnSync(process.execPath, [worker], {
      env: { ...process.env, CI: 'true', NODE_PATH: '' },
      input: JSON.stringify(request) + '\n',
      encoding: 'utf8',
    });
    assert.equal(child.status, 0, child.stderr);
    return JSON.parse(child.stdout);
  }
  let result = run(false);
  assert.equal(result.snapshot_summary.removed, 1);
  assert.match(fs.readFileSync(snapshot, 'utf8'), /gone 1/);
  result = run(true);
  assert.equal(result.snapshot_summary.removed, 1);
  assert.doesNotMatch(fs.readFileSync(snapshot, 'utf8'), /gone 1/);
});
