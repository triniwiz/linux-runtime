// The ArkTS side of the tests, for Node and for the emulator.
const expected = {
  record: { a: [1, { b: 'x' }], c: null },
  floats: new Float32Array([1.5, 2]),
  bytes: new Uint8Array([8, 7]),
};
function same(a, b) {
  if (a === null || typeof a !== 'object') return a === b;
  const keys = Object.keys(b);
  return a.constructor === b.constructor && Object.keys(a).length === keys.length && keys.every((k) => same(a[k], b[k]));
}

class Rect {
  constructor(w, h) { this.w = w; this.h = h; }
  static unit() { return new Rect(1, 1); }
  static count = 3;
  get area() { return this.w * this.h; }
  scale(by) { this.w *= by; this.h *= by; return this; }
  *[Symbol.iterator]() { yield this.w; yield this.h; }
}
class Emitter {
  constructor() { this.all = {}; }
  on(name, f) { (this.all[name] ??= []).push(f); return this; }
  off(name, f) { this.all[name] = this.listeners(name).filter((g) => g !== f); return this; }
  listeners(name) { return this.all[name] ?? []; }
  emit(name, ...args) { for (const f of this.listeners(name)) f.apply(this, args); return this.listeners(name).length > 0; }
}
const emitter = new Emitter();
class BusinessError extends Error { constructor(m, code) { super(m); this.code = code; } }
const sample = {
  Rect,
  emitter,
  echo: (v) => v,
  check: (v, name) => same(v, expected[name]),
  type: (v) => Object.prototype.toString.call(v),
  fail() { throw new BusinessError('denied', 201); },
  later: (v, ms) => new Promise((r) => setTimeout(r, ms, v)),
  laterFail: () => Promise.reject(new BusinessError('no net', 5)),
  callback: (f) => f(null, { n: 1 }),
  tryCallback(f) { try { f(); return 'no error'; } catch (e) { return `${e instanceof Error} ${e.message} ${e.code}`; } },
  thisOf(o) { return o.name(); },
  buffer: () => new Uint16Array([1, 2, 300]),
  subarray: () => new Uint16Array([9, 1, 2, 300, 9]).subarray(1, 4),
  held: undefined,
  listeners: () => emitter.listeners('x').length,
  identity: (a, b) => a === b,
  Color: { Red: 0, Green: 1, '0': 'Red' },
  big: () => 2n ** 80n,
};
class Animal {
  static made = 0;
  static create(...args) { return new this(...args); }
  #secret = 7;
  sound = 'none';
  onEvent = () => 'base field';
  constructor(name) { this.name = name; Animal.made++; this.init(); }
  init() { this.ready = 'base'; }
  describe(suffix = '') { return `${this.name} says ${this.speak()}${suffix}`; }
  speak() { return '...'; }
  onMessage() { return 'base method'; }
  get label() { return `<${this.name}>`; }
  set label(v) { this.name = v; }
  get secret() { return this.#secret; }
}
class Resource {
  onUse = null;
  dispose() { this.disposed = (this.disposed ?? 0) + 1; return 'disposed'; }
}
const kept = [];
class Registered { constructor() { kept.push(this); } describe() { return this.name(); } name() { return 'base'; } }
Object.assign(sample, {
  Animal,
  Registered,
  Resource,
  disposeOf: (r) => r.dispose(),
  sayAll: async (a) => `${await a.describe()}`,
  tryKept: () => sample.tryDescribe(kept.splice(0)[0]),
  describe: (a) => a.describe('!'),
  labelOf: (a) => a.label,
  fire: (a) => [a.onEvent(), a.onMessage()],
  make: (C, ...args) => new C(...args),
  makeStatic: (C, name) => C.create(name),
  staticOf: (C, key) => (typeof C[key] === 'function' ? C[key]() : C[key]),
  isAnimal: (a) => a instanceof Animal,
  isA: (a, C) => a instanceof C,
  keep: (a) => kept.push(a),
  useKept: () => kept.map((a) => a.describe()),
  dropKept: () => kept.splice(0).length,
  own: (a) => Object.keys(a),
  spread: (a) => [...a],
  tryDescribe(a) { try { return a.describe(); } catch (e) { return e.message; } },
});
export default sample;
