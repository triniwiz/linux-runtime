import { hilog } from '@kit.PerformanceAnalysisKit';
import { host, on, load, release } from 'ns:arkts';
import { createRequire } from 'ns:module';

const { sample, standin } = host;
const atStart = host.early?.on;
let failures = 0;
const tests = [];
const test = (name, f) => tests.push([name, f]);
const equal = (a, b) => {
  const [x, y] = [a, b].map((v) => (typeof v === 'bigint' ? `${v}n` : JSON.stringify(v)));
  if (x !== y) throw new Error(`${x} is not ${y}`);
};
const throws = (f) => { try { f(); } catch (e) { return e; } throw new Error('nothing thrown'); };

// an unreachable registry may never call back
const registries = [];
const finalizers = (callback) => {
  registries.push(new FinalizationRegistry(callback));
  return registries.at(-1);
};

on('sum', (a, b) => a + b);

test('primitives', () => {
  for (const v of [1, -0.5, 'héllo 🎉', '', true, null, undefined]) equal(sample.echo(v), v);
  equal(sample.big(), 2n ** 80n);
  for (const v of [0n, 5n, -(2n ** 70n)]) equal(sample.echo(v), v);
  throws(() => sample.echo(Symbol('x')));
});
test('plain values are copied', () => {
  equal(sample.check({ a: [1, { b: 'x' }], c: null }, 'record'), true);
  equal(sample.type(new Date(5)), '[object Date]');
  equal(sample.echo(new Date(5)).getTime(), 5);
  equal([...sample.buffer()], [1, 2, 300]);
  equal([...sample.subarray()], [1, 2, 300]);
  equal(sample.check(new Float32Array([1.5, 2]), 'floats'), true);
  equal(sample.check(new Uint8Array([9, 8, 7]).subarray(1), 'bytes'), true);
  equal(new Uint8Array(sample.echo(new Uint8Array([4, 5]).buffer))[1], 5);
  const loop = { n: 1 };
  loop.self = loop;
  equal(sample.echo(loop).self.self.n, 1);
});
test('objects are live', () => {
  const r = new sample.Rect(2, 3);
  equal(r.area, 6);
  equal(r.scale(2).area, 24);
  equal(r.scale(1) === r, true);
  r.w = 10;
  equal(r.area, 60);
  equal(Object.keys(r), ['w', 'h']);
  equal('area' in r, true);
  equal('nope' in r, false);
  equal(r.nope, undefined);
  equal([...r], [10, 6]);
  equal(r instanceof sample.Rect, true);
  equal({} instanceof sample.Rect, false);
  delete r.w;
  equal(r.w, undefined);
  equal(sample.identity(r, r), true);
});
test('classes keep statics', () => {
  equal(sample.Rect.unit().area, 1);
  equal(sample.Rect.count, 3);
  equal(sample.Rect.name, 'Rect');
  equal(sample.Rect === sample.Rect, true);
  equal(typeof sample.Rect.bind, 'function');
  equal(sample.Color.Green, 1);
  equal(sample.Color[0], 'Red');
});
test('errors carry their code', () => {
  const e = throws(() => sample.fail());
  equal([e instanceof Error, e.message, e.code], [true, 'denied', 201]);
  equal(sample.tryCallback(() => { throw Object.assign(new TypeError('mine'), { code: 7 }); }), 'true mine 7');
  throws(() => sample.nope());
});
test('callbacks', () => {
  let got;
  sample.callback((e, v) => { got = v.n; });
  equal(got, 1);
  equal(sample.thisOf(new (class { v = 'me'; name() { return this.v; } })()), 'me');
});
test('listeners can be removed', () => {
  let n = 0;
  const f = () => n++;
  sample.emitter.on('x', f);
  sample.emitter.emit('x');
  sample.emitter.off('x', f);
  sample.emitter.emit('x');
  equal([n, sample.listeners()], [1, 0]);
});
test('promises', async () => {
  equal(await sample.later('v', 5), 'v');
  const e = await sample.laterFail().catch((e) => e);
  equal([e.message, e.code], ['no net', 5]);
  equal(await sample.echo(Promise.resolve(4)), 4);
  equal(await sample.echo(Promise.reject(new Error('r'))).catch((e) => e.message), 'r');
});
test('timers run on the host loop', async () => {
  const t = Date.now();
  await new Promise((r) => setTimeout(r, 30));
  equal(Date.now() - t >= 29, true);
  await new Promise((r) => requestAnimationFrame(r));
});
if (standin) test('modules', async () => {
  const { default: win, extra } = await import('@ohos.window');
  equal([win.getLastWindow(), extra], ['window', 7]);
  equal(hilog.info(1, 2, 3), 3);
  const require = createRequire(import.meta.url);
  equal(require('@kit.PerformanceAnalysisKit').hilog === hilog, true);
  equal(sample.loads().filter((n) => n.startsWith('@ohos.hi')), ['@ohos.hilog']);
  equal(load('@demo/greet').shout('x'), 'x!');
  equal(/no ArkTS module/.test(throws(() => require('@ohos.missing')).message), true);
  equal(await import('@kit.Nope').catch((e) => e.message), "Cannot find module '@kit.Nope'");
});
test('files of the app', () => equal(load('ets/Helper').greet('x'), 'hi x'));
test('addons use our Node-API', async () => {
  const addon = createRequire(import.meta.url)('./addon.node');
  equal([addon.add(2, 3), addon.greet('app'), addon.callWith21((x) => x * 2)], [5, 'hello app', 42]);
  equal(addon.echoBigInt(-(2n ** 70n)), -(2n ** 70n));
  equal(await addon.doubleAsync(21), 42);
});
test('host values and events', () => {
  equal(atStart, true);
  equal(host.context.filesDir, '/data');
  equal(host.context.where(), '/data');
  let early;
  on('early', (v) => { early = v; });
  equal(early, 'kept');
});
class Dog extends sample.Animal {
  #barks = 0;
  tricks = ['sit'];
  sound = 'woof';
  static kind = 'dog';
  static legs() { return 4; }
  static self() { return this === Dog; }
  constructor(name, extra) {
    super(name);
    this.extra = extra;
  }
  init() {
    super.init();
    this.early = this.ready;
  }
  speak() {
    this.#barks++;
    return `${this.sound}${this.#barks}`;
  }
  get label() { return `dog ${super.label}`; }
  set label(v) { super.label = v.toUpperCase(); }
}
test('extending an ArkTS class', () => {
  const made = sample.Animal.made;
  const d = new Dog('rex', { deep: 1 });
  equal(sample.Animal.made, made + 1);
  equal([d.name, d.early, d.extra.deep, d.secret], ['rex', 'base', 1, 7]);
  equal(Object.keys(new sample.Animal('a')), ['sound', 'onEvent', 'name', 'ready']);
  equal([sample.describe(d), sample.describe(d)], ['rex says woof1!', 'rex says woof2!']);
  equal(d.describe(), 'rex says woof3');
  d.tricks.push('roll');
  equal(d.tricks, ['sit', 'roll']);
  equal([d instanceof Dog, d instanceof sample.Animal, sample.isAnimal(d), sample.isA(d, Dog)], [true, true, true, true]);
  const plain = new sample.Animal('cat');
  equal([plain instanceof Dog, plain.describe(), sample.isA(plain, Dog)], [false, 'cat says ...', false]);
  equal(sample.echo(d) === d, true);
  equal([Object.getPrototypeOf(d) === Dog.prototype, d.constructor === Dog, 'tricks' in d, 'name' in d, 'nope' in d], [true, true, true, true, false]);
});
test('accessors and super', () => {
  const d = new Dog('rex');
  equal([d.label, sample.labelOf(d)], ['dog <rex>', 'dog <rex>']);
  d.label = 'max';
  equal([d.name, sample.labelOf(d)], ['MAX', 'dog <MAX>']);
});
test('functions in fields override', () => {
  class L extends sample.Animal {
    count = 0;
    onEvent = () => `field ${++this.count}`;
    onMessage = () => 'field method';
  }
  const l = new L('l');
  equal(sample.fire(l), ['field 1', 'field method']);
  equal([l.onEvent(), l.onMessage()], ['field 2', 'field method']);
  l.onMessage = () => 'assigned';
  l.onEvent = () => 'assigned too';
  equal(sample.fire(l), ['assigned too', 'assigned']);
  equal(l.onMessage(), 'assigned');
  const o = new Dog('o');
  equal(o.onMessage(), 'base method');
  o.onMessage = () => 'own';
  equal([o.onMessage(), sample.fire(o)[1], new Dog('p').onMessage()], ['own', 'own', 'base method']);
});
test('several levels', () => {
  class Puppy extends Dog {
    speak() { return `tiny ${super.speak()}`; }
  }
  class Tiny extends Puppy {}
  const t = new Tiny('bit');
  equal(sample.describe(t), 'bit says tiny woof1!');
  equal([t instanceof Tiny, t instanceof Puppy, t instanceof Dog, new Dog('x') instanceof Puppy], [true, true, true, false]);
  equal([sample.isA(t, Puppy), sample.isA(t, Dog)], [true, true]);
});
test('ArkTS constructs JS classes', () => {
  const d = sample.make(Dog, 'ark', 5);
  equal([d instanceof Dog, d.extra, d.describe(), d.tricks], [true, 5, 'ark says woof1', ['sit']]);
  const s = sample.makeStatic(Dog, 'stat');
  equal([s instanceof Dog, s.name], [true, 'stat']);
  equal(Dog.create('inherited') instanceof Dog, true);
  equal([sample.staticOf(Dog, 'kind'), sample.staticOf(Dog, 'legs'), sample.staticOf(Dog, 'self')], ['dog', 4, true]);
  equal(sample.echo(Dog) === Dog, true);
});
test('errors cross subclasses', () => {
  class Bad extends sample.Animal {
    speak() { throw new RangeError('no voice'); }
  }
  equal(throws(() => new Bad('b').describe()).message, 'no voice');
  class BadInit extends sample.Animal {
    init() { throw new Error('no init'); }
  }
  equal(throws(() => new BadInit('b')).message, 'no init');
  equal(throws(() => { new (class extends sample.Rect { constructor() { super(...[Symbol()]); } })(); }).message, "symbols can't be passed to ArkTS");
  class Plain { speak() { return 'js'; } }
  equal(new Plain().speak(), 'js');
});
test('iterators and native bases', () => {
  class Pair extends sample.Rect {
    *[Symbol.iterator]() { yield* super.scale(2) && [this.w, this.h, 'more']; }
  }
  equal([...new Pair(1, 2)], [2, 4, 'more']);
  equal(sample.spread(new Pair(1, 2)), [2, 4, 'more']);
  class Bus extends sample.emitter.constructor {
    emit(name, ...args) { return super.emit(name, 'via js', ...args); }
  }
  const bus = new Bus();
  let got;
  bus.on('x', (...a) => { got = a; });
  bus.emit('x', 1);
  equal(got, ['via js', 1]);
});
if (!standin) test('ArkUI calls a FrameNode subclass', async () => {
  const { FrameNode } = await import('@kit.ArkUI');
  await new Promise((r) => on('content', r));
  const calls = [];
  class Box extends FrameNode {
    size = { width: 300, height: 200 };
    onMeasure() { calls.push('measure'); this.setMeasuredSize(this.size); }
    onLayout() { calls.push('layout'); }
    onDraw(context) { calls.push(`draw ${context.size.width}`); }
  }
  const box = new Box(host.uiContext);
  host.content.addFrameNode(box);
  await new Promise((r) => setTimeout(r, 300));
  equal([...new Set(calls)], ['measure', 'layout', `draw ${host.uiContext.px2vp(300)}`]);
  host.content.removeFrameNode(box);
  box.dispose();
});
if (!standin) test('disposed FrameNodes are collected', async () => {
  const { FrameNode } = await import('@kit.ArkUI');
  const counts = { alone: 0, tree: 0 };
  const registry = finalizers((kind) => counts[kind]++);
  class Item extends FrameNode {
    listener = () => this;
    constructor(kind) { super(host.uiContext); registry.register(this, kind); }
  }
  (() => {
    for (let i = 0; i < 40; i++) {
      const parent = new Item('alone');
      host.content.addFrameNode(parent);
      host.content.removeFrameNode(parent);
      parent.dispose();
      const root = new Item('tree');
      root.appendChild(new Item('tree'));
      root.disposeTree();
    }
  })();
  await collect();
  console.log(`FrameNodes collected: ${JSON.stringify(counts)}`);
  if (counts.alone < 38 || counts.tree < 76) throw new Error(`only ${JSON.stringify(counts)} collected`);
});
const collect = async () => {
  for (let i = 0; i < 6; i++) {
    globalThis.gc?.();
    sample.gc();
    await new Promise((r) => setTimeout(r, 5));
  }
};
test('instances ArkTS keeps stay whole', async () => {
  (() => { sample.keep(new Dog('kept', 1)); })();
  await collect();
  equal(sample.useKept(), ['kept says woof1']);
  sample.dropKept();
});
test('a collected JS part is an error, not a blank object', async () => {
  (() => { new (class extends sample.Registered { name() { return 'js'; } })(); })();
  await collect();
  equal(sample.tryKept(), 'the JavaScript part of this object was collected: keep a reference to it');
});
test('subclass odds and ends', async () => {
  const Anonymous = (() => class extends sample.Animal {
    async describe() { await null; return `later ${this.name}`; }
    toString() { return 'mine'; }
    speak = function () { return `this is ${this.name}`; };
  })();
  const a = new Anonymous('an');
  equal(await sample.sayAll(a), 'later an');
  equal([`${a}`, sample.echo({ a }).a === a, a.speak()], ['mine', true, 'this is an']);
  equal(JSON.parse(JSON.stringify(a)).name, 'an');
  equal(typeof new Anonymous('b').hasOwnProperty, 'function');
  a.speak = null;
  equal([a.speak, sample.echo(a).speak], [null, null]);
  a.added = { deep: [] };
  a.added.deep.push(1);
  equal(a.added.deep.length, 1);
  delete a.added;
  equal('added' in a, false);
});
test('instances are collected', async () => {
  let gone = 0;
  const registry = finalizers(() => gone++);
  class Cyclic extends sample.Animal {
    onEvent = () => this.name;
    onMessage = () => this;
  }
  (() => {
    for (let i = 0; i < 50; i++) registry.register(new Cyclic('c'), 0);
    for (let i = 0; i < 50; i++) {
      const c = new Cyclic('released');
      registry.register(c, 0);
      sample.describe(c);
      release(c);
    }
  })();
  await collect();
  if (gone < 95) throw new Error(`only ${gone} of 100 collected`);
});
test('dispose releases', async () => {
  let gone = 0;
  const registry = finalizers(() => gone++);
  class Plain extends sample.Resource {
    onUse = () => this;
  }
  class Own extends sample.Resource {
    #open = true;
    dispose() {
      this.#open = false;
      const result = super.dispose();
      sample.echo(this);
      return `own ${result} ${this.#open}`;
    }
  }
  class Deeper extends Own {}
  const undisposed = [];
  (() => {
    const make = (C) => {
      const r = new C();
      sample.echo(r);
      registry.register(r, 0);
      return r;
    };
    for (let i = 0; i < 20; i++) {
      equal([make(Plain).dispose(), sample.disposeOf(make(Plain))], ['disposed', 'disposed']);
      equal([make(Own).dispose(), sample.disposeOf(make(Own))], ['own disposed false', 'own disposed false']);
      const deeper = make(Deeper);
      sample.disposeOf(deeper);
      equal(deeper.disposed, 1);
      undisposed.push(new WeakRef(make(Plain)));
    }
  })();
  await collect();
  if (gone < 95) throw new Error(`only ${gone} of 100 collected`);
  equal(undisposed.filter((r) => r.deref()).length, 20);
});
if (globalThis.Intl) test('Intl has its data', () => {
  equal(new Intl.NumberFormat('de-DE').format(1234.5), '1.234,5');
});
test('workers have their own ArkTS', async () => {
  const ask = (name) => new Promise((resolve, reject) => {
    const worker = new Worker('./worker.mjs');
    worker.onerror = (e) => reject(new Error(e.message));
    worker.onmessage = ({ data }) => {
      worker.terminate();
      resolve(data);
    };
    worker.postMessage(name);
  });
  if (standin) {
    const { message } = await ask('a').catch((e) => e);
    equal(/creating an ArkTS environment for this worker failed/.test(message), true);
    return;
  }
  const names = ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h'];
  // the system allows 64 environments: they have to go with their workers
  for (let round = 0; round < 10; round++) {
    for (const [i, reply] of (await Promise.all(names.map(ask))).entries()) {
      equal(reply, { greeting: `hi ${names[i]}`, made: 'made one', waited: 'later', read: true, sum: 5 });
    }
  }
});
test('collected on both sides', async () => {
  const wait = () => new Promise((r) => setTimeout(r, 5));
  for (let i = 0; i < 20; i++) {
    for (let j = 0; j < 2000; j++) {
      const r = new sample.Rect(j, j);
      sample.echo(() => r);
    }
    sample.gc();
    await wait();
  }
  equal(new sample.Rect(3, 3).area, 9);
});

if (!standin) {
  test("the device's time zone and language", async () => {
    const { i18n } = await import('@kit.LocalizationKit');
    const zone = i18n.getTimeZone();
    for (const month of [0, 6]) {
      const date = new Date(2026, month, 1);
      equal(-date.getTimezoneOffset() * 60000, zone.getOffset(date.getTime()));
    }
    if (typeof Intl !== 'undefined') equal(new Intl.Locale(new Intl.NumberFormat().resolvedOptions().locale).language, i18n.System.getSystemLocale().split('-')[0]);
  });
}

on('ready', async () => {
  for (const [name, f] of tests) {
    const t = performance.now();
    try {
      await f();
      console.log(`ok ${name} (${(performance.now() - t).toFixed(1)} ms)`);
    } catch (e) {
      failures++;
      console.log(`FAILED ${name}: ${e}\n${e?.stack}`);
    }
  }
  console.log(`tests done, ${failures} failed`);
  sample.done(failures);
});
