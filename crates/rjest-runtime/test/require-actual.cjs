const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

test('jest.requireActual and jest.requireMock work in partial mocks', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-require-actual-'));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  fs.writeFileSync(path.join(dir, 'api.js'), `module.exports = { real: () => 'real', other: 1 };`);
  t.after(() => {
    fs.unlinkSync(path.join(dir, 'api.js'));
    fs.unlinkSync(worker);
    fs.rmdirSync(dir);
  });
  const request = {
    type: 'run',
    path: path.join(dir, 'partial.test.js'),
    code: `
      jest.mock('./api', () => ({
        ...jest.requireActual('./api'),
        real: jest.fn(() => 'mocked'),
      }));
      const api = require('./api');

      test('partial mock', () => {
        expect(api.real()).toBe('mocked');
        expect(api.other).toBe(1);
        expect(jest.requireMock('./api').other).toBe(1);
      });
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
  assert.deepEqual(result.tests.map(t => t.status), ['passed']);
});
