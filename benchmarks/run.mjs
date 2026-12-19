import { spawnSync } from 'node:child_process';
import { cpSync, existsSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { cpus, tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const [fixture = 'basic-ts', output = `${fixture}.json`] = process.argv.slice(2);
if (!['basic-ts', 'large-suite', 'monorepo'].includes(fixture)) {
  throw new Error('Usage: benchmarks/run.sh [basic-ts|large-suite|monorepo] [output.json]');
}

const root = fileURLToPath(new URL('../', import.meta.url));
const fixtures = join(root, 'tests/fixtures');
const source = join(fixtures, fixture);
// The monorepo has only Jest configs. Reuse the same pinned Jest as basic-ts.
const modules = join(fixture === 'monorepo' ? join(fixtures, 'basic-ts') : source, 'node_modules');
const jest = join(modules, '.bin/jest');
const rjest = resolve(process.env.CARGO_TARGET_DIR || join(root, 'target'), 'release/jest');
const work = mkdtempSync(join(tmpdir(), 'rj-'));
const env = {
  ...process.env, CI: 'true', NO_COLOR: '1', npm_config_offline: 'true',
  HOME: work, XDG_RUNTIME_DIR: work, XDG_CACHE_HOME: work, TMPDIR: work,
  RJEST: rjest, JEST: jest, RJEST_MAX_WORKERS: '1', RAYON_NUM_THREADS: '1',
};
delete env.RJEST_FALLBACK;
delete env.FORCE_COLOR;

function run(command, args, optional = false) {
  const result = spawnSync(command, args, { env, cwd: work, encoding: 'utf8' });
  if (optional && result.error?.code === 'ENOENT') {
    console.log(`Skipping ${command}: not installed`);
    return null;
  }
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${command} ${args.join(' ')} failed\n${result.stderr || result.stdout}`);
  return result.stdout.trim();
}

// Keep the checked-in tests intact. basic-ts stores both rjest and Jest snapshots
// in one file. Jest CI rejects obsolete keys and Vitest uses a different separator.
function stage(runner) {
  const dir = join(work, runner);
  cpSync(source, dir, { recursive: true, filter: path => path !== join(source, 'node_modules') });
  if (runner === 'jest') symlinkSync(modules, join(dir, 'node_modules'), 'dir');
  if (fixture === 'basic-ts' && runner !== 'rjest') {
    const file = join(dir, 'src/__snapshots__/snapshot.test.ts.snap');
    let snapshots = readFileSync(file, 'utf8').split('\n\n')
      .filter(entry => !entry.startsWith('exports[`Snapshots > ')).join('\n\n');
    if (runner === 'vitest') {
      snapshots = snapshots.replaceAll('exports[`Snapshots ', 'exports[`Snapshots > ');
      writeFileSync(join(dir, 'vitest.config.mjs'), "export default { test: { setupFiles: ['./setup.js'] } };\n");
      writeFileSync(join(dir, 'setup.js'), 'globalThis.jest = vi;\n');
    }
    writeFileSync(file, snapshots);
  }
}

// Wake the daemon's blocking receive after it acknowledges shutdown. A forced
// socket removal alone can leave a worker pool alive between cold samples.
const stop = `
  "$RJEST" --daemon-stop >stop.log &
  pid=$!
  sleep 0.15
  "$RJEST" --daemon-health >/dev/null 2>&1 || :
  wait "$pid" && grep -Eq '^(Daemon stopped|Daemon is not running)$' stop.log
`;

function benchmark() {
  const versions = {
    node: process.version, jest: run(jest, ['--version']),
    vitest: run('vitest', ['--version'], true), bun: run('bun', ['--version'], true),
    hyperfine: run('hyperfine', ['--version']),
  };
  stage('rjest');
  stage('jest');
  const runners = [
    ['rjest cold', 'cd rjest && "$RJEST" --runInBand', '--json', stop],
    ['rjest warm', 'cd rjest && "$RJEST" --runInBand', '--json'],
    ['Jest warm', 'cd jest && "$JEST" --runInBand --watchman=false', '--json'],
    ['Jest no cache', 'cd jest && "$JEST" --runInBand --watchman=false --no-cache', '--json'],
  ];
  if (versions.vitest) {
    stage('vitest');
    runners.push(['Vitest', 'cd vitest && vitest run --globals --maxWorkers=1', '--reporter=json']);
  }
  if (versions.bun) runners.push(['Bun', 'cd jest && bun test', '2>&1']);

  const args = ['--warmup', '1', '--runs', '5', '--export-json', 'times.json'];
  let tests;
  for (const [name, command, report, prepare = ':'] of runners) {
    const text = run('sh', ['-c', `${command} ${report}`]);
    const result = name === 'Bun' ? null : JSON.parse(text);
    const count = result ? result.num_passed_tests ?? result.numPassedTests
      : Number(text.match(/^\s*(\d+) pass\s*$/m)?.[1]);
    if (!Number.isInteger(count) || count < 1 || (tests !== undefined && count !== tests)) {
      throw new Error(`${name} passed ${count} tests, expected ${tests ?? 'a positive count'}`);
    }
    tests = count;
    console.log(`${name}: ${tests} passed`);
    args.push('--command-name', name, '--prepare', prepare, command);
  }

  run('hyperfine', args);
  const timings = JSON.parse(readFileSync(join(work, 'times.json'), 'utf8'));
  const cpu = cpus();
  const data = { fixture, tests, versions, cpu: cpu[0].model, cores: cpu.length, ...timings };
  writeFileSync(output, JSON.stringify(data, null, 2) + '\n');
  console.log(`Wrote ${output}`);
}

try {
  benchmark();
} finally {
  if (existsSync(join(work, `rjest-${process.getuid()}.sock`))) run('sh', ['-c', stop]);
  rmSync(work, { recursive: true, force: true });
}
