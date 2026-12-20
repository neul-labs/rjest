const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const test = require('node:test');

function fixture(t) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-snap-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  // Use the standalone worker's built-in snapshot matcher even in a checkout with expect installed.
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  const file = path.join(dir, 'demo.test.js');
  const snapshot = path.join(dir, '__snapshots__', 'demo.test.js.snap');
  function run(value, update = false, title = 'code') {
    const request = {
      type: 'run',
      path: file,
      code: `test(${JSON.stringify(title)}, () => expect(${JSON.stringify(value)}).toMatchSnapshot())`,
      config: { update_snapshots: update },
    };
    const child = spawnSync(process.execPath, [worker], {
      env: { ...process.env, CI: 'true', NODE_PATH: '' },
      input: JSON.stringify(request) + '\n',
      encoding: 'utf8',
    });
    assert.equal(child.status, 0, child.stderr);
    const result = JSON.parse(child.stdout);
    assert.equal(result.type, 'result');
    return result;
  }
  return { run, read: () => fs.readFileSync(snapshot, 'utf8') };
}

test('an escaped backtick before a semicolon does not truncate a snapshot', (t) => {
  const { run, read } = fixture(t);
  const source = 'const label = `hello`;';
  assert.equal(run(source, true).snapshot_summary.added, 1);
  const original = read();
  assert.equal(run('const label = `hello\\').passed, false);
  assert.equal(run(source).snapshot_summary.matched, 1);
  assert.equal(read(), original);
});

test('snapshot keys retain their literal backslashes', (t) => {
  const { run, read } = fixture(t);
  const title = 'UNC \\\\share';
  const text = 'path\\file \${name}';
  assert.equal(run(text, true, title).snapshot_summary.added, 1);
  assert.ok(read().includes('exports[`UNC \\\\share 1`]'));
  assert.equal(run(text, false, title).snapshot_summary.matched, 1);
  assert.equal(run(text, false, 'UNC \\share').passed, false);
});
