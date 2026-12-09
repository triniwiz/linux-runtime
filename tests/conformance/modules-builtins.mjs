// ns: builtin modules and their node: shims (the iOS runtime's docs/ns-builtin-modules.md)
import { eq } from './harness.js';
import { createRequire } from 'node:module';
import nsUtil, { inspect, format } from 'ns:util';
import nodeUtil from 'node:util';
import { fileURLToPath, pathToFileURL } from 'node:url';
import runtime from 'ns:runtime';
import nsModule from 'ns:module';

const errorOf = (f) => { try { f(); } catch (e) { return `${e.constructor.name}: ${e.message}`; } return 'no error'; };
const require = createRequire(import.meta.url);

eq(require('ns:util') === nsUtil && (await import('ns:util')).default === nsUtil, true, 'one module object via import, require and import()');
eq([nsUtil.TextEncoder === TextEncoder, nsUtil.TextDecoder === TextDecoder], [true, true], 'ns:util text classes are the globals');
eq([nodeUtil !== nsUtil, nodeUtil.inspect === inspect, nodeUtil.format === format, Object.isFrozen(nodeUtil)], [true, true, true, true], 'node:util re-exports from its own frozen object');
eq(format('%s has %d items costing %f, %i%%', 'cart', 3, 1.5, 2.9), 'cart has 3 items costing 1.5, 2%', 'format');
eq(format('%j', { a: 1 }), '{"a":1}', 'format %j');
eq(format('a', { b: 1 }, 2), "a { b: 1 } 2", 'format without substitutions');
eq(format('%d', 1.5), '1.5', '%d keeps fractions');
eq(inspect({ a: { b: { c: { d: 1 } } } }), '{ a: { b: { c: [Object] } } }', 'inspect default depth');
eq(inspect({ a: { b: 1 } }, { depth: 0 }), '{ a: [Object] }', 'inspect depth option');

eq(runtime.getConfig('releasedObjectPolicy'), 'report', 'ns:runtime default');
runtime.setConfig('releasedObjectPolicy', 'throw');
eq(runtime.getConfig('releasedObjectPolicy'), 'throw', 'ns:runtime set');
runtime.setConfig('releasedObjectPolicy', 'report');
eq(errorOf(() => runtime.setConfig('nope', 1)), "TypeError: Unknown runtime config key: 'nope'", 'unknown key');
eq(errorOf(() => runtime.setConfig('releasedObjectPolicy', 'x')), "TypeError: 'releasedObjectPolicy' must be 'report' or 'throw'", 'invalid value');

eq(fileURLToPath('file:///app/src/main.js'), '/app/src/main.js', 'fileURLToPath');
eq(fileURLToPath('file://localhost/app/a.js'), '/app/a.js', 'localhost host');
eq(fileURLToPath(new URL('file:///app/my%20file.js?v=2#x')), '/app/my file.js', 'URL object, no query or fragment');
eq(pathToFileURL('/app/my file#1.js').href, 'file:///app/my%20file%231.js', 'pathToFileURL');
eq(errorOf(() => fileURLToPath('http://x/a')), 'TypeError: The URL must be of scheme file', 'non-file scheme');
eq(errorOf(() => fileURLToPath('file://host/a')), 'TypeError: File URL host must be "localhost" or empty', 'remote host');
eq(errorOf(() => fileURLToPath('file:///a%2Fb')), 'TypeError: File URL path must not include encoded / characters', 'encoded slash');
eq(errorOf(() => fileURLToPath(1)), 'TypeError: The "path" argument must be of type string or an instance of URL.', 'bad argument');
eq(errorOf(() => pathToFileURL('rel/a')), 'TypeError: The "path" argument must be an absolute path.', 'relative path');

for (const spec of ['node:fs', 'ns:nope']) {
  eq(errorOf(() => require(spec)), `Error: No such built-in module: ${spec}`, `require ${spec}`);
  let message;
  try { await import(spec); } catch (e) { message = e.message; }
  eq(message, `No such built-in module: ${spec}`, `import() ${spec}`);
}

