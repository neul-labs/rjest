const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

test('jest.useFakeTimers honours now and doNotFake', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-fake-options-'));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  t.after(() => { fs.unlinkSync(worker); fs.rmdirSync(dir); });
  const request = {
    type: 'run',
    path: path.join(dir, 'fake-options.test.js'),
    code: `
      test('now and doNotFake', () => {
        jest.useFakeTimers({ now: 0 });
        expect(Date.now()).toBe(0);
        jest.useRealTimers();

        jest.useFakeTimers({ now: new Date('2024-01-01T00:00:00Z'), doNotFake: ['Date'] });
        const janFirst = new Date('2024-01-01T00:00:00Z').getTime();
        expect(Date.now()).not.toBe(janFirst);
        let called = 0;
        setTimeout(() => { called++; }, 10);
        jest.advanceTimersByTime(10);
        expect(called).toBe(1);
        jest.useRealTimers();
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
