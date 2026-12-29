// ArkTS objects for the Node-API engines, which have no property interceptors: proxies over the
// calls of napi/src/platform/ohos/arkts.rs. Defines the rest of what arkts.js uses.
(function (natives) {
  'use strict';
  const { arktsId, arktsHas, arktsSet } = natives;
  const COLLECTED = 'the JavaScript part of this object was collected: keep a reference to it';
  /** Roles of `records`: an ArkTS object, a JS class extending an ArkTS one, its instance. */
  const PLAIN = 0;
  const CLASS = 1;
  const INSTANCE = 2;
  /** Ids of proxies and JS classes. */
  const ids = new WeakMap();
  /** By id: `{ ref, role, pin }`. `pin` keeps an instance ArkTS was given. */
  const records = new Map();
  /** By id: `(construct, args) => result` in `run`, and the `original` function if it stands for one. */
  const exported = new Map();
  const exportIds = new WeakMap();
  /** Keeps the instances whose ArkTS constructor is running. */
  let building = [];

  // symbols both engines have
  const symbols = new Map([[Symbol.iterator, 0], [Symbol.asyncIterator, 1], [Symbol.toPrimitive, 2]]);
  const arkKey = (key) => (typeof key === 'symbol' ? symbols.get(key) : key);
  const get = (id, key) => {
    const k = arkKey(key);
    return k === undefined ? undefined : natives.arktsGet(id, k);
  };
  const has = (id, key) => {
    const k = arkKey(key);
    return k !== undefined && arktsHas(id, k);
  };
  const roleOf = (value) => records.get(ids.get(value))?.role;
  const field = (value) => ({ value, writable: true, enumerable: true, configurable: true });

  function exports(run, original) {
    const id = arktsId();
    exported.set(id, { run, original });
    return id;
  }

  /** For fields: their function often refers to the instance. A scope of its own, as Hermes keeps
   * every variable of a closure's scope. */
  const exportWeakly = (ref) => exports((_, args) => {
    const f = ref.deref();
    if (!f) throw new Error("the function's object was collected");
    return Reflect.apply(f, natives.arktsThis(), args);
  }, () => ref.deref());

  /** The id of the ArkTS class of a JS class extending one. */
  function classOf(ctor) {
    const known = ids.get(ctor);
    if (known !== undefined) return known;
    const base = Object.getPrototypeOf(ctor);
    const baseId = typeof base === 'function' ? classOf(base) : undefined;
    if (baseId === undefined) return undefined;
    const id = natives.arktsClass(ctor.name, exports((construct, args) => {
      if (!construct) throw new Error("a class can only be called with 'new'");
      return Reflect.construct(ctor, args);
    }, () => ctor));
    records.set(id, { ref: new WeakRef(ctor), role: CLASS, pin: ctor });
    ids.set(ctor, id);
    try {
      globalThis.__nsArktsExtend(ctor, base, roleOf(base) === PLAIN);
    } catch (e) {
      ids.delete(ctor);
      throw e;
    }
    return id;
  }

  const listed = (target, id) => [...new Set([...natives.arktsKeys(id), ...Reflect.ownKeys(target)])];

  class ObjectHandler {
    /** Collecting `token` releases the ArkTS object. */
    constructor(id, token) {
      this.id = id;
      this.token = token;
    }
    get(target, key, receiver) {
      const value = get(this.id, key);
      return value === undefined ? Reflect.get(target, key, receiver) : value;
    }
    set(target, key, value, receiver) {
      const k = arkKey(key);
      if (k === undefined || ids.get(receiver) !== this.id) return Reflect.set(target, key, value, receiver === undefined ? target : receiver);
      arktsSet(this.id, k, value, 0);
      return true;
    }
    has(target, key) {
      return has(this.id, key) || key in target;
    }
    deleteProperty(target, key) {
      const k = arkKey(key);
      return k === undefined ? Reflect.deleteProperty(target, key) : natives.arktsDelete(this.id, k);
    }
    defineProperty(target, key, descriptor) {
      const k = arkKey(key);
      if (k === undefined || !('value' in descriptor) || descriptor.configurable === false) return Reflect.defineProperty(target, key, descriptor);
      arktsSet(this.id, k, descriptor.value, 0);
      return true;
    }
    getOwnPropertyDescriptor(target, key) {
      const own = Reflect.getOwnPropertyDescriptor(target, key);
      return own || !has(this.id, key) ? own : field(get(this.id, key));
    }
    ownKeys(target) {
      return listed(target, this.id);
    }
  }

  const ordinaryHasInstance = Function.prototype[Symbol.hasInstance];
  function hasInstance(value) {
    // inherited by JS classes
    if (roleOf(this) !== PLAIN) return ordinaryHasInstance.call(this, value);
    const id = ids.get(value);
    return id !== undefined && natives.arktsInstanceOf(id, ids.get(this));
  }

  /** ArkTS functions and classes. The target's own members, and Function.prototype's, are JS's. */
  class FunctionHandler extends ObjectHandler {
    get(target, key, receiver) {
      if (key === Symbol.hasInstance) return hasInstance;
      return key in target ? Reflect.get(target, key, receiver) : get(this.id, key);
    }
    set(target, key, value, receiver) {
      if (Object.hasOwn(target, key) && ids.get(receiver) === this.id) return Reflect.set(target, key, value);
      return super.set(target, key, value, receiver);
    }
    apply(target, self, args) {
      // JS classes for statics they inherit
      const id = ids.get(self) ?? (typeof self === 'function' ? classOf(self) : undefined) ?? 0;
      return natives.arktsCall(this.id, id, args);
    }
    construct(target, args, newTarget) {
      const id = ids.get(newTarget) === this.id ? undefined : classOf(newTarget);
      if (id === undefined) return natives.arktsNew(this.id, args);
      const outer = building;
      building = [];
      try {
        return natives.arktsConstruct(this.id, id, args);
      } finally {
        building = outer;
      }
    }
  }

  /** Whether a prototype has an accessor for `key`. */
  function inheritsAccessor(target, key) {
    for (let o = Object.getPrototypeOf(target); o; o = Object.getPrototypeOf(o)) {
      const descriptor = Reflect.getOwnPropertyDescriptor(o, key);
      if (descriptor) return !('value' in descriptor);
    }
    return false;
  }

  /** Instances of JS classes extending ArkTS ones. The target has the fields only JS has. */
  class InstanceHandler extends ObjectHandler {
    /** Fields of the target that ArkTS has too. */
    shared = new Set();

    /** Assigns a property ArkTS has. */
    assign(target, key, value) {
      const k = arkKey(key);
      if (k === undefined || !arktsHas(this.id, k)) return false;
      const id = typeof value === 'function' && !ids.has(value) ? exportWeakly(new WeakRef(value)) : 0;
      arktsSet(this.id, k, value, id);
      if (id || key in target) {
        Reflect.defineProperty(target, key, field(value));
        this.shared.add(key);
      }
      return true;
    }
    get(target, key, receiver) {
      return key in target ? Reflect.get(target, key, receiver) : get(this.id, key);
    }
    set(target, key, value, receiver) {
      if (ids.get(receiver) !== this.id) return Reflect.set(target, key, value, receiver);
      const own = Reflect.getOwnPropertyDescriptor(target, key);
      if (own && !this.shared.has(key)) {
        return 'value' in own ? Reflect.defineProperty(target, key, { value }) : Reflect.set(target, key, value, receiver);
      }
      if (!own && key in target && inheritsAccessor(target, key)) return Reflect.set(target, key, value, receiver);
      return this.assign(target, key, value) || Reflect.defineProperty(target, key, field(value));
    }
    has(target, key) {
      return key in target || has(this.id, key);
    }
    deleteProperty(target, key) {
      if (!(key in target)) return super.deleteProperty(target, key);
      this.shared.delete(key);
      return Reflect.deleteProperty(target, key);
    }
    defineProperty(target, key, descriptor) {
      const assigns = 'value' in descriptor && descriptor.configurable !== false && (!Object.hasOwn(target, key) || this.shared.has(key));
      return (assigns && this.assign(target, key, descriptor.value)) || Reflect.defineProperty(target, key, descriptor);
    }
    getOwnPropertyDescriptor(target, key) {
      const own = Reflect.getOwnPropertyDescriptor(target, key);
      return own || key in target || !has(this.id, key) ? own : field(get(this.id, key));
    }
  }

  natives.arktsBind({
    /** The id of what ArkTS gets for an object: negative for a function of ours, 0 for a copy. */
    lower(value) {
      const id = ids.get(value);
      if (id !== undefined) {
        const record = records.get(id);
        // ArkTS may keep it from now on, which this engine can't see
        if (record.role === INSTANCE) record.pin = value;
        return id;
      }
      if (typeof value !== 'function') return 0;
      const known = exportIds.get(value);
      if (exported.has(known)) return -known;
      const ctor = classOf(value);
      if (ctor !== undefined) return ctor;
      const exportId = exports((_, args) => value(...args), () => value);
      exportIds.set(value, exportId);
      return -exportId;
    },
    /** The object for an id ArkTS's side has, if it's still there. */
    existing: (id) => (id < 0 ? exported.get(-id)?.original?.() : records.get(id)?.ref.deref()),
    /** A new object for an ArkTS one, an instance of the class `classId` unless that's 0. */
    wrap(id, callable, name, classId) {
      const token = natives.arktsToken(id);
      let proxy;
      if (classId) {
        const target = Object.create(records.get(classId).ref.deref().prototype);
        proxy = new Proxy(target, new InstanceHandler(id, token));
        building.push(proxy);
      } else if (callable) {
        const target = function () {};
        Object.defineProperty(target, 'name', { value: name, configurable: true });
        proxy = new Proxy(target, new FunctionHandler(id, token));
        target.prototype.constructor = proxy;
      } else {
        proxy = new Proxy({}, new ObjectHandler(id, token));
      }
      ids.set(proxy, id);
      records.set(id, { ref: new WeakRef(proxy), role: classId ? INSTANCE : PLAIN, pin: undefined });
      return proxy;
    },
    /** ArkTS called one of our functions. */
    run: (id, construct, args) => exported.get(id)?.run(construct, args),
    /** `[keys, values, ids]` to copy an object by: its enumerable properties, and the methods of
     * its class. Functions keep it as `this`. */
    entries(object) {
      const [keys, values, functions] = [[], [], []];
      const seen = new Set();
      for (let source = object; source && source !== Object.prototype; source = Object.getPrototypeOf(source)) {
        const own = source === object;
        for (const key of own ? Object.keys(source) : Object.getOwnPropertyNames(source)) {
          if (seen.has(key) || (!own && key === 'constructor')) continue;
          const value = object[key];
          const isFunction = typeof value === 'function' && !ids.has(value);
          if (!own && !isFunction) continue;
          seen.add(key);
          keys.push(key);
          values.push(value);
          functions.push(isFunction ? exports((_, args) => Reflect.apply(value, object, args)) : 0);
        }
      }
      return [keys, values, functions];
    },
    /** Settles the ArkTS promise `id` with `promise`. */
    follow(promise, id) {
      promise.then((value) => natives.arktsSettle(id, true, value), (error) => natives.arktsSettle(id, false, error));
    },
    /** A promise, and the ids of functions for ArkTS to settle it with. */
    pending() {
      let settle;
      const promise = new Promise((resolve, reject) => { settle = [resolve, reject]; });
      return [promise, ...settle.map((f) => exports((_, args) => { f(args[0]); }))];
    },
    /** Neither engine needs these ids any more. */
    forget(collected, finalized) {
      for (const id of collected) records.delete(id);
      for (const id of finalized) exported.delete(id);
    },
  });

  /** Defines a member of a JS class on its ArkTS side. */
  natives.arktsDefine = (ctor, isStatic, key, ...members) => {
    const k = arkKey(key);
    if (k === undefined) return;
    const functions = members.map((f) => typeof f !== 'function' ? 0 : exports((_, args) => {
      const self = natives.arktsThis();
      if (!isStatic && roleOf(self) !== INSTANCE) throw new Error(COLLECTED);
      return Reflect.apply(f, self, args);
    }, () => f));
    natives.arktsMember(ids.get(ctor), isStatic, k, ...functions);
  };

  /** A prototype with `methods` for `super`. `in` doesn't see them, to tell them from JS's. */
  natives.arktsMethods = (methods) => new Proxy({}, {
    get: (target, key, receiver) => methods[key] ?? Reflect.get(target, key, receiver),
  });

  natives.arktsRelease = (object) => {
    const record = records.get(ids.get(object));
    if (record?.role === INSTANCE) record.pin = undefined;
  };
});
