const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

for (const phase of ['setup_files', 'setup_files_after_env']) {
  test(`${phase} errors fail the file without executing its tests`, (t) => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-setup-'));
    const worker = path.join(dir, 'worker.cjs');
    const broken = path.join(dir, 'broken.js');
    const working = path.join(dir, 'working.js');
    fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
    fs.writeFileSync(broken, "throw new Error('setup exploded');");
    fs.writeFileSync(working, 'global.ready = true;');
    t.after(() => {
      for (const file of [worker, broken, working]) fs.unlinkSync(file);
      fs.rmdirSync(dir);
    });

    const requests = [
      {
        type: 'run',
        path: path.join(dir, 'first.test.js'),
        config: { [phase]: [broken] },
        code: "test('must not run', () => { global.ran = true; });",
      },
      {
        type: 'run',
        path: path.join(dir, 'next.test.js'),
        config: { [phase]: [working] },
        code: `test('next file', () => {
          expect(global.ran).toBe(undefined);
          expect(global.ready).toBe(true);
        });`,
      },
    ];
    const child = spawnSync(process.execPath, [worker], {
      env: { ...process.env, NODE_PATH: '' },
      input: requests.map((request) => JSON.stringify(request)).join('\n') + '\n',
      encoding: 'utf8',
    });
    assert.equal(child.status, 0, child.stderr);
    const [first, next] = child.stdout.trim().split('\n').map((line) => JSON.parse(line));
    assert.equal(first.type, 'result');
    assert.equal(first.passed, false);
    assert.equal(first.tests.length, 1);
    assert.equal(first.tests[0].name, 'Test file execution');
    assert.equal(first.tests[0].status, 'failed');
    assert.ok(first.tests[0].error.message.includes(broken));
    assert.match(first.tests[0].error.message, /setup exploded/);
    assert.equal(next.tests[0].status, 'passed');
  });
}
