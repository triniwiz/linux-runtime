// Builtin modules (`ns:` and their `node:` shims), as iOS and Android ship them.
(function (natives) {
  'use strict';
  const g = globalThis;
  const freeze = Object.freeze;
  const isObject = (v) => v !== null && typeof v === 'object';
  const register = natives.setBuiltin;

  const util = freeze({ inspect: natives.inspect, format: natives.format, TextEncoder: g.TextEncoder, TextDecoder: g.TextDecoder });
  register('ns:util', util);
  register('node:util', freeze({ ...util }));

  // ns:runtime keys; neither changes anything yet
  const config = new Map([
    ['releasedObjectPolicy', 'report'],
    ['debug', (g.process && g.process.env && g.process.env.NS_DEBUG) || ''],
  ]);
  register('ns:runtime', freeze({
    setConfig(key, value) {
      if (arguments.length < 2 || typeof key !== 'string') throw new TypeError('setConfig expects (key: string, value)');
      if (key === 'releasedObjectPolicy') {
        if (value !== 'report' && value !== 'throw') throw new TypeError(`'${key}' must be 'report' or 'throw'`);
      } else if (key === 'debug') {
        if (typeof value !== 'string') throw new TypeError(`'${key}' must be a comma-separated category string, or '' to disable tracing`);
      } else {
        throw new TypeError(`Unknown runtime config key: '${key}'`);
      }
      config.set(key, value);
    },
    getConfig(key) {
      if (typeof key !== 'string') throw new TypeError('getConfig expects (key: string)');
      if (!config.has(key)) throw new TypeError(`Unknown runtime config key: '${key}'`);
      return config.get(key);
    },
  }));

  // node:url
  const PATH_ARG = 'The "path" argument must be of type string or an instance of URL.';
  function fileURLToPath(input) {
    let href;
    if (typeof input === 'string') href = input;
    else if (isObject(input) && typeof input.href === 'string') href = input.href;
    else throw new TypeError(PATH_ARG);
    let url;
    try {
      url = new URL(href);
    } catch {
      throw new TypeError(PATH_ARG);
    }
    if (url.protocol !== 'file:') throw new TypeError('The URL must be of scheme file');
    if (url.hostname !== '' && url.hostname !== 'localhost') throw new TypeError('File URL host must be "localhost" or empty');
    if (/%2f/i.test(url.pathname)) throw new TypeError('File URL path must not include encoded / characters');
    return decodeURIComponent(url.pathname);
  }
  function pathToFileURL(path) {
    if (typeof path !== 'string') throw new TypeError('The "path" argument must be of type string.');
    if (!path.startsWith('/')) throw new TypeError('The "path" argument must be an absolute path.');
    const encoded = path.replace(/[\x00-\x20\x7f%?#\\"<>`{}]/g, (c) => '%' + c.charCodeAt(0).toString(16).toUpperCase().padStart(2, '0'));
    return new URL('file://' + encoded);
  }
  register('node:url', freeze({ fileURLToPath, pathToFileURL }));

  // ns:inspector loads on first use, but its intrinsics are taken now, before
  // app code could patch them.
  const intrinsics = {
    Error, Map, Set, String, TypeError,
    ArrayIsArray: Array.isArray,
    JSONStringify: JSON.stringify,
    NumberIsInteger: Number.isInteger,
    ObjectDefineProperty: Object.defineProperty,
    ObjectFreeze: Object.freeze,
    PromiseResolve: Promise.resolve,
    SymbolDispose: Symbol.dispose,
  };
  const methods = {
    ArrayPrototypeIndexOf: Array.prototype.indexOf,
    ArrayPrototypePush: Array.prototype.push,
    ArrayPrototypeSlice: Array.prototype.slice,
    ArrayPrototypeSplice: Array.prototype.splice,
    FunctionPrototypeApply: Function.prototype.apply,
    FunctionPrototypeCall: Function.prototype.call,
    MapPrototypeDelete: Map.prototype.delete,
    MapPrototypeGet: Map.prototype.get,
    MapPrototypeSet: Map.prototype.set,
    PromisePrototypeThen: Promise.prototype.then,
    RegExpPrototypeTest: RegExp.prototype.test,
    SetIteratorPrototypeNext: Object.getPrototypeOf(new Set().values()).next,
    SetPrototypeAdd: Set.prototype.add,
    SetPrototypeDelete: Set.prototype.delete,
    SetPrototypeHas: Set.prototype.has,
    SetPrototypeValues: Set.prototype.values,
    StringPrototypeIndexOf: String.prototype.indexOf,
    StringPrototypeSlice: String.prototype.slice,
  };
  const { bind, call } = Function.prototype;
  const { hrtime, print } = natives;
  const dateNow = Date.now;
  const engineDomains = ['Runtime', 'Debugger', 'Profiler', 'HeapProfiler', 'Console', 'Schema'];
  natives.setBuiltinLoader('ns:inspector', () => {
    const uncurryThis = bind.bind(call);
    const primordials = { ...intrinsics, PromiseResolve: bind.call(intrinsics.PromiseResolve, Promise) };
    for (const name in methods) primordials[name] = uncurryThis(methods[name]);
    const none = () => {};
    const unavailable = () => {
      throw new Error('The inspector is not available');
    };
    const binding = {
      available: false,
      attach: unavailable,
      passOn: none,
      addSubtype: () => 0,
      removeSubtype: none,
      connections: () => [],
      send: none,
      wrapObject: unavailable,
      unwrapObject: unavailable,
      releaseObjectGroup: unavailable,
      addInspectedObject: unavailable,
      captureStackTrace: none,
      checkDomain(name) {
        if (engineDomains.includes(name)) throw new Error(`The ${name} domain is implemented by the runtime`);
      },
      monotonicTime: () => Number(hrtime() / 1000n) / 1e6,
      wallTime: () => dateNow() / 1000,
      logError: (text) => print(2, `ns:inspector: ${text}`),
      ...natives.inspectorBinding?.(),
    };
    const exports = {};
    natives.inspectorModule()(exports, binding, freeze(primordials));
    return exports;
  });

  // ns:module: V8 carries the dev natives itself, the Node-API runner hands them out on first use
  const dev = natives.devHost ? () => natives.devHost() : natives.devConfigure ? () => natives : null;
  if (!dev) return;

  const fail = (message) => {
    throw new TypeError(message);
  };
  const plainObject = (v) => isObject(v) && !Array.isArray(v);

  function checkStrings(value, label) {
    if (!Array.isArray(value)) fail(`configureLoader: ${label} must be an array of strings`);
    value.forEach((s, i) => typeof s === 'string' || fail(`configureLoader: ${label}[${i}] must be a string`));
  }

  function checkSpecifierMap(map, section) {
    for (const [key, target] of Object.entries(map)) {
      if (key === '') fail(`configureLoader: ${section}: a specifier key must not be empty`);
      if (typeof target !== 'string') fail(`configureLoader: ${section}: the target for '${key}' must be a string`);
      if (target === '') fail(`configureLoader: ${section}: the target for '${key}' must not be empty`);
      if (key.endsWith('/') && !target.endsWith('/')) {
        fail(`configureLoader: ${section}: the target for '${key}' must end with '/' because the specifier key does`);
      }
    }
  }

  function importMapOf(value) {
    let map = value;
    if (typeof value === 'string' && value !== '') {
      if (value.trim() === '') fail('configureLoader: an import map must be a non-empty JSON object');
      try {
        map = JSON.parse(value);
      } catch (e) {
        fail(`configureLoader: an import map must be valid JSON: ${e.message}`);
      }
      if (!plainObject(map)) fail('configureLoader: an import map must be a JSON object');
    } else if (!plainObject(value)) {
      fail('configureLoader: importMap must be an object or a JSON string');
    }
    for (const section of Object.keys(map)) {
      if (section !== 'imports' && section !== 'scopes') {
        fail(`configureLoader: unsupported import-map section '${section}'; only "imports" and "scopes" are supported`);
      }
    }
    const imports = map.imports === undefined ? {} : map.imports;
    if (!plainObject(imports)) fail('configureLoader: the "imports" section must be an object');
    checkSpecifierMap(imports, 'imports');
    const scopes = map.scopes === undefined ? {} : map.scopes;
    if (!plainObject(scopes)) fail('configureLoader: the "scopes" section must be an object');
    for (const [scope, entries] of Object.entries(scopes)) {
      if (scope === '') fail('configureLoader: scopes: a scope key must not be empty');
      if (!plainObject(entries)) fail(`configureLoader: scopes: the map for scope '${scope}' must be an object`);
      checkSpecifierMap(entries, `scope '${scope}'`);
    }
    return { imports, scopes };
  }

  function configureLoader(config) {
    if (!plainObject(config)) fail('configureLoader expects a config object');
    const out = {};
    for (const key of Object.keys(config)) {
      const value = config[key];
      if (key === 'importMap') out.importMap = importMapOf(value);
      else if (key === 'volatilePatterns') {
        checkStrings(value, 'volatilePatterns');
        out.volatilePatterns = value;
      } else if (key === 'canonicalization') {
        if (!plainObject(value)) fail('configureLoader: canonicalization must be an object');
        for (const sub of ['stripParams', 'forPathPrefixes', 'preserveQueryFor']) {
          if (value[sub] !== undefined) checkStrings(value[sub], `canonicalization.${sub}`);
        }
        out.canonicalization = value;
      } else fail(`configureLoader: unknown option '${key}'`);
    }
    dev().devConfigure(JSON.stringify(out));
  }

  function invalidateModules(urls) {
    if (!Array.isArray(urls)) fail('invalidateModules expects an array of URL strings');
    urls.forEach((u, i) => typeof u === 'string' || fail(`invalidateModules: urls[${i}] must be a string`));
    dev().devInvalidate(urls.slice());
  }

  const BASE_ARG = "The argument 'filename' must be a file URL object, file URL string, or absolute path string.";
  function baseOf(filenameOrURL) {
    let base;
    if (typeof filenameOrURL === 'string') base = filenameOrURL;
    else if (isObject(filenameOrURL) && typeof filenameOrURL.href === 'string') base = filenameOrURL.href;
    else fail(BASE_ARG);
    if (/^https?:/i.test(base)) {
      fail(`createRequire() cannot take an http(s) URL (${base}): require() of a dev-served module is not supported. Pass an app-root file path and use import() for remote modules.`);
    }
    if (!(base.startsWith('/') || base.startsWith('file:') || base.startsWith('app:'))) fail(BASE_ARG);
    return base;
  }

  function createRequire(filenameOrURL) {
    if (arguments.length > 1 && arguments[1] !== undefined) fail('options are not supported on createRequire');
    return dev().devCreateRequire(baseOf(filenameOrURL));
  }

  const PUMP_OPTIONS = ['deadlineSeconds', 'onTimeout', 'pumpRunLoop'];
  function createPumpingRequire(filenameOrURL, options) {
    const base = baseOf(filenameOrURL);
    let deadlineSeconds = 60;
    let onTimeout = 'throw';
    if (options !== undefined) {
      if (!isObject(options)) fail('createPumpingRequire: options must be an object');
      for (const key of Object.keys(options)) {
        if (!PUMP_OPTIONS.includes(key)) fail(`createPumpingRequire: unknown option '${key}'`);
      }
      if (options.deadlineSeconds !== undefined) {
        deadlineSeconds = options.deadlineSeconds;
        if (typeof deadlineSeconds !== 'number' || !Number.isFinite(deadlineSeconds) || deadlineSeconds <= 0) {
          fail("createPumpingRequire: 'deadlineSeconds' must be a positive finite number");
        }
      }
      if (options.onTimeout !== undefined) {
        onTimeout = options.onTimeout;
        if (onTimeout !== 'throw' && onTimeout !== 'return-pending') {
          fail("createPumpingRequire: 'onTimeout' must be 'throw' or 'return-pending'");
        }
      }
      // the main loop always runs while waiting: native transports are on it
      if (options.pumpRunLoop !== undefined && typeof options.pumpRunLoop !== 'boolean') {
        fail("createPumpingRequire: 'pumpRunLoop' must be a boolean");
      }
    }
    return dev().devCreateRequire(base, { deadlineSeconds, returnPending: onTimeout === 'return-pending' });
  }

  register('ns:module', freeze({
    configureLoader,
    invalidateModules,
    getLoadedModuleUrls: () => dev().devLoaded(),
    createRequire,
    createPumpingRequire,
    // modules aren't cached over HTTP: every fetch is fresh
    setHttpCacheEnabled(enabled) {
      if (typeof enabled !== 'boolean') fail('setHttpCacheEnabled expects a boolean');
    },
    clearHttpCache() {},
    setDevBootComplete: (done) => dev().devSetBootComplete(!!done),
  }));
  register('node:module', freeze({ createRequire }));

  // ns:interop (rfcs#56): the members this runtime supports; a member a platform lacks is absent.
  const initializer = freeze({
    args: Symbol('interop.initializer.args'),
    native: Symbol('interop.initializer.native'),
  });
  const interopExports = { initializer };
  for (const name of ['Pointer', 'Reference', 'FunctionReference', 'sizeof', 'alloc', 'free', 'handleof', 'stringFromCString', 'types']) {
    if (g.interop && g.interop[name] !== undefined) interopExports[name] = g.interop[name];
  }
  if (typeof g.NativeClass === 'function') interopExports.NativeClass = g.NativeClass;
  if (g.interop && !('initializer' in g.interop)) {
    Object.defineProperty(g.interop, 'initializer', { value: initializer, enumerable: false });
  }
  register('ns:interop', freeze(interopExports));

  // ns:native (rfcs#58): a namespace is a metadata module (`ns:native/linux/Gtk`), exporting the
  // globals that module declares.
  const NATIVE_PREFIX = 'ns:native/';
  const PLATFORM = natives.platform;
  const views = new Map();
  const own = (o, k) => Object.prototype.hasOwnProperty.call(o, k);

  const parse = (specifier) => {
    if (typeof specifier !== 'string' || !specifier.startsWith(NATIVE_PREFIX)) return null;
    const parts = specifier.slice(NATIVE_PREFIX.length).split('/');
    if (parts.length < 2 || parts.length > 3 || parts.includes('')) return null;
    return { platform: parts[0], module: parts[1], name: parts[2] };
  };

  const member = (platform, module, name) => {
    if (platform !== PLATFORM || typeof name !== 'string' || natives.nativeModule(name) !== module) return undefined;
    try {
      return g[name];
    } catch {
      return undefined;
    }
  };

  const view = (platform, module) => {
    const key = `${platform}/${module}`;
    let ns = views.get(key);
    if (ns) return ns;
    const bind = (t, name) => {
      const value = member(platform, module, name);
      if (value !== undefined) Object.defineProperty(t, name, { value, writable: false, enumerable: false, configurable: false });
      return value;
    };
    ns = natives.nativeNamespace ? natives.nativeNamespace(platform === PLATFORM ? module : null) : new Proxy({}, {
      get: (t, name) => {
        const value = t[name];
        return value !== undefined || name in Object.prototype ? value : bind(t, name);
      },
      has: (t, name) => own(t, name) || name in Object.prototype || member(platform, module, name) !== undefined,
      getOwnPropertyDescriptor: (t, name) => (own(t, name) || bind(t, name) !== undefined ? Reflect.getOwnPropertyDescriptor(t, name) : undefined),
      set: () => false,
      defineProperty: () => false,
      deleteProperty: (t, name) => !(own(t, name) || member(platform, module, name) !== undefined),
      setPrototypeOf: () => false,
      preventExtensions: () => {
        throw new TypeError(`A native namespace object cannot be made non-extensible: ${NATIVE_PREFIX}${key}`);
      },
    });
    views.set(key, ns);
    return ns;
  };

  const invalid = (specifier, Ctor) =>
    new Ctor(`Invalid native namespace specifier '${specifier}': expected 'ns:native/<platform>/<namespace>' or 'ns:native/<platform>/<namespace>/<Name>'.`);

  const namespaceOf = (specifier, Ctor) => {
    const parsed = parse(specifier);
    if (!parsed || parsed.name !== undefined) throw invalid(specifier, Ctor);
    return view(parsed.platform, parsed.module);
  };

  const symbolOf = (specifier) => {
    const parsed = parse(specifier);
    if (!parsed || parsed.name === undefined) throw invalid(specifier, TypeError);
    return { parsed, value: member(parsed.platform, parsed.module, parsed.name) };
  };

  register('ns:native', freeze({
    namespace: (specifier) => namespaceOf(specifier, TypeError),
    resolve(specifier) {
      const { parsed, value } = symbolOf(specifier);
      if (value === undefined) {
        throw new Error(parsed.platform !== PLATFORM
          ? `'${specifier}' names another platform's namespace; this runtime is '${PLATFORM}'.`
          : `'${parsed.module}' does not export '${parsed.name}' in this app's metadata.`);
      }
      return value;
    },
    tryResolve: (specifier) => symbolOf(specifier).value,
  }));

  // `ns:native/...` modules aren't registry rows: the engines ask for them here.
  Object.defineProperty(g, '__nsNativeNamespace', { value: (specifier) => namespaceOf(specifier, Error), configurable: true });
});
