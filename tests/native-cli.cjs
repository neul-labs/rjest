'use strict';
const assert = require('node:assert/strict');
const { spawn, spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');
const { setTimeout: delay } = require('node:timers/promises');
const { createInterface } = require('node:readline');

const bin = process.env.RJEST_BIN_DIR || path.resolve(__dirname, '../target/release');
const exe = (name) => path.join(bin, name + (process.platform === 'win32' ? '.exe' : ''));

test(
  'native CLI uses isolated configs, shards, coverage and live edits',
  { timeout: 120000 },
  async (t) => {
    const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'runner-cli-'));
    const root = path.join(temp, 'project');
    const write = (file, body) => {
      fs.mkdirSync(path.dirname(path.join(root, file)), { recursive: true });
      fs.writeFileSync(path.join(root, file), body);
    };
    write('package.json', '{}');
    fs.symlinkSync(path.resolve('node_modules'), path.join(root, 'node_modules'), 'junction');
    const options = {
      cwd: root,
      windowsHide: true,
      encoding: 'utf8',
      env: {
        ...process.env,
        CI: '',
        RJEST_NATIVE_WORKER: '1',
        RJEST_FALLBACK: '0',
        RJEST_SOCKET:
          process.platform === 'win32'
            ? '\\\\.\\pipe\\' + path.basename(temp)
            : path.join(temp, 'cli.sock'),
        RJEST_CACHE_DIR: path.join(temp, 'cache'),
        RJEST_MAX_WORKERS: '2',
      },
    };
    const cli = (...args) => spawnSync(exe('jest'), args, { ...options, timeout: 30000 });
    const daemon = spawn(exe('jestd'), [], { ...options, stdio: 'ignore' });
    let watch;
    t.after(async () => {
      if (watch) watch.kill();
      cli('--daemon-stop');
      if (daemon.exitCode === null) daemon.kill();
      await delay(150);
      fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
    });
    for (let i = 0; !cli('--daemon-status').stdout?.includes('Uptime:'); i++) {
      assert.ok(i < 100, 'daemon did not start');
      await delay(100);
    }
    function run(status, ...args) {
      const result = cli('--json', ...args);
      assert.equal(result.status, status, result.stderr + result.stdout.slice(0, 1000));
      const data = JSON.parse(result.stdout);
      assert.equal(data.success, status === 0);
      return data;
    }
    const config = (pattern) => ({
      rootDir: '.',
      roots: ['<rootDir>/tests'],
      testMatch: ['<rootDir>/tests/' + pattern],
    });
    const defaults = config('*.test.ts');
    write('jest.config.json', JSON.stringify(defaults));
    write('src/value.ts', 'export function read(x: boolean) { return x ? 7 : 9; }');
    write('src/unseen.ts', 'export const unused = 1;');
    const a = "import {read} from '../src/value'; test('first', () => expect(read(true)).toBe(7));";
    write('tests/a.test.ts', a);
    write(
      'tests/b.test.ts',
      "import {read} from '../src/value'; test('second', () => expect(read(false)).toBe(9));",
    );
    write('tests/extra.spec.ts', "test('alternate', () => expect(process.env.CI).toBe('true'));");
    write(
      'alternate.mjs',
      'export default async () => ' + '(' + JSON.stringify(config('*.spec.ts')) + ')',
    );
    assert.equal(run(0, '--ci', '-c', 'alternate.mjs').num_passed_tests, 1);
    assert.equal(run(0).num_passed_tests, 2);
    assert.notEqual(cli('-c', 'missing.cjs').status, 0);
    assert.notEqual(cli('--ci', '--watch').status, 0);
    write('subset.cjs', "module.exports = require('./settings.json')");
    write('settings.json', JSON.stringify(config('b.test.ts')));
    assert.equal(run(0, '--config', 'subset.cjs').test_results[0].tests[0].name, 'second');
    write('settings.json', JSON.stringify(config('a.test.ts')));
    assert.equal(run(0, '--config', 'subset.cjs').test_results[0].tests[0].name, 'first');
    write('invalid.cjs', 'throw Error("broken config")');
    assert.match(cli('-c', 'invalid.cjs').stderr, /broken config/);
    const split = [1, 2].flatMap((n) =>
      run(0, '--shard=' + n + '/2').test_results.map((f) => path.basename(f.path)),
    );
    assert.deepEqual(split.sort(), ['a.test.ts', 'b.test.ts']);
    assert.equal(run(0, '--testPathPatterns', 'a\\.test').num_passed_tests, 1);
    assert.equal(run(0, '--runInBand', '--runTestsByPath', 'tests/b.test.ts').num_passed_tests, 1);
    const reports = {
      ...defaults,
      collectCoverageFrom: ['src/**/*.ts'],
      coverageDirectory: '<rootDir>/out',
      coverageReporters: ['json', 'json-summary', 'lcov', 'text'],
      coverageThreshold: { global: { lines: 100 } },
    };
    write('report.json', JSON.stringify(reports));
    const failed = run(1, '--ci', '--config=report.json', '--coverage', '--maxWorkers=2');
    assert.equal(failed.num_passed_tests, 2);
    assert.match(failed.coverage_report, /threshold 100 missed/);
    const report = JSON.parse(fs.readFileSync(path.join(root, 'out/coverage-final.json')));
    const value = report[path.join(fs.realpathSync.native(root), 'src/value.ts')];
    assert.deepEqual(Object.values(value.b), [[1, 1]]);
    assert.deepEqual(Object.values(value.f), [2]);
    assert.match(fs.readFileSync(path.join(root, 'out/lcov.info'), 'utf8'), /unseen\.ts/);
    reports.coverageThreshold.global.lines = -1;
    write('report.json', JSON.stringify(reports));
    assert.equal(run(0, '--config=report.json', '--coverage', '--runInBand').num_passed_tests, 2);
    assert.equal(run(0).coverage_report, undefined);
    for (const mode of ['--watch', '--watchAll']) {
      watch = spawn(exe('jest'), [mode, '--json', '--config', 'jest.config.json'], {
        ...options,
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      let errors = '';
      watch.stderr.on('data', (data) => {
        errors += data;
      });
      const lines = createInterface({ input: watch.stdout })[Symbol.asyncIterator]();
      async function readRun() {
        const result = [];
        for (;;) {
          const { value, done } = await lines.next();
          assert.equal(done, false, errors);
          result.push(value);
          if (value === '}') return JSON.parse(result.join('\n'));
        }
      }
      assert.equal((await readRun()).num_passed_tests, 2);
      write('tests/a.test.ts', a.replace('toBe(7)', 'toBe(8)'));
      const bad = await readRun();
      assert.equal(bad.num_failed_tests, 1);
      assert.equal(bad.num_passed_tests, mode === '--watchAll' ? 1 : 0);
      write('src/value.ts', 'export function read(x: boolean) { return x ? 8 : 9; }');
      assert.equal((await readRun()).num_passed_tests, 2);
      write('jest.config.json', '{');
      const deadline = Date.now() + 10000;
      while (!errors.includes('Watch error') && Date.now() < deadline) await delay(50);
      assert.match(errors, /Watch error/);
      write('jest.config.json', JSON.stringify(config('b.test.ts')));
      assert.equal((await readRun()).num_passed_tests, 1);
      watch.kill();
      await delay(150);
      write('tests/a.test.ts', a);
      write('src/value.ts', 'export function read(x: boolean) { return x ? 7 : 9; }');
      write('jest.config.json', JSON.stringify(defaults));
    }
  },
);
