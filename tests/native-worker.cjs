'use strict';
const assert = require('node:assert/strict');
const { execFileSync, spawn } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { createInterface } = require('node:readline');
const test = require('node:test');

test('worker retries transient pipe errors without losing partial frames', { timeout: 10000 }, async (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'worker-pipe-'));
  const preload = path.join(dir, 'pipes.cjs');
  fs.writeFileSync(preload, `
    const fs = require('node:fs');
    for (const [name, fd] of [['readSync', 0], ['writeSync', 1]]) {
      const original = fs[name];
      let calls = 0;
      fs[name] = function (file, buffer, offset, length, position) {
        if (file !== fd) return original.apply(this, arguments);
        calls++;
        if (calls === 2 || calls === 3) {
          throw Object.assign(new Error('interrupted pipe'), { code: calls === 2 ? 'EAGAIN' : 'EINTR' });
        }
        return original(file, buffer, offset, Math.min(5, length), position);
      };
    }
  `);
  const child = spawn(process.execPath, [
    '--require', preload, require.resolve('../crates/rjest-runtime/src/native-worker.cjs'),
  ], { windowsHide: true, stdio: ['pipe', 'pipe', 'inherit'] });
  t.after(() => {
    child.kill();
    fs.rmSync(dir, { recursive: true, force: true });
  });
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  for (const [type, response] of [['ping', 'pong'], ['warmup', 'warmed']]) {
    child.stdin.write(JSON.stringify({ type }) + '\n');
    const line = await lines.next();
    assert.equal(line.done, false);
    assert.deepEqual(JSON.parse(line.value), { type: response });
  }
  child.stdin.end();
});