eq(['setHttpCacheEnabled', 'clearHttpCache', 'createPumpingRequire', 'setDevBootComplete'].every((k) => typeof nsModule[k] === 'function'), true, 'ns:module members');
eq('createPumpingRequire' in (await import('node:module')), false, 'node:module has no createPumpingRequire');
eq(errorOf(() => nsModule.configureLoader({ importMaps: {} })), "TypeError: configureLoader: unknown option 'importMaps'", 'configureLoader unknown option');
eq(errorOf(() => nsModule.configureLoader({ importMap: { imports: { 'a/': 'b' } } })), "TypeError: configureLoader: imports: the target for 'a/' must end with '/' because the specifier key does", 'import map trailing slash');
eq(errorOf(() => nsModule.configureLoader({ volatilePatterns: [1] })), 'TypeError: configureLoader: volatilePatterns[0] must be a string', 'volatilePatterns');
eq(errorOf(() => nsModule.invalidateModules('x')), 'TypeError: invalidateModules expects an array of URL strings', 'invalidateModules');
eq(errorOf(() => createRequire('https://host/a.js')), 'TypeError: createRequire() cannot take an http(s) URL (https://host/a.js): require() of a dev-served module is not supported. Pass an app-root file path and use import() for remote modules.', 'http base refused');
eq(errorOf(() => createRequire('rel/a.js')), "TypeError: The argument 'filename' must be a file URL object, file URL string, or absolute path string.", 'relative base refused');
eq(errorOf(() => createRequire(import.meta.url, {})), 'TypeError: options are not supported on createRequire', 'createRequire options');
eq(errorOf(() => nsModule.createPumpingRequire(import.meta.url, { deadlineSeconds: 0 })), "TypeError: createPumpingRequire: 'deadlineSeconds' must be a positive finite number", 'deadline');
eq(errorOf(() => nsModule.createPumpingRequire(import.meta.url, { wait: 1 })), "TypeError: createPumpingRequire: unknown option 'wait'", 'unknown pump option');
eq(errorOf(() => require(1)), 'TypeError: require() expects a string specifier', 'string specifiers only');

// a timer callback is a task: the loop can be pumped there, not after an await
await new Promise((resolve, reject) => setTimeout(() => {
  try {
    eq(errorOf(() => require('./esm-fixtures/tla.mjs')).includes('the module graph contains top-level await'), true, 'plain require refuses top-level await');
    eq(errorOf(() => require('./esm-fixtures/tla-graph.mjs')).includes("cannot load ES module '"), true, 'refuses a graph whose dependency awaits');
    eq([globalThis.__tlaGraphRuns, globalThis.__tlaCountedRuns], [undefined, undefined], 'the refused graph was not evaluated');
    const pumping = nsModule.createPumpingRequire(import.meta.url);
    eq(pumping('./esm-fixtures/tla.mjs').value, 'settled', 'pumping require settles top-level await');
    const quick = nsModule.createPumpingRequire(import.meta.url, { deadlineSeconds: 0.05 });
    eq(errorOf(() => quick('./esm-fixtures/tla-never.mjs')).includes('did not settle within 0.05 s'), true, 'deadline throws');
    errorOf(() => quick('./esm-fixtures/tla-stall.mjs'));
    errorOf(() => quick('./esm-fixtures/tla-stall.mjs'));
    eq(globalThis.__tlaStallRuns, 2, 'a timed-out module is evicted, so the next require evaluates it afresh');
    const pending = nsModule.createPumpingRequire(import.meta.url, { deadlineSeconds: 0.05, onTimeout: 'return-pending' });
    eq(typeof pending('./esm-fixtures/tla-never.mjs'), 'object', 'return-pending hands back the namespace');
    resolve();
  } catch (e) {
    reject(e);
  }
}, 0));

eq((await import('./esm-fixtures/tla-graph.mjs')).value, 1, 'a refused graph still loads through import()');
eq([globalThis.__tlaGraphRuns, globalThis.__tlaCountedRuns], [1, 1], 'and evaluates once');
// a synchronous graph needs no pumping, so it loads from a microtask too
eq(nsModule.createPumpingRequire(import.meta.url)('./esm-fixtures/sync-graph.mjs').value, 2, 'pumping require of a sync graph after an await');
eq(require('./esm-fixtures/sync-graph.mjs').value, 2, 'plain require of a sync graph after an await');

// only the V8 runtime can tell it's inside a microtask
if (process.versions.v8) {
  const pumping = nsModule.createPumpingRequire(import.meta.url);
  await Promise.resolve();
  eq(errorOf(() => pumping('./esm-fixtures/tla-late.mjs')).includes('from inside a microtask'), true, 'microtask refusal');
}
