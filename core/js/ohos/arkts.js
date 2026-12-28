// ArkTS modules: `@ohos.*` and the like come from the system, `@kit.*` pick from them.
(function (natives) {
  'use strict';
  const g = globalThis;
  const modules = new Map();
  const revealed = new WeakSet();
  const define = (object, name, value) => Object.defineProperty(object, name, { value, configurable: true });

  const load = (name) => {
    if (!modules.has(name)) modules.set(name, natives.arktsLoad(name));
    return modules.get(name);
  };

  const pick = (module, binding) => {
    if (binding === '*') return module;
    if (binding === 'default') return module.default ?? module;
    return module[binding] ?? module.default?.[binding];
  };

  const kit = (name) => {
    const json = natives.arktsKit(name);
    if (json === undefined) throw new Error(`Cannot find module '${name}'`);
    const exports = {};
    define(exports, '__esModule', true);
    for (const [symbol, [source, binding]] of Object.entries(JSON.parse(json))) {
      Object.defineProperty(exports, symbol, {
        enumerable: true,
        configurable: true,
        get() {
          let value;
          try {
            value = pick(load(source), binding);
          } catch (e) {
            // devices lack some modules, which ArkTS reads as undefined too
            console.warn(`${name}: '${symbol}' isn't available: ${e.message}`);
          }
          Object.defineProperty(exports, symbol, { value, enumerable: true });
          return value;
        },
      });
    }
    return exports;
  };

  natives.setBuiltinLoader('@', (name) => {
    if (name.startsWith('@kit.')) return kit(name);
    const module = load(name);
    if (module.default === undefined) return module;
    const exports = { ...module, default: module.default };
    define(exports, '__esModule', true);
    return exports;
  });

  const functionOf = (v) => (typeof v === 'function' ? v : undefined);
  const defineBoth = (ctor, isStatic, key, { value, get, set }) =>
    natives.arktsDefine(ctor, isStatic, key, functionOf(value), get, set);

  /** Copies an ArkTS class's members to its V8 prototype, where `super` looks. */
  function reveal(base, ark) {
    const root = ark.Reflect.get(ark.Object, 'prototype');
    const target = base.prototype;
    const methods = Object.create(null);
    for (let source = ark.Reflect.get(base, 'prototype'); source && source !== root; source = ark.Object.getPrototypeOf(source)) {
      for (const name of ark.Object.getOwnPropertyNames(source)) {
        if (Object.hasOwn(target, name) || name in methods) continue;
        const { get, set, value } = ark.Object.getOwnPropertyDescriptor(source, name);
        if (get || set) Object.defineProperty(target, name, { get, set, configurable: true });
        else methods[name] = value;
      }
    }
    Object.setPrototypeOf(target, natives.arktsMethods(methods));
  }

  /** Makes `dispose()` release the instance, whichever engine calls it. */
  function releaseOnDispose(prototype) {
    const { dispose } = prototype;
    if (typeof dispose !== 'function') return;
    const value = {
      dispose(...args) {
        try {
          return dispose.apply(this, args);
        } finally {
          natives.arktsRelease(this);
        }
      },
    }.dispose;
    Object.defineProperty(prototype, 'dispose', { value, writable: true, configurable: true });
  }

  // `ctor` stands for its ArkTS constructor when passed to ArkTS
  define(g, '__nsArktsExtend', (ctor, base, isArkTS) => {
    const ark = natives.arktsGlobal();
    if (isArkTS && !revealed.has(base)) {
      revealed.add(base);
      reveal(base, ark);
    }
    ark.Object.setPrototypeOf(ctor, base);
    ark.Object.setPrototypeOf(ark.Reflect.get(ctor, 'prototype'), ark.Reflect.get(base, 'prototype'));
    if (isArkTS || Object.hasOwn(ctor.prototype, 'dispose')) releaseOnDispose(ctor.prototype);
    for (const key of Reflect.ownKeys(ctor.prototype)) {
      if (key !== 'constructor') defineBoth(ctor, false, key, Object.getOwnPropertyDescriptor(ctor.prototype, key));
    }
    for (const key of Reflect.ownKeys(ctor)) {
      if (key === 'length' || key === 'name' || key === 'prototype') continue;
      const own = Object.getOwnPropertyDescriptor(ctor, key);
      defineBoth(ctor, true, key, functionOf(own.value) || own.get || own.set ? own : {
        get: () => ctor[key],
        set: (v) => { ctor[key] = v; },
      });
    }
  });

  const host = Object.create(null);
  const listeners = new Map();
  // events before their first listener
  const waiting = new Map();

  function on(event, listener) {
    if (typeof listener !== 'function') throw new TypeError('expected a listener function');
    if (!listeners.has(event)) listeners.set(event, new Set());
    listeners.get(event).add(listener);
    const missed = waiting.get(event) ?? [];
    waiting.delete(event);
    for (const args of missed) listener(...args);
  }

  function emit(event, ...args) {
    const current = listeners.get(event);
    if (!current?.size) {
      if (!waiting.has(event)) waiting.set(event, []);
      waiting.get(event).push(args);
      return undefined;
    }
    let result;
    for (const listener of [...current]) result = listener(...args) ?? result;
    return result;
  }

  natives.setBuiltin('ns:arkts', Object.freeze({
    load,
    host,
    on,
    off: (event, listener) => void listeners.get(event)?.delete(listener),
    /** Lets a JS instance of an ArkTS class that ArkTS was given be collected. */
    release: (object) => natives.arktsRelease(object),
    /** Calls `f(env, value)` with the napi_env and napi_value pointers of `value`. */
    withHandle: (value, f) => natives.arktsHandle(value, f),
    /** The ArkUI_NodeContentHandle of an ArkTS NodeContent. */
    nodeContent(content = host.content) {
      const out = new interop.Reference(interop.types.pointer);
      const status = natives.arktsHandle(content, (env, value) => g.OH_ArkUI_GetNodeContentFromNapiValue(env, value, out));
      if (status !== 0) throw new Error(`not a NodeContent (${status})`);
      return out.value;
    },
  }));

  define(g, '__nsArktsHost', (kind, name, ...args) => {
    if (kind === 'emit') return emit(name, ...args);
    if (kind === 'host') Object.assign(host, name);
    else host[name] = args[0];
    return undefined;
  });
});
