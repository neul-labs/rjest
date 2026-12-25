const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

test('toMatchInlineSnapshot without a recorded snapshot fails', (t) => {
  // Keep the worker outside the project's node_modules lookup path.
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-inline-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);

  const request = {
    type: 'run',
    path: path.join(dir, 'inline.test.js'),
    code: `
      test('not recorded', () => expect('a').toMatchInlineSnapshot());
      test('same', () => expect('a').toMatchInlineSnapshot('a'));
      test('different', () => expect('a').toMatchInlineSnapshot('b'));
      test('empty', () => expect('').toMatchInlineSnapshot(''));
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
  assert.equal(result.passed, false);
  assert.deepEqual(result.tests.map((t) => t.status), ['failed', 'passed', 'failed', 'passed']);
  assert.equal(
    result.tests[0].error.message,
    'rjest does not write inline snapshots yet; run once with --fallback-to-jest -u to record it'
  );
  assert.match(result.tests[2].error.message, /Inline snapshot mismatch/);
});
