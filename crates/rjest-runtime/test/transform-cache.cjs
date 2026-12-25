const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

test('a warm worker uses the new code of an edited TypeScript module', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-transform-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  const module = path.join(dir, 'answer.ts');
  // Both versions start with the same lines; only line 5 differs.
  const source = (value) =>
    `// The answer to everything\n\nmodule.exports = {\n  name: 'answer',\n  value: ${value},\n};\n`;
  fs.writeFileSync(module, source(1));

  // The first test file edits the module, the second one requires it again in the same worker.
  const run = (name, code) =>
    JSON.stringify({ type: 'run', path: path.join(dir, name), code, config: {} }) + '\n';
  const child = spawnSync(process.execPath, [worker], {
    // Without npx on the PATH the worker strips types itself, which is enough here.
    env: { ...process.env, NODE_PATH: '', PATH: '' },
    input:
      run(
        'first.test.js',
        `test('old', () => expect(require('./answer').value).toBe(1));
        require('fs').writeFileSync(${JSON.stringify(module)}, ${JSON.stringify(source(2))});`
      ) + run('second.test.js', `test('new', () => expect(require('./answer').value).toBe(2));`),
    encoding: 'utf8',
  });
  assert.equal(child.status, 0, child.stderr);
  const results = child.stdout.trim().split('\n').map((line) => JSON.parse(line));
  assert.deepEqual(
    results.map((result) => result.tests.map((t) => [t.name, t.status, t.error?.message])),
    [[['old', 'passed', undefined]], [['new', 'passed', undefined]]]
  );
});
