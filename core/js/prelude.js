(function (natives) {
  'use strict';
  const print = natives.print;
  const g = globalThis;
  const define = (name, value) =>
    Object.defineProperty(g, name, { value, writable: true, configurable: true, enumerable: false });

  define('global', g);

  // Used by the metadata for C enums
  Object.defineProperty(g, '__tsEnum', {
    writable: false,
    enumerable: false,
    configurable: false,
    value: function (obj) {
      const result = {};
      const keys = Object.keys(obj);
      for (let i = 0; i < keys.length; i++) {
        const key = keys[i];
        result[key] = obj[key];
        result[obj[key]] = key;
      }
      return result;
    },
  });

  function inspect(value, depth, seen, nested) {
    switch (typeof value) {
      case 'string':
        return nested ? JSON.stringify(value) : value;
      case 'number':
        return Object.is(value, -0) ? '-0' : String(value);
      case 'bigint':
        return `${value}n`;
      case 'boolean':
      case 'undefined':
        return String(value);
      case 'symbol':
        return value.toString();
      case 'function':
        return `[Function: ${value.name || '(anonymous)'}]`;
    }
    if (value === null) return 'null';
    if (value instanceof interop.Pointer) return value.toString();
    if (value instanceof Error) return value.stack || String(value);
    if (value instanceof Date) return value.toISOString();
    if (value instanceof RegExp) return String(value);
    if (seen.includes(value)) return '[Circular]';
    // struct views: fields are accessors on the prototype
    if (typeof value.toJSON === 'function' && Object.keys(value).length === 0) {
      const ctor = Object.getPrototypeOf(value)?.constructor;
      return `${ctor && ctor.name ? ctor.name + ' ' : ''}${inspect(value.toJSON(), depth, seen.concat([value]), true)}`;
    }
    if (depth > 2) return Array.isArray(value) ? '[Array]' : '[Object]';
    seen = seen.concat([value]);
    if (ArrayBuffer.isView(value) && !(value instanceof DataView)) {
      return `${value.constructor.name}(${value.length}) [ ${Array.from(value).join(', ')} ]`;
    }
    if (Array.isArray(value)) {
      return `[ ${value.map((v) => inspect(v, depth + 1, seen, true)).join(', ')} ]`;
    }
    if (value instanceof Map) {
      const entries = Array.from(value, ([k, v]) => `${inspect(k, depth + 1, seen, true)} => ${inspect(v, depth + 1, seen, true)}`);
      return `Map(${value.size}) { ${entries.join(', ')} }`;
    }
    if (value instanceof Set) {
      return `Set(${value.size}) { ${Array.from(value, (v) => inspect(v, depth + 1, seen, true)).join(', ')} }`;
    }
    const keys = Object.keys(value);
    const proto = Object.getPrototypeOf(value);
    const name = proto && proto !== Object.prototype && proto.constructor && proto.constructor.name;
    const body = keys.map((k) => `${/^[A-Za-z_$][\w$]*$/.test(k) ? k : JSON.stringify(k)}: ${inspect(value[k], depth + 1, seen, true)}`);
    const prefix = name ? `${name} ` : '';
    return body.length ? `${prefix}{ ${body.join(', ')} }` : `${prefix}{}`;
  }

  const num = (n) => (Object.is(n, -0) ? '-0' : String(n));

  function format(args) {
    let i = 0;
    let out = '';
    if (typeof args[0] === 'string' && args[0].includes('%')) {
      i = 1;
      out = args[0].replace(/%[sdifjoOc%]/g, (m) => {
        if (m === '%%') return '%';
        if (i >= args.length) return m;
        const v = args[i++];
        switch (m) {
          case '%s': return typeof v === 'string' ? v : inspect(v, 0, [], false);
          case '%d': return typeof v === 'bigint' ? `${v}n` : typeof v === 'symbol' ? 'NaN' : num(Number(v));
          case '%i': return typeof v === 'bigint' ? `${v}n` : typeof v === 'symbol' ? 'NaN' : num(parseInt(v));
          case '%f': return typeof v === 'symbol' ? 'NaN' : num(parseFloat(v));
          case '%j': return JSON.stringify(v);
          case '%c': return '';
          default: return inspect(v, 0, [], true);
        }
      });
    }
    for (; i < args.length; i++) {
      out += (out.length ? ' ' : '') + inspect(args[i], 0, [], false);
    }
    return out;
  }

  // ns:util's, so console and the module share one formatter
  natives.inspect = (value, options) => {
    const depth = options && typeof options.depth === 'number' ? options.depth : 2;
    return inspect(value, 2 - depth, [], true);
  };
  natives.format = (...args) => format(args);

  const counts = new Map();
  const timers = new Map();
  // V8's console reports to the inspector (DevTools)
  const devtools = g.console;
  const out = (method, stream, args) => {
    print(stream, format(args));
    devtools?.[method]?.(...args);
  };
  const console = {
    log: (...args) => out('log', 1, args),
    info: (...args) => out('info', 1, args),
    debug: (...args) => out('debug', 1, args),
    warn: (...args) => out('warn', 2, args),
    error: (...args) => out('error', 2, args),
    dir: (value) => print(1, inspect(value, 0, [], true)),
    trace: (...args) => print(2, `Trace: ${format(args)}\n${new Error().stack.split('\n').slice(2).join('\n')}`),
    assert: (cond, ...args) => {
      if (!cond) print(2, `Assertion failed${args.length ? ': ' + format(args) : ''}`);
    },
    count: (label = 'default') => {
      const n = (counts.get(label) || 0) + 1;
      counts.set(label, n);
      print(1, `${label}: ${n}`);
    },
    time: (label = 'default') => timers.set(label, Date.now()),
    timeEnd: (label = 'default') => {
      const start = timers.get(label);
      if (start !== undefined) {
        timers.delete(label);
        print(1, `${label}: ${Date.now() - start}ms`);
      }
    },
  };
  define('console', console);

  // DevTools domains implemented in JS (core's inspector_modules: Network, DOM, CSS).
  // Instances exist only while an inspector runs; other engines just keep the API.
  (() => {
    const domains = new Map();
    const send = (message) => natives.inspectorSend?.(message);
    // false passes the command on to V8, which answers that it doesn't know it
    const route = (text, connection, mark) => {
      const { id, method, params } = JSON.parse(text);
      const dot = method.indexOf('.');
      const domain = method.slice(0, dot);
      const command = method.slice(dot + 1);
      const target = domains.get(domain);
      const fn = target?.[command];
      if (typeof fn !== 'function') return false;
      // ns:inspector counts the frontend as having the domain enabled
      const settled = (ok) => {
        if (command === 'enable' ? ok : command === 'disable' && !ok) natives.inspectorEnabled(domain, connection, mark);
      };
      const reply = (body) => natives.inspectorSend(JSON.stringify({ id, ...body }), connection);
      const fail = (e) => {
        settled(false);
        reply({ error: { code: -32000, message: String(e?.message ?? e) } });
      };
      const done = (result) => {
        settled(true);
        reply({ result: result ?? {} });
      };
      // a synchronous answer also works at a breakpoint, where promise callbacks don't run
      try {
        const result = fn.call(target, params);
        if (typeof result?.then === 'function') Promise.resolve(result).then(done, fail);
        else done(result);
      } catch (e) {
        fail(e);
      }
      return true;
    };
    define('__registerDomainDispatcher', (domain, klass) => {
      if (!natives.inspectorActive?.()) return;
      domains.set(domain, new klass());
      natives.inspectorRegister(domain, route);
    });
    define('__inspectorSendEvent', (message) => send(typeof message === 'string' ? message : JSON.stringify(message)));
    // CDP MonotonicTime: seconds
    define('__inspectorTimestamp', () => performance.now() / 1000);
  })();
  // Read-only app files: the mounted app.nsbundle, else the app folder on disk.
  if (natives.bundleInfo) {
    const info = () => natives.bundleInfo();
    let decoder;
    define(
      '__nsBundle',
      Object.freeze({
        get mounted() { return info()[0]; },
        get root() { return info()[1]; },
        get sealed() { return info()[2]; },
        get unpackedRoot() { return info()[3]; },
        /** Inside the mounted bundle's root, where writes must fail. */
        contains(path) {
          const [mounted, root] = info();
          path = String(path);
          return mounted && (path === root || path.startsWith(root + '/') || path.startsWith('~/'));
        },
        read: (path) => natives.bundleRead(String(path)),
        readText: (path) => (decoder ??= new TextDecoder()).decode(natives.bundleRead(String(path))),
        exists: (path) => natives.bundleStat(String(path)) !== undefined,
        stat(path) {
          const s = natives.bundleStat(String(path));
          return s && { isFile: !s[0], isDirectory: s[0], size: s[1], bundled: s[2], unpacked: s[3] };
        },
        list: (path) => natives.bundleList(String(path)),
        realpath: (path) => natives.bundleRealpath(String(path)) ?? null,
      }),
    );
  }
});