// Use a stand-in compiler to exercise the worker protocol independently of
// the Rust build. These inputs deliberately contain no TypeScript syntax.
test(
  'the native worker isolates suites and reuses only unchanged code',
  { timeout: 15000 },
  async (t) => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'runner-'));
    const entry = path.join(dir, 'sample.test.ts');
    const helper = path.join(dir, 'value.ts');
    fs.writeFileSync(entry, '');
    const child = spawn(
      process.execPath,
      [require.resolve('../crates/rjest-runtime/src/native-worker.cjs')],
      {
        windowsHide: true,
        stdio: ['pipe', 'pipe', 'inherit'],
      },
    );
    t.after(() => {
      child.kill();
      fs.rmSync(dir, { recursive: true, force: true });
    });
    const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
    const send = (msg) => child.stdin.write(JSON.stringify(msg) + '\n');
    let transforms = 0;
    async function run(code, options = {}) {
      send({
        type: 'run',
        path: entry,
        code,
        config: {
          root_dir: process.cwd(),
          setup_files: [],
          setup_files_after_env: [],
          test_timeout: 2000,
          ...options,
        },
      });
      for (;;) {
        const { value, done } = await lines.next();
        assert.equal(done, false);
        const reply = JSON.parse(value);
        if (reply.type === 'result') return reply;
        assert.equal(reply.type, 'transform');
        assert.equal(reply.path, helper);
        transforms++;
        send({ code: fs.readFileSync(helper, 'utf8') });
      }
    }
    fs.writeFileSync(helper, 'exports.answer = 7');
    const first = await run(`
    jest.mock('./value',()=>({answer:0}));
    test('factory',()=>{
      expect(require('./value').answer).toBe(0);
      const actual=jest.requireActual('./value');
      expect(actual.answer).toBe(7);
      actual.answer=1;
      jest.isolateModules(()=>expect(jest.requireActual('./value').answer).toBe(7));
      expect(jest.requireActual('./value').answer).toBe(1);
    });
  `);
    assert.equal(first.passed, true, JSON.stringify(first.tests));
    const check = "test('value',()=>expect(require('./value').answer).toBe(7))";
    assert.equal((await run(check)).passed, true);
    assert.equal(transforms, 1);
    fs.writeFileSync(helper, 'exports.answer = 8');
    assert.equal((await run(check)).passed, false);
    assert.equal(transforms, 2);
    const rejection = await run("test('async',()=>{Promise.reject(new Error('unhandled'))})");
    assert.equal(rejection.passed, false);
    assert.match(rejection.tests.at(-1).error.message, /unhandled/);
    const recovery = await run(`
    test('fresh',async ()=>{
      expect(require('./value').answer).toBe(8);
      jest.useFakeTimers({doNotFake:['setImmediate']});
      const body=new Response('ok').text();
      await jest.advanceTimersByTimeAsync(1);
      expect(await body).toBe('ok');
      expect(Object.keys(require.cache).some(file=>/[\\\\/](jest-runner|jest-circus|jest-runtime|ts-jest)[\\\\/]/.test(file))).toBe(false);
    });
  `);
    assert.equal(recovery.passed, true, JSON.stringify(recovery.tests));

    fs.writeFileSync(
      helper,
      "exports.link = require('./sample.test.ts'); exports.early = exports.link.Item;",
    );
    const cycle = await run(`
      Object.defineProperty(exports, '__esModule', {value:true});
      Object.defineProperty(exports, 'Item', {get:()=>Item});
      const peer = require('./value');
      class Item {}
      test('circular class export',()=>{
        expect(peer.early).toBeUndefined();
        expect(peer.link.Item).toBe(Item);
      });
    `);
    assert.equal(cycle.passed, true, JSON.stringify(cycle.tests));
    const runtime = await run(`
      test('native exceptions and exported values',()=>{
        expect(new TypeError()).toBeInstanceOf(Error);
        expect(new Error().constructor).toBe(Error);
        expect(Error('message').constructor).toBe(Error);
        class Invalid extends Error {}
        expect(new Invalid().constructor).toBe(Invalid);
        expect(new Invalid()).toBeInstanceOf(Error);
        expect(new Error()).not.toBeInstanceOf(Invalid);
        expect(() => JSON.parse('{')).toThrow(SyntaxError);
        expect(new DOMException()).not.toBeInstanceOf(Error);
        const values = { __esModule: true, get count() { return 1; } };
        const replacement = jest.replaceProperty(values, 'count', 2);
        expect(values.count).toBe(2);
        replacement.replaceValue(3);
        expect(values.count).toBe(3);
        jest.restoreAllMocks();
        expect(values.count).toBe(1);
      });
    `);
    assert.equal(runtime.passed, true, JSON.stringify(runtime.tests));
    fs.writeFileSync(helper, 'module.exports = class Reader { read() { return 7 } }');
    const automatic = await run(`
      jest.mock('./value');
      const Reader = require('./value');
      test('automatic constructor mock',()=>{
        expect(jest.isMockFunction(Reader)).toBe(true);
        expect(new Reader().read()).toBeUndefined();
        expect(new (jest.requireActual('./value'))().read()).toBe(7);
        expect(Reader).toHaveBeenCalledTimes(1);
      });
    `);
    assert.equal(automatic.passed, true, JSON.stringify(automatic.tests));
    const unicode = await run("test('valid 🚀 and invalid \\udfff',()=>{})");
    assert.equal(unicode.tests[0].name, 'valid 🚀 and invalid \\udfff');

    fs.writeFileSync(helper, 'exports.answer = 42');
    const aliases = {
      '^@kit/(.*)$': [path.join(dir, 'absent', '$1'), path.join(dir, '$1')],
      '^@kit/value$': 'node:path',
      '^platform$': 'node:os',
      '^broken$': path.join(dir, 'missing'),
    };
    const mapped = await run(
      String.raw`
      jest.mock('@kit/value', () => ({answer: 7}));
      test('aliases share module and mock identity', () => {
        expect(require('@kit/value')).toBe(require('./value'));
        expect(require('./value').answer).toBe(7);
        expect(jest.requireActual('@kit/value').answer).toBe(42);
        expect(require.resolve('@kit/value')).toBe(require.resolve('./value'));
        expect(require('platform')).toBe(require('node:os'));
        expect(() => require('broken')).toThrow(/Cannot resolve mapped module/);
        jest.unmock('./value');
        expect(require('@kit/value').answer).toBe(42);
      });
      test('built-ins with a mandatory prefix keep their identity', () => {
        expect(require.resolve('node:test')).toBe('node:test');
        if (require('node:module').isBuiltin('node:sqlite'))
          expect(typeof require('node:sqlite').DatabaseSync).toBe('function');
      });
    `,
      { module_name_mapper: aliases },
    );
    assert.equal(mapped.passed, true, JSON.stringify(mapped.tests));

    const transformer = path.join(dir, 'text.cjs');
    fs.writeFileSync(path.join(dir, 'note.md'), 'plain text');
    fs.writeFileSync(transformer, `
      exports.createTransformer = ({ prefix }) => ({
        process(source, file, options) {
          if (options.transformerConfig.prefix !== prefix) throw Error('missing options');
          return {code: 'module.exports = ' + JSON.stringify(prefix + source)};
        }
      });
    `);
    for (const prefix of ['one', 'two']) {
      const asset = await run(
        "test('text', () => expect(require('./note.md')).toBe('" + prefix + "plain text'))",
        {
          transform: {
            '\\.ts$': 'unused-compiler',
            '\\.md$': [transformer, { prefix }],
            '.*': 'unreachable-transformer',
          },
        },
      );
      assert.equal(asset.passed, true, JSON.stringify(asset.tests));
    }
  },
);

test('config loader expands project paths and preserves ordered rules', (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'config-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const config = {
    rootDir: '.',
    testMatch: ['<rootDir>/src/**/*.test.ts'],
    moduleNameMapper: { '^z/(.*)$': ['<rootDir>/src/$1', '<rootDir>/lib/$1'], '^a$': 'node:os' },
    transform: { '\\.md$': ['<rootDir>/text.cjs', { trim: true }] },
  };
  fs.writeFileSync(path.join(root, 'jest.config.json'), JSON.stringify(config));
  const result = JSON.parse(execFileSync(process.execPath, [
    require.resolve('../crates/rjest-runtime/src/load-config.js'), root,
  ], { windowsHide: true, encoding: 'utf8' }));
  const real = fs.realpathSync.native(root);
  assert.equal(result.rootDir, real);
  assert.deepEqual(result.testMatch, [real.split(path.sep).join('/') + '/src/**/*.test.ts']);
  assert.deepEqual(Object.keys(result.moduleNameMapper), ['^z/(.*)$', '^a$']);
  assert.deepEqual(result.moduleNameMapper['^z/(.*)$'].map(p => path.normalize(p)), [
    path.join(real, 'src', '$1'), path.join(real, 'lib', '$1'),
  ]);
  const [file, options] = result.transform['\\.md$'];
  assert.equal(path.normalize(file), path.join(real, 'text.cjs'));
  assert.deepEqual(options, { trim: true });
});
