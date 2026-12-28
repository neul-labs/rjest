const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

// Runs the code as a test file in a standalone worker and returns its tests.
function run(t, code) {
  // Keep the worker outside the project's node_modules lookup path.
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rjest-equal-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const worker = path.join(dir, 'worker.cjs');
  fs.copyFileSync(path.join(__dirname, '../src/worker.js'), worker);

  const request = { type: 'run', path: path.join(dir, 'equal.test.js'), code, config: {} };
  const child = spawnSync(process.execPath, [worker], {
    env: { ...process.env, NODE_PATH: '' },
    input: JSON.stringify(request) + '\n',
    encoding: 'utf8',
  });
  assert.equal(child.status, 0, child.stderr);
  return JSON.parse(child.stdout).tests;
}

const EQUAL = [
  ['{ a: 1, b: 2 }', '{ b: 2, a: 1 }'],
  ['{ a: 1 }', '{ a: 1, b: undefined }'],
  ['NaN', 'NaN'],
  ['[, 1]', '[undefined, 1]'],
  ['new Date(5)', 'new Date(5)'],
  ['/a/g', '/a/g'],
  ['new Map([["x", 1], ["y", { z: 2 }]])', 'new Map([["y", { z: 2 }], ["x", 1]])'],
  ['new Map([[{ id: 1 }, "a"]])', 'new Map([[{ id: 1 }, "a"]])'],
  ['new Set([{ a: 1 }, { a: 2 }])', 'new Set([{ a: 2 }, { a: 1 }])'],
  ['new Uint8Array([1, 2])', 'new Uint8Array([1, 2])'],
  ['new Error("x")', 'new Error("x")'],
  ['cycle(1)', 'cycle(1)'],
  // Created outside the test VM, with another realm's constructors
  ['cloneOutside(new Map([["x", [1]]]))', 'new Map([["x", [1]]])'],
];

const NOT_EQUAL = [
  ['{ a: 1 }', '{ a: 1, b: 2 }'],
  ['NaN', 'null'],
  ['0', '-0'],
  ['[undefined]', '[null]'],
  ['[1, 2]', '[2, 1]'],
  ['1n', '2n'],
  ['new Date(5)', 'new Date(6)'],
  ['new Date(0)', '"1970-01-01T00:00:00.000Z"'],
  ['/a/g', '/a/i'],
  ['new Map([["x", 1]])', 'new Map([["x", 2]])'],
  ['new Map([[{ id: 1 }, "a"]])', 'new Map([[{ id: 2 }, "a"]])'],
  ['new Map()', 'new Set()'],
  ['new Set([1, 2])', 'new Set([1, 3])'],
  ['new Set([{ a: 1 }, { a: 1 }])', 'new Set([{ a: 1 }, { a: 2 }])'],
  ['new Uint8Array([1, 2])', 'new Uint8Array([1, 3])'],
  ['new Error("x")', 'new Error("y")'],
  ['new (outside("URL"))("http://a/")', 'new (outside("URL"))("http://b/")'],
  ['new (outside("URLSearchParams"))("a=1")', 'new (outside("URLSearchParams"))("a=2")'],
  ['cycle(1)', 'cycle(2)'],
];

const HELPERS = `
  const outside = (name) => global[name];
  const cloneOutside = (value) => global.structuredClone(value);
  const cycle = (value) => { const node = { value }; node.self = node; return node; };
`;

// Every matcher that compares deeply, applied to one pair of expressions
const MATCHERS = {
  toEqual: (a, b) => `expect(${a}).toEqual(${b})`,
  'not.toEqual': (a, b) => `expect(${a}).not.toEqual(${b})`,
  'resolves.toEqual': (a, b) => `expect(Promise.resolve(${a})).resolves.toEqual(${b})`,
  toContainEqual: (a, b) => `expect(['other', ${a}]).toContainEqual(${b})`,
  'not.toContainEqual': (a, b) => `expect(['other', ${a}]).not.toContainEqual(${b})`,
  toHaveBeenCalledWith: (a, b) =>
    `{ const fn = jest.fn(); fn(${a}); expect(fn).toHaveBeenCalledWith(${b}); }`,
};

for (const [matcher, assertion] of Object.entries(MATCHERS)) {
  test(`${matcher} compares deeply`, (t) => {
    const cases = [
      ...EQUAL.map((pair) => [pair, !matcher.startsWith('not.')]),
      ...NOT_EQUAL.map((pair) => [pair, matcher.startsWith('not.')]),
    ];
    const code = cases.map(([[a, b]]) => {
      const body = assertion(a, b);
      return `test(${JSON.stringify(`${a} / ${b}`)}, () => ${body.startsWith('{') ? body : `(${body})`});`;
    });
    const results = run(t, HELPERS + code.join('\n'));
    assert.deepEqual(
      results.map((r) => [r.name, r.status]),
      cases.map(([[a, b], passes]) => [`${a} / ${b}`, passes ? 'passed' : 'failed'])
    );
  });
}

test('toHaveBeenCalledWith checks the number of arguments', (t) => {
  const [result] = run(
    t,
    `test('extra', () => { const fn = jest.fn(); fn(1, undefined); expect(fn).toHaveBeenCalledWith(1); });`
  );
  assert.equal(result.status, 'failed');
});

test('a failing comparison shows Maps and cycles', (t) => {
  const results = run(
    t,
    `${HELPERS}
    test('map', () => expect(new Map([['x', 1]])).toEqual(new Map([['x', 2]])));
    test('cycle', () => expect(cycle(1)).toEqual(cycle(2)));`
  );
  assert.match(results[0].error.message, /Map\(1\) \{ 'x' => 2 \} but got Map\(1\) \{ 'x' => 1 \}/);
  assert.match(results[1].error.message, /value: 2, self: \[Circular/);
});
