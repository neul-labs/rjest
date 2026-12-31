#!/usr/bin/env node
/**
 * Load and normalize Jest configuration for a project.
 * Outputs JSON to stdout for the Rust daemon to parse.
 *
 * Usage: node load-config.js [project-root] [config-file]
 */

const path = require('path');

const fs = require('node:fs');
const { pathToFileURL } = require('node:url');

async function loadConfig(projectRoot, selected) {
  // Preserve the installed Jest loader for the legacy worker.
  if (!selected && process.env.RJEST_NATIVE_WORKER !== '1') {
    try {
      const { readConfig } = require('jest-config');
      const { projectConfig, globalConfig } = await readConfig({}, projectRoot);
      const result = normalizeConfig(projectConfig, globalConfig, projectRoot);
      result.configFiles = [
        projectConfig.configPath,
        path.join(projectRoot, 'package.json'),
      ].filter(Boolean);
      return result;
    } catch {
      // Projects without jest-config can use the built-in loader below.
    }
  }
  const candidates = ['js', 'ts', 'mjs', 'cjs', 'cts', 'mts', 'json'].map((ext) =>
    path.join(projectRoot, 'jest.config.' + ext),
  );
  const pkg = path.join(projectRoot, 'package.json');
  const file = selected
    ? path.resolve(projectRoot, selected)
    : candidates.find((p) => fs.existsSync(p));
  let config = {};
  if (file) {
    if (path.basename(file) === 'package.json') {
      config = JSON.parse(fs.readFileSync(file, 'utf8')).jest;
    } else if (file.endsWith('.json')) {
      config = JSON.parse(fs.readFileSync(file, 'utf8'));
    } else {
      const loaded = await import(pathToFileURL(file).href);
      config = loaded.default ?? loaded;
      if (config?.__esModule && config.default) config = config.default;
      if (typeof config === 'function') config = await config();
    }
    if (!config || typeof config !== 'object' || Array.isArray(config))
      throw new Error('Invalid Jest configuration in ' + file);
  } else if (fs.existsSync(pkg)) {
    config = JSON.parse(fs.readFileSync(pkg, 'utf8')).jest ?? {};
  }
  const normalized = normalizeConfig(config, config, file ? path.dirname(file) : projectRoot);
  if (
    process.env.RJEST_NATIVE_WORKER === '1' &&
    !['node', 'jest-environment-node'].includes(normalized.testEnvironment)
  )
    throw new Error('Unsupported native test environment: ' + normalized.testEnvironment);
  normalized.configFiles = [
    ...new Set([
      ...(selected ? [file] : [...candidates, pkg]),
      ...Object.keys(require.cache).filter((p) => !p.split(path.sep).includes('node_modules')),
    ]),
  ];
  return normalized;
}

// Jest's bail is a boolean or the number of failed test suites to stop after;
// the daemon wants the number (0 = run everything).
function normalizeBail(bail) {
  if (bail === true) {
    return 1;
  }
  const count = Number(bail);
  return Number.isInteger(count) && count > 0 ? count : 0;
}

