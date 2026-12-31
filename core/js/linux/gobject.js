// GObject classes written in JavaScript: `class X extends GtkWidget {}` and
// `GtkWidget.extend(...)`. This describes a class once, on its first construction
// (`__nsGObject.register`); the runtime registers the GType and runs it natively.
(function (natives) {
  'use strict';
  const g = globalThis;
  if (typeof g.g_type_register_static_simple !== 'function' || typeof natives.gobjectRegister !== 'function') return;

  const define = (target, name, value) =>
    Object.defineProperty(target, name, { value, writable: true, configurable: true, enumerable: false });

  // G_TYPE_* are macros: fundamental type n is n << 2
  const G = {};
  ['INVALID', 'NONE', 'INTERFACE', 'CHAR', 'UCHAR', 'BOOLEAN', 'INT', 'UINT', 'LONG', 'ULONG', 'INT64', 'UINT64', 'ENUM', 'FLAGS', 'FLOAT', 'DOUBLE', 'STRING', 'POINTER', 'BOXED', 'PARAM', 'OBJECT', 'VARIANT'].forEach((name, i) => {
    G[name] = i << 2;
    if (g[`G_TYPE_${name}`] === undefined) define(g, `G_TYPE_${name}`, i << 2);
  });
  const G_SIGNAL_RUN_LAST = 2;
  const G_PARAM_READWRITE = 3;

  const view = (S, p) => new interop.Reference(S, p).value;
  const fundamentalOf = (type) => Number(g_type_fundamental(type));
  const snake = (s, sep = '_') =>
    s.replace(/([a-z0-9])([A-Z])/g, `$1${sep}$2`).replace(/([A-Z])([A-Z][a-z])/g, `$1${sep}$2`).replace(/[_-]/g, sep).toLowerCase();
  const own = (o, key) => Object.prototype.hasOwnProperty.call(o, key);
  const ownStatic = (cls, name) => (own(cls, name) ? cls[name] : undefined);

  // GType of a C type name: the class may not be registered yet, so try its
  // `*_get_type` function, whose name splits the type name at capitals
  // differently from type to type (GtkCenterBox: gtk_center_box, GDBusProxy: g_dbus_proxy).
  function typeFromName(name) {
    const type = g_type_from_name(name);
    if (type) return type;
    const words = name.match(/[A-Z][^A-Z]*|^[^A-Z]+/g) || [name];
    const combinations = 1 << Math.min(words.length - 1, 10);
    for (let mask = combinations - 1; mask >= 0; mask--) {
      let symbol = words[0];
      for (let i = 1; i < words.length; i++) symbol += (mask & (1 << (i - 1)) ? '_' : '') + words[i];
      const f = g[`${symbol.toLowerCase()}_get_type`];
      if (typeof f === 'function') return f();
    }
    return 0;
  }

  function typeOf(x) {
    if (x == null) throw new TypeError(`${x} is not a GType: pass a GType, a type name or a struct constructor`);
    if (typeof x === 'number' || typeof x === 'bigint') return x;
    if (typeof x === 'function' && Object.getPrototypeOf(x) !== Function.prototype) {
      if (!register(x)) throw new TypeError(`${x.name} is not a GObject class`);
      return classes.get(x).type;
    }
    const name = typeof x === 'function' ? String(x.name).replace(/^_/, '') : String(x);
    const type = typeFromName(name) || typeFromName(name.replace(/(Interface|Iface|Class)$/, ''));
    if (!type) throw new TypeError(`${name} is not a GType`);
    return type;
  }

  // the class or interface struct of a type, e.g. GtkWidgetClass
  function structFor(type, suffixes) {
    const name = g_type_name(type);
    for (const suffix of suffixes) {
      for (const prefix of ['', '_']) {
        const S = g[prefix + name + suffix];
        if (typeof S === 'function') return S;
      }
    }
    return undefined;
  }

  function slot(structs, method) {
    for (const field of new Set([method, snake(method)])) {
      for (const S of structs) {
        if (natives.gobjectSlot(S, field)) return [method, S, field];
      }
    }
    return undefined;
  }

  function paramSpec(name, spec) {
    const type = typeOf(spec.type ?? G.STRING);
    const nick = spec.nick ?? name;
    const blurb = spec.blurb ?? nick;
    const flags = spec.flags ?? G_PARAM_READWRITE;
    const def = spec.default;
    const range = (min, max, d = 0) => [spec.minimum ?? min, spec.maximum ?? max, def ?? d];
    switch (fundamentalOf(type)) {
      case G.BOOLEAN: return g_param_spec_boolean(name, nick, blurb, def ? 1 : 0, flags);
      case G.CHAR: return g_param_spec_char(name, nick, blurb, ...range(-128, 127), flags);
      case G.UCHAR: return g_param_spec_uchar(name, nick, blurb, ...range(0, 255), flags);
      case G.INT: return g_param_spec_int(name, nick, blurb, ...range(-2147483648, 2147483647), flags);
      case G.UINT: return g_param_spec_uint(name, nick, blurb, ...range(0, 4294967295), flags);
      case G.LONG: return g_param_spec_long(name, nick, blurb, ...range(-(2n ** 63n), 2n ** 63n - 1n), flags);
      case G.ULONG: return g_param_spec_ulong(name, nick, blurb, ...range(0, 2n ** 64n - 1n), flags);
      case G.INT64: return g_param_spec_int64(name, nick, blurb, ...range(-(2n ** 63n), 2n ** 63n - 1n), flags);
      case G.UINT64: return g_param_spec_uint64(name, nick, blurb, ...range(0, 2n ** 64n - 1n), flags);
      case G.FLOAT: return g_param_spec_float(name, nick, blurb, ...range(-3.4028234663852886e38, 3.4028234663852886e38), flags);
      case G.DOUBLE: return g_param_spec_double(name, nick, blurb, ...range(-Number.MAX_VALUE, Number.MAX_VALUE), flags);
      case G.STRING: return g_param_spec_string(name, nick, blurb, def ?? null, flags);
      case G.ENUM: return g_param_spec_enum(name, nick, blurb, type, def ?? firstEnumValue(type), flags);
      case G.FLAGS: return g_param_spec_flags(name, nick, blurb, type, def ?? 0, flags);
      case G.OBJECT:
      case G.INTERFACE: return g_param_spec_object(name, nick, blurb, type, flags);
      case G.BOXED: return g_param_spec_boxed(name, nick, blurb, type, flags);
      case G.POINTER: return g_param_spec_pointer(name, nick, blurb, flags);
      case G.VARIANT: return g_param_spec_variant(name, nick, blurb, g_variant_type_new(spec.variantType ?? 'v'), def ?? null, flags);
    }
    throw new TypeError(`properties of type ${g_type_name(type)} are not supported`);
  }

  function firstEnumValue(type) {
    const klass = g_type_class_ref(type);
    try {
      return view(GEnumValue, view(GEnumClass, klass).values).value;
    } finally {
      g_type_class_unref(klass);
    }
  }

  // Values live on the instance under a Symbol, defaults on the prototype; the
  // runtime's get_property / set_property use the same Symbol.
  function properties(cls) {
    const proto = cls.prototype;
    const list = [];
    for (const [key, spec] of Object.entries(ownStatic(cls, 'properties') || {})) {
      const name = snake(key, '-');
      const slot = Symbol(key);
      if (spec.override) {
        list.push([key, slot, true, null, name]);
        continue;
      }
      const pspec = paramSpec(name, spec);
      const custom = own(proto, key);
      if (!custom) {
        define(proto, slot, spec.default);
        Object.defineProperty(proto, key, {
          configurable: true,
          get() {
            return this[slot];
          },
          set(value) {
            this[slot] = value;
            g_object_notify_by_pspec(this, pspec);
          },
        });
      }
      list.push([key, slot, custom, pspec, null]);
    }
    return list;
  }

  const classes = new Map(); // JS class -> { base, baseType, type }
  const registered = Symbol('registered'); // the same on the class's prototype, a quick check for its instances
  const reserved = new Set(['constructor', 'finalize', 'init', 'emit']);

  // What NativeClass (rfcs#56), the Interfaces decorator and extend() say about a class.
  const options = new WeakMap();
  function optionsOf(cls) {
    let o = options.get(cls);
    if (!o) options.set(cls, (o = { decorated: false, name: undefined, interfaces: undefined }));
    return o;
  }
  const labelOf = (cls) => cls.name || '<anonymous>';
  const warn = (message) => g.console && g.console.warn(`NativeClass: ${message}`);

  // A class's NativeClass option, else the deprecated static that used to set it.
  function option(cls, key, staticName, usage) {
    const value = options.has(cls) ? options.get(cls)[key] : undefined;
    if (!own(cls, staticName)) return value;
    if (value !== undefined) {
      warn(`class "${labelOf(cls)}" has a static ${staticName}, which is ignored because NativeClass({ ${usage} }) sets it. Remove it.`);
      return value;
    }
    warn(`class "${labelOf(cls)}" declares a static ${staticName}, which is deprecated. Pass it as NativeClass({ ${usage} }) instead.`);
    return cls[staticName];
  }

  function methodNames(cls, base) {
    const names = new Set();
    for (let proto = cls.prototype; proto && proto !== base.prototype; proto = Object.getPrototypeOf(proto)) {
      for (const name of Object.getOwnPropertyNames(proto)) {
        if (name !== 'constructor' && typeof Object.getOwnPropertyDescriptor(proto, name).value === 'function') names.add(name);
      }
    }
    return names;
  }

  function typeName(cls) {
    let name = String(option(cls, 'name', 'GTypeName', 'name') ?? (cls.name || 'JSObject'));
    name = name.replace(/[^A-Za-z0-9_+-]/g, '_');
    if (!/^[A-Za-z_]/.test(name) || name.length < 3) name = `JS_${name}`;
    let unique = name;
    for (let n = 2; g_type_from_name(unique); n++) unique = `${name}_${n}`;
    return unique;
  }

  // Registers a JS class (and its JS ancestors): false when it doesn't derive from a GObject class.
  function register(cls) {
    if (classes.has(cls)) return true;
    const parent = Object.getPrototypeOf(cls);
    if (typeof parent !== 'function' || parent === Function.prototype) return false;
    let base, parentType, baseType;
    const root = Object.getPrototypeOf(parent) === Function.prototype;
    if (root) {
      base = parent;
      parentType = baseType = typeFromName(String(parent.name).replace(/^_/, ''));
      if (!parentType || !g_type_is_a(parentType, G.OBJECT)) throw new TypeError(`${parent.name} is not a GObject class`);
      // instances are views of the base's struct: its fields come before the base's prototype
      const fields = natives.gobjectFields(base);
      if (Object.getPrototypeOf(fields) === Object.prototype) Object.setPrototypeOf(fields, base.prototype);
      Object.setPrototypeOf(cls.prototype, fields);
    } else {
      if (!register(parent)) return false;
      ({ base, baseType, type: parentType } = classes.get(parent));
    }
    const structs = [];
    for (let type = parentType; type; type = g_type_parent(type)) {
      const S = structFor(type, ['Class']);
      if (S) structs.push(S);
    }
    const proto = cls.prototype;
    const vfuncs = [];
    for (const name of Object.getOwnPropertyNames(proto)) {
      if (reserved.has(name) || typeof Object.getOwnPropertyDescriptor(proto, name).value !== 'function') continue;
      const s = slot(structs, name);
      if (s) vfuncs.push(s);
    }
    // ES5 constructors (a writable prototype) come from builds whose NativeClass downlevel strips the decorator
    if ((!options.has(cls) || !options.get(cls).decorated) && !Object.getOwnPropertyDescriptor(cls, 'prototype').writable) {
      warn(`class "${labelOf(cls)}" extends a native class but is not decorated with NativeClass. Every native subclass must be: add @NativeClass, imported from "ns:interop", to its declaration.`);
    }
    const interfaces = (option(cls, 'interfaces', 'interfaces', 'linux: { interfaces }') || []).map((iface) => {
      const itype = typeOf(iface);
      if (fundamentalOf(itype) !== G.INTERFACE) throw new TypeError(`${g_type_name(itype)} is not an interface`);
      const S = structFor(itype, ['Interface', 'Iface']);
      if (!S) throw new TypeError(`the ${g_type_name(itype)} interface struct is not in the metadata`);
      const slots = [...methodNames(cls, base)].map((name) => slot([S], name)).filter(Boolean);
      return [itype, slots];
    });
    const signals = Object.entries(ownStatic(cls, 'signals') || {}).map(([name, spec]) => [
      name,
      spec.flags ?? G_SIGNAL_RUN_LAST,
      typeOf(spec.returnType ?? G.NONE),
      (spec.params || []).map(typeOf),
    ]);
    const type = natives.gobjectRegister(cls, {
      parent: parentType,
      name: typeName(cls),
      base,
      root,
      vfuncs,
      interfaces,
      properties: properties(cls),
      signals,
    });
    const info = { base, baseType, type };
    classes.set(cls, info);
    define(proto, registered, info);
    define(cls, '$gtype', type);
    if (root && !('emit' in proto)) {
      define(proto, 'emit', function (signal, ...args) {
        return natives.gobjectEmit(this, signal, ...args);
      });
    }
    // `super.method()` from a class whose parent is native reaches the base's prototype:
    // give it the base type's implementation of the vfunc
    const baseClass = g_type_class_ref(baseType);
    for (const [name, S, field] of vfuncs) {
      if (name in base.prototype) continue;
      const fn = view(S, baseClass)[field];
      define(base.prototype, name, fn ? function (...args) { return fn(this, ...args); } : function () {});
    }
    return true;
  }

  // Methods of native classes: `gtk_label_set_text(label, s)` is also `label.set_text(s)`,
  // the C function called with the receiver as its first argument.
  const camel = (s) => s.replace(/_([a-z0-9])/g, (_, c) => c.toUpperCase());

  // A JS class's override of `method` between the instance and its native base: reaching
  // the base's method then means super, the parent class's implementation of the vfunc.
  const parents = new Map();
  function parentVfunc(self, method, S, type) {
    const info = self[registered];
    let overridden = false;
    for (let p = Object.getPrototypeOf(self); p && p !== info.base.prototype && !overridden; p = Object.getPrototypeOf(p)) {
      overridden = own(p, method) || own(p, camel(method));
    }
    if (!overridden) return undefined;
    const key = `${info.baseType}:${type}:${method}`;
    if (!parents.has(key)) {
      const klass = g_type_class_ref(info.baseType);
      // an interface's vfuncs are in a table of their own, null when the base doesn't implement it
      const table = fundamentalOf(type) === G.INTERFACE ? g_type_interface_peek(klass, type) : klass;
      parents.set(key, table && (view(S, table)[method] || noop));
    }
    return parents.get(key);
  }
  const noop = () => {};

  const interpreted = natives.engine === 'quickjs' || natives.engine === 'hermes';

  function method(name, fn, vtable, type) {
    // a public function with a vfunc of the same name (gtk_widget_measure, GtkWidgetClass.measure)
    const paired = vtable && natives.gobjectSlot(vtable, name);
    // native code only asks for objects of JS classes: a wrapper costs these engines more than the call
    if (paired && interpreted) {
      return natives.gobjectMethod(fn, false, (self) => (self != null && self[registered] ? parentVfunc(self, name, vtable, type) : undefined));
    }
    const call = natives.gobjectMethod(fn);
    if (typeof call !== 'function' || !paired) return call;
    return function (...args) {
      const vfunc = this != null && this[registered] && parentVfunc(this, name, vtable, type);
      return vfunc ? vfunc(this, ...args) : call.apply(this, args);
    };
  }

  const reservedMethods = new Set(['constructor', 'connect', 'disconnect', 'emit']);

  // the prototype of a native class: its properties, then its methods and its interfaces'
  function populate(proto, gtype) {
    const name = g_type_name(gtype);
    // read and written by the class's C functions when their types match, else through GValues
    for (const [key, pspec, readable, writable, getter, setter, boolean] of natives.gobjectProperties(gtype)) {
      if (own(proto, key)) continue;
      const property = { configurable: true };
      if (readable) {
        property.get = (getter && natives.gobjectMethod(getter, boolean)) || function () { return natives.gobjectGet(this, pspec); };
      }
      if (writable) {
        property.set = (setter && natives.gobjectMethod(setter)) || function (value) { natives.gobjectSet(this, pspec, value); };
      }
      Object.defineProperty(proto, key, property);
    }
    const add = (type, vtable, skip) => {
      for (const [m, fn] of natives.gobjectMethods(g_type_name(type))) {
        if (reservedMethods.has(m) || skip(m)) continue;
        const f = method(m, fn, vtable, type);
        if (f) define(proto, m, f);
      }
    };
    add(gtype, structFor(gtype, ['Class']), (m) => own(proto, m) && typeof Object.getOwnPropertyDescriptor(proto, m).value === 'function');
    for (const iface of natives.gobjectInterfaces(gtype)) add(iface, structFor(iface, ['Interface', 'Iface']), (m) => m in proto);
    if (name === 'GObject') {
      const native = natives.gobjectConnect;
      define(proto, 'connect', native
        ? function (signal, handler, after = false) { return native(this, signal, handler, null, after); }
        : function (signal, handler, after = false) { return (after ? g_signal_connect_after : g_signal_connect)(this, signal, handler); });
      define(proto, 'disconnect', function (id) {
        g_signal_handler_disconnect(this, id);
      });
      define(proto, 'emit', function (signal, ...args) {
        return natives.gobjectEmit(this, signal, ...args);
      });
    }
  }

  const config = new Set(['properties', 'signals']);

  function extend(base, name, members) {
    if (typeof name !== 'string') {
      members = name;
      name = undefined;
    }
    members = members || {};
    const className = name || `${String(base.name).replace(/^_/, '')}Subclass`;
    const cls = {
      [className]: class extends base {
        constructor(...args) {
          super(...args);
          if (typeof this.init === 'function') this.init(...args);
        }
      },
    }[className];
    const o = optionsOf(cls);
    o.decorated = true;
    for (const key of Reflect.ownKeys(members)) {
      if (config.has(key)) define(cls, key, members[key]);
      else if (key === 'interfaces') o.interfaces = members[key];
      else if (key === 'GTypeName') o.name = members[key];
      else Object.defineProperty(cls.prototype, key, Object.getOwnPropertyDescriptor(members, key));
    }
    if (name) o.name = name;
    const parent = Object.getPrototypeOf(cls.prototype);
    Object.defineProperty(cls.prototype, 'super', {
      configurable: true,
      get() {
        const self = this;
        return new Proxy(
          {},
          {
            get(_, key) {
              const value = parent[key];
              return typeof value === 'function' ? value.bind(self) : value;
            },
          },
        );
      },
    });
    return cls;
  }

  function applyNativeClass(target, context, opts) {
    if (typeof target !== 'function') throw new TypeError('NativeClass decorates a class');
    const { id, name, eager, linux, interfaces } = opts;
    if (id !== undefined && typeof id !== 'string') throw new TypeError('NativeClass: `id` must be a string');
    if (name !== undefined && (typeof name !== 'string' || name === '')) throw new TypeError('NativeClass: `name` must be a non-empty string');
    if (interfaces !== undefined) throw new TypeError('NativeClass: interfaces are a Linux option; pass them as { linux: { interfaces } }');
    if (linux != null && typeof linux !== 'object') throw new TypeError('NativeClass: `linux` must be an object of Linux options');
    const list = linux == null ? undefined : linux.interfaces;
    if (list != null && !Array.isArray(list)) throw new TypeError('NativeClass: `linux.interfaces` must be an array of interfaces');
    const o = optionsOf(target);
    o.decorated = true;
    if (name !== undefined) o.name = name;
    if (list != null) o.interfaces = [...list];
    if (eager) {
      // standard decorators run before static fields are defined: register once they are
      const now = () => {
        if (!register(target)) throw new TypeError(`NativeClass: class "${labelOf(target)}" does not extend a GObject class`);
      };
      if (context && typeof context.addInitializer === 'function') context.addInitializer(now);
      else now();
    }
    return target;
  }

  // `@NativeClass`, `@NativeClass({ ... })` (standard or legacy decorators) and `NativeClass(class ...)`
  function NativeClass(arg, context) {
    if (typeof arg === 'function') return applyNativeClass(arg, context, {});
    if (arg != null && typeof arg !== 'object') throw new TypeError('NativeClass takes a class or an options object');
    const opts = arg || {};
    return (target, ctx) => applyNativeClass(target, ctx, opts);
  }

  // `[initializer.args]`, and the options of every GObject's constructor that native code created
  const initializer = () => {
    const keys = g.interop && g.interop.initializer;
    return keys ? [keys.args, Object.freeze({ [keys.native]: Object.freeze({ args: Object.freeze([]) }) })] : undefined;
  };

  define(g, '__nsGObject', Object.freeze({
    register,
    extend,
    populate,
    gtype: typeFromName,
    object: natives.gobjectPointerType(),
    handler: natives.gobjectHandler,
    connect: natives.gobjectConnect,
    initializer,
  }));
  if (g.NativeClass === undefined) define(g, 'NativeClass', NativeClass);
  if (g.Interfaces === undefined) {
    define(g, 'Interfaces', (...list) => (cls) => {
      optionsOf(cls).interfaces = list.length === 1 && Array.isArray(list[0]) ? list[0] : list;
    });
  }
});
