const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

function runWorker(code, t, prefix) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  t.after(() => { fs.unlinkSync(worker); fs.rmdirSync(dir); });
  const request = { type: 'run', path: path.join(dir, 'each.test.js'), code, config: {} };
  return spawnSync(process.execPath, [worker], {
    env: { ...process.env, NODE_PATH: '' },
    input: JSON.stringify(request) + '\n',
    encoding: 'utf8',
  });
}

test('test.each accepts a tagged template table', (t) => {
  const child = runWorker(`
    test.each\`
      a    | b    | expected
      \${1} | \${1} | \${2}
      \${2} | \${2} | \${4}
    \`('$a + $b', ({ a, b, expected }) => {
      expect(a + b).toBe(expected);
    });
  `, t, 'rjest-each-');
  assert.equal(child.status, 0, child.stderr);
  const result = JSON.parse(child.stdout);
  assert.deepEqual(result.tests.map(x => x.name), ['1 + 1', '2 + 2']);
  assert.deepEqual(result.tests.map(x => x.status), ['passed', 'passed']);
});

test('test.each tagged template rejects a short row', (t) => {
  const child = runWorker(`
    test.each\`
      a | b | expected
      \${1} | \${1}
    \`('$a + $b', ({ a, b, expected }) => {
      expect(a + b).toBe(expected);
    });
  `, t, 'rjest-each-error-');
  const result = JSON.parse(child.stdout);
  assert.equal(result.passed, false);
  assert.match(result.tests[0].error.message, /Not enough arguments supplied for given headings: a \| b \| expected/);
});