function normalizeConfig(projectConfig, globalConfig, projectRoot) {
  // jest-config returns ordered tuples. Hand-loaded configs use objects.
  const mapper = projectConfig.moduleNameMapper || {};
  const transforms = projectConfig.transform;
  const rootDir = path.resolve(projectRoot, projectConfig.rootDir || '.');
  // Extract the fields we care about
  const normalized = {
    rootDir,
    roots: projectConfig.roots || ['<rootDir>'],
    testMatch:
      projectConfig.testMatch ||
      (projectConfig.testRegex
        ? []
        : ['**/__tests__/**/*.[jt]s?(x)', '**/?(*.)+(spec|test).[jt]s?(x)']),
    testRegex: [projectConfig.testRegex ?? []].flat(),
    testPathIgnorePatterns: projectConfig.testPathIgnorePatterns || ['/node_modules/'],
    moduleFileExtensions: projectConfig.moduleFileExtensions || [
      'js',
      'jsx',
      'ts',
      'tsx',
      'json',
      'node',
    ],
    moduleNameMapper: Array.isArray(mapper) ? Object.fromEntries(mapper) : mapper,
    moduleDirectories: projectConfig.moduleDirectories || ['node_modules'],
    modulePaths: projectConfig.modulePaths || [],
    transform: Array.isArray(transforms)
      ? Object.fromEntries(
          transforms.map(([pattern, file, options]) => [
            pattern,
            options === undefined ? file : [file, options],
          ]),
        )
      : transforms || {
          '^.+\\.(t|j)sx?$': 'babel-jest',
        },
    transformIgnorePatterns: projectConfig.transformIgnorePatterns || ['/node_modules/'],
    setupFiles: projectConfig.setupFiles || [],
    setupFilesAfterEnv: projectConfig.setupFilesAfterEnv || [],
    testEnvironment: projectConfig.testEnvironment || 'node',
    testEnvironmentOptions: projectConfig.testEnvironmentOptions || {},
    globals: projectConfig.globals || {},
    collectCoverage: projectConfig.collectCoverage || false,
    collectCoverageFrom: projectConfig.collectCoverageFrom || null,
    coverageDirectory: path.resolve(
      rootDir,
      (projectConfig.coverageDirectory || 'coverage').replace('<rootDir>', () => rootDir),
    ),
    coverageThreshold: projectConfig.coverageThreshold,
    coveragePathIgnorePatterns: projectConfig.coveragePathIgnorePatterns || ['/node_modules/'],
    coverageReporters: globalConfig.coverageReporters ||
      projectConfig.coverageReporters || ['json', 'text', 'lcov', 'clover'],
    snapshotSerializers: projectConfig.snapshotSerializers || [],
    testTimeout: projectConfig.testTimeout || 5000,
    verbose: projectConfig.verbose || false,
    // jest-config's readConfig puts bail in globalConfig; a hand-loaded config has it on the project
    bail: normalizeBail(globalConfig.bail !== undefined ? globalConfig.bail : projectConfig.bail),
    maxWorkers: globalConfig.maxWorkers || '50%',
    projects: projectConfig.projects || null,
    displayName: projectConfig.displayName?.name ?? projectConfig.displayName ?? null,
    clearMocks: projectConfig.clearMocks || false,
    resetMocks: projectConfig.resetMocks || false,
    restoreMocks: projectConfig.restoreMocks || false,
  };

  // Resolve <rootDir> placeholders
  const resolveRootDir = (value) => {
    if (typeof value === 'string') {
      return value.replace(/<rootDir>/g, () => rootDir);
    }
    if (Array.isArray(value)) {
      return value.map(resolveRootDir);
    }
    if (typeof value === 'object' && value !== null) {
      const resolved = {};
      for (const [k, v] of Object.entries(value)) {
        resolved[resolveRootDir(k)] = resolveRootDir(v);
      }
      return resolved;
    }
    return value;
  };

  normalized.roots = resolveRootDir(normalized.roots).map((root) => path.resolve(rootDir, root));
  normalized.testMatch = resolveRootDir(normalized.testMatch).map((pattern) =>
    pattern.split(path.sep).join('/'),
  );
  const rootPattern = rootDir.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  normalized.testPathIgnorePatterns = normalized.testPathIgnorePatterns.map((pattern) =>
    pattern.replace(/<rootDir>/g, () => rootPattern),
  );
  normalized.setupFiles = resolveRootDir(normalized.setupFiles);
  normalized.setupFilesAfterEnv = resolveRootDir(normalized.setupFilesAfterEnv);
  normalized.moduleNameMapper = resolveRootDir(normalized.moduleNameMapper);
  normalized.transform = resolveRootDir(normalized.transform);

  return normalized;
}

// Main
const projectRoot = process.argv[2] || process.cwd();

// Windows canonical paths from Rust may have an extended-length prefix.
loadConfig(fs.realpathSync.native(projectRoot), process.argv[3])
  .then((config) => {
    console.log(JSON.stringify(config));
  })
  .catch((err) => {
    console.error(
      JSON.stringify({
        error: true,
        message: err.message,
        stack: err.stack,
      }),
    );
    process.exit(1);
  });
