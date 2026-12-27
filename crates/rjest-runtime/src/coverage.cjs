'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { dependencies } = require('./modules.cjs');

const variable = '__rjestCoverage__';
const slash = (file) => file.split(path.sep).join('/');
const read = (file) => JSON.parse(fs.readFileSync(file, 'utf8'));

function collector(config, load) {
  const { globsToMatcher } = load('jest-util');
  const { createInstrumenter } = load('istanbul-lib-instrument');
  const root = config.rootDir;
  const patterns = config.collectCoverageFrom || [];
  const selected = globsToMatcher(patterns.map((p) => p.replace('<rootDir>/', '')));
  const tests = globsToMatcher(config.testMatch);
  const regexes = config.testRegex.map((p) => new RegExp(p));
  const setup = new Set(
    [...config.setupFiles, ...config.setupFilesAfterEnv].map((p) => path.resolve(root, p)),
  );
  const ignore = config.coveragePathIgnorePatterns.map(
    (p) =>
      new RegExp(p.replace(/<rootDir>/g, () => slash(root).replace(/[.*+?^${}()|[\]\\]/g, '\\$&'))),
  );
  function includes(file) {
    const name = slash(file);
    const relative = slash(path.relative(root, file));
    return (
      /\.[cm]?[jt]sx?$/.test(name) &&
      !/\.d\.[cm]?ts$/.test(name) &&
      !relative.startsWith('../') &&
      !path.isAbsolute(relative) &&
      !name.includes('/node_modules/') &&
      !setup.has(file) &&
      !tests(name) &&
      !regexes.some((re) => re.test(name)) &&
      !ignore.some((re) => re.test(name)) &&
      (!patterns.length || selected(relative))
    );
  }
  function instrument(file, source) {
    const plugins = ['decorators-legacy', 'classProperties', 'explicitResourceManagement'];
    if (/\.[cm]?tsx?$/.test(file)) plugins.push('typescript');
    if (/\.[jt]sx$/.test(file)) plugins.push('jsx');
    const tool = createInstrumenter({
      coverageVariable: variable,
      esModules: true,
      parserPlugins: plugins,
      preserveComments: true,
      produceSourceMap: false,
    });
    const code = tool.instrumentSync(source, file);
    return { code, empty: tool.lastFileCoverage() };
  }
  return { includes, instrument };
}

// Keep compiled functions for this run only. Each suite gets fresh counters.
// Persist each location map once per worker, then append only counter values.
let run;
function start(dir, load) {
  if (run?.dir !== dir) {
    const config = read(path.join(dir, 'config.json'));
    run = { dir, ...collector(config, load), functions: new Map(), written: new Set() };
  }
  const old = Object.getOwnPropertyDescriptor(globalThis, variable);
  const counts = Object.create(null);
  Object.defineProperty(globalThis, variable, {
    value: counts,
    configurable: true,
    writable: true,
  });
  return {
    includes: run.includes,
    compile(file, transform, compileSource) {
      const source = fs.readFileSync(file, 'utf8');
      const cached = run.functions.get(file);
      if (cached?.source === source) return cached.fn;
      const { code } = run.instrument(file, source);
      const fn = compileSource(transform(file, code), file);
      run.functions.set(file, { source, fn });
      return fn;
    },
    finish() {
      if (old) Object.defineProperty(globalThis, variable, old);
      else delete globalThis[variable];
      const records = [];
      for (const data of Object.values(counts)) {
        const { path: file, s, f, b, hash } = data;
        const key = file + ':' + hash;
        records.push(run.written.has(key) ? { path: file, s, f, b } : data);
        run.written.add(key);
      }
      fs.appendFileSync(path.join(dir, process.pid + '.jsonl'), JSON.stringify(records) + '\n');
    },
  };
}

function checkThresholds(map, config, load) {
  const thresholds = config.coverageThreshold;
  if (!thresholds) return;
  const { globsToMatcher } = load('jest-util');
  const { createCoverageMap } = load('istanbul-lib-coverage');
  const remaining = new Set(map.files());
  function check(name, files, limits) {
    if (!files.length) throw Error('No coverage data for ' + name);
    const group = createCoverageMap({});
    for (const file of files) group.addFileCoverage(map.fileCoverageFor(file));
    const summary = group.getCoverageSummary();
    for (const [metric, limit] of Object.entries(limits)) {
      if (
        !['lines', 'statements', 'branches', 'functions'].includes(metric) ||
        !Number.isFinite(limit)
      )
        throw Error('Invalid coverage threshold for ' + metric);
      const { total, covered, pct } = summary[metric];
      if (limit < 0 ? total - covered > -limit : pct < limit) {
        console.error(
          name +
            ' ' +
            metric +
            ' coverage threshold ' +
            limit +
            ' missed (' +
            pct +
            '%, ' +
            (total - covered) +
            ' uncovered)',
        );
        process.exitCode = 1;
      }
    }
  }
  for (const [pattern, limits] of Object.entries(thresholds)) {
    if (pattern === 'global') continue;
    const target = slash(
      path.resolve(config.rootDir, pattern.replace('<rootDir>', config.rootDir)),
    );
    const matches = globsToMatcher([target]);
    const files = map
      .files()
      .filter((file) => matches(slash(file)) || slash(file).startsWith(target + '/'));
    for (const file of files) remaining.delete(file);
    if (files.length && /[*?{[]/.test(pattern)) {
      for (const file of files) check(file, [file], limits);
    } else check(pattern, files, limits);
  }
  if (thresholds.global)
    check('global', remaining.size ? [...remaining] : map.files(), thresholds.global);
}

async function report(dir) {
  const config = read(path.join(dir, 'config.json'));
  const load = dependencies(config.rootDir);
  const map = load('istanbul-lib-coverage').createCoverageMap({});
  const { createInterface } = require('node:readline');
  for (const file of fs.readdirSync(dir).filter((name) => name.endsWith('.jsonl'))) {
    const lines = createInterface({
      input: fs.createReadStream(path.join(dir, file)),
      crlfDelay: Infinity,
    });
    for await (const line of lines) {
      for (const data of JSON.parse(line)) {
        if (data.statementMap) map.addFileCoverage(data);
        else {
          const previous = map.fileCoverageFor(data.path).toJSON();
          map.addFileCoverage({ ...previous, ...data });
        }
      }
    }
  }
  // Instrument missing files without evaluating application code.
  if (config.collectCoverageFrom?.length) {
    const { includes, instrument } = collector(config, load);
    const seen = new Set(map.files());
    function visit(dir) {
      for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
        const file = path.join(dir, entry.name);
        if (entry.isDirectory()) {
          if (!['node_modules', '.git'].includes(entry.name) && file !== config.coverageDirectory)
            visit(file);
        } else if (entry.isFile() && !seen.has(file) && includes(file)) {
          const { empty } = instrument(file, fs.readFileSync(file, 'utf8'));
          if (empty) map.addFileCoverage(empty);
        }
      }
    }
    visit(config.rootDir);
  }
  const context = load('istanbul-lib-report').createContext({
    dir: config.coverageDirectory,
    coverageMap: map,
  });
  const reports = load('istanbul-reports');
  for (const entry of config.coverageReporters) {
    const [name, options] = Array.isArray(entry) ? entry : [entry];
    reports.create(name, options).execute(context);
  }
  checkThresholds(map, config, load);
}

module.exports = { start };
if (require.main === module)
  report(process.argv[2]).catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
