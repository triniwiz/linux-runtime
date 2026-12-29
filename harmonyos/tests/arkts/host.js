// Plays the ArkTS engine in Node.
const assert = require('node:assert');
const fs = require('node:fs');
const { default: sample } = require('./sample.mjs');

sample.gc = () => global.gc();
const loads = [];
const modules = {
  '@ohos.window': { default: { getLastWindow: () => 'window' }, extra: 7 },
  '@ohos.hilog': { info: (...a) => a.length },
  'entry/src/main/ets/Helper': { greet: (n) => `hi ${n}` },
  '@demo/greet': { shout: (s) => `${s}!` },
};
global.loadArkTS = (name, info) => {
  loads.push(name);
  if (!(name in modules)) return undefined;
  if (!name.startsWith('@ohos')) assert.equal(info, 'com.example.app/entry');
  return modules[name];
};
sample.loads = () => [...loads];

const native = { exports: {} };
process.dlopen(native, process.argv[2]);
const ns = native.exports;
let done;
sample.done = (failures) => { done = failures; };
fs.cpSync(`${__dirname}/app`, '/tmp/app', { recursive: true });
fs.copyFileSync(process.argv[4], '/tmp/app/addon.node');
ns.start({ app: '/tmp/app', module: 'com.example.app/entry', metadata: process.argv[3], home: '/tmp', host: { early: { on: true }, sample, standin: true } });
assert.throws(() => ns.start({ app: 'x' }), /already running/);
assert.equal(ns.emit('sum', 1, 2), 3);
ns.emit('early', 'kept');
ns.expose('context', { filesDir: '/data', where() { return this.filesDir; } });
ns.emit('ready');
const started = Date.now();
const timer = setInterval(() => {
  if (done === undefined && Date.now() - started < 20000) return;
  clearInterval(timer);
  console.log(done === undefined ? 'timed out' : done ? `${done} failed` : 'all passed');
  process.exit(done === 0 ? 0 : 1);
}, 10);
