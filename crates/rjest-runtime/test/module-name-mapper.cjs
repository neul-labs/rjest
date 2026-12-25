const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

test('moduleNameMapper maps the whole module path', (t) => {
  // Keep the worker outside the project's node_modules lookup path.
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-mapper-'));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  fs.writeFileSync(path.join(dir, 'stub.js'), 'module.exports = { stub: true };\n');
  fs.mkdirSync(path.join(dir, 'src'));
  fs.writeFileSync(path.join(dir, 'src', 'util.js'), 'module.exports = { util: "ok" };\n');
  t.after(() => {
    fs.rmSync(dir, { recursive: true, force: true });
  });

  const request = {
    type: 'run',
    path: path.join(dir, 'mapper.test.js'),
    code: `
      test('css stub replaces the whole path', () => {
        expect(require('./styles.css')).toEqual({ stub: true });
      });
      test('capture group substitution with rootDir', () => {
        expect(require('@/util').util).toBe('ok');
      });
    `,
    config: {
      root_dir: dir,
      module_name_mapper: {
        '\\.(css|less)$': '<rootDir>/stub.js',
        '^@/(.*)$': '<rootDir>/src/$1',
      },
    },
  };
  const child = spawnSync(process.execPath, [worker], {
    env: { ...process.env, NODE_PATH: '' },
    input: JSON.stringify(request) + '\n',
    encoding: 'utf8',
  });
  assert.equal(child.status, 0, child.stderr);
  const result = JSON.parse(child.stdout);
  assert.equal(result.type, 'result');
  assert.deepEqual(result.tests.map(t => t.status), ['passed', 'passed']);
  assert.equal(result.passed, true);
});
