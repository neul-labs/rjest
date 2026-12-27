const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

test('worker resolves expect from the project and registers snapshot matchers', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-expect-resolve-'));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  fs.mkdirSync(path.join(dir, 'node_modules', 'expect'), { recursive: true });
  fs.writeFileSync(path.join(dir, 'package.json'), '{"name":"fixture"}');
  fs.writeFileSync(
    path.join(dir, 'node_modules', 'expect', 'index.js'),
    `function expect(actual) {
      return {
        toBe(expected) {
          if (actual !== expected) throw new Error('custom expect: ' + actual + ' !== ' + expected);
        },
      };
    }
    expect.extended = {};
    expect.extend = (matchers) => {
      Object.assign(expect.extended, matchers);
    };
    module.exports = expect;`
  );
  t.after(() => {
    fs.rmSync(dir, { recursive: true, force: true });
  });
  const request = {
    type: 'run',
    path: path.join(dir, 'project.test.js'),
    code: `
      test('uses the project expect', () => {
        expect(1).toBe(1);
        expect(typeof expect.extended.toMatchSnapshot).toBe('function');
        expect(typeof expect.extended.toMatchInlineSnapshot).toBe('function');
      });
    `,
    config: { root_dir: dir },
  };
  const child = spawnSync(process.execPath, [worker], {
    env: { ...process.env, NODE_PATH: '' },
    input: JSON.stringify(request) + '\n',
    encoding: 'utf8',
  });
  assert.equal(child.status, 0, child.stderr);
  const result = JSON.parse(child.stdout);
  assert.deepEqual(result.tests.map(t => t.status), ['passed']);
});
