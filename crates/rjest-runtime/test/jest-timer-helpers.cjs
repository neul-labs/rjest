const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

test('fake timer inspection helpers work', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-timers-'));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);
  t.after(() => { fs.unlinkSync(worker); fs.rmdirSync(dir); });
  const request = {
    type: 'run',
    path: path.join(dir, 'timers.test.js'),
    code: `
      test('helpers', () => {
        jest.useFakeTimers();
        jest.setSystemTime(1000);
        let called = 0;
        setTimeout(() => { called++; }, 100);
        const interval = setInterval(() => { called++; }, 50);
        expect(jest.getTimerCount()).toBe(2);
        expect(jest.now()).toBe(1000);
        jest.advanceTimersToNextTimer();
        expect(called).toBe(1);
        expect(jest.now()).toBe(1050);
        jest.advanceTimersToNextTimer();
        expect(called).toBe(2);
        expect(jest.now()).toBe(1100);
        clearInterval(interval);
        expect(jest.getTimerCount()).toBe(0);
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
