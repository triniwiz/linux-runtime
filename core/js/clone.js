// Worker messages for engines without a structured clone serializer: JSON, with the bytes of
// array buffers beside it. Anything JSON can't hold is an array starting with a tag.
(function (natives) {
  'use strict';
  const { parse, stringify } = JSON;
  const { workerPost, workerSetDispatch } = natives;
  const brand = (value) => Object.prototype.toString.call(value).slice(8, -1);
  const views = {};
  for (const name of [
    'Int8Array', 'Uint8Array', 'Uint8ClampedArray', 'Int16Array', 'Uint16Array', 'Int32Array', 'Uint32Array',
    'Float16Array', 'Float32Array', 'Float64Array', 'BigInt64Array', 'BigUint64Array',
  ]) {
    if (globalThis[name]) views[name] = globalThis[name];
  }
  const errors = { Error, EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError };

  const refuse = (value) => {
    let text;
    try {
      text = typeof value === 'object' ? `#<${value.constructor?.name || 'Object'}>` : String(value);
    } catch {
      text = brand(value);
    }
    throw new DOMException(`${text} could not be cloned.`, 'DataCloneError');
  };

  function encode(root, buffers) {
    const seen = new Map();
    const entries = (object) => Object.keys(object).map((key) => [key, write(object[key])]);
    const write = (value) => {
      switch (typeof value) {
        case 'string':
        case 'boolean':
          return value;
        case 'undefined':
          return ['undefined'];
        case 'number':
          return Number.isFinite(value) && !Object.is(value, -0) ? value : ['number', Object.is(value, -0) ? '-0' : String(value)];
        case 'bigint':
          return ['bigint', String(value)];
        case 'object':
          break;
        default:
          refuse(value);
      }
      if (value === null) return null;
      if (seen.has(value)) return ['seen', seen.get(value)];
      seen.set(value, seen.size);
      if (Array.isArray(value)) {
        const keys = Object.keys(value);
        return keys.length === value.length && keys.every((key, i) => key === String(i))
          ? ['array', value.map(write)]
          : ['sparse', value.length, entries(value)];
      }
      if (ArrayBuffer.isView(value)) {
        const kind = value instanceof DataView ? 'DataView' : value[Symbol.toStringTag];
        return ['view', kind, write(value.buffer), value.byteOffset, kind === 'DataView' ? value.byteLength : value.length];
      }
      if (value instanceof ArrayBuffer) return ['buffer', buffers.push(value) - 1];
      if (value instanceof Map) return ['map', [...value].map(([k, v]) => [write(k), write(v)])];
      if (value instanceof Set) return ['set', [...value].map(write)];
      if (value instanceof Date) return ['date', write(value.getTime())];
      if (value instanceof RegExp) return ['regexp', value.source, value.flags];
      if (value instanceof Error) {
        const own = ['message', 'stack', 'cause'].filter((key) => key !== 'cause' ? value[key] !== undefined : Object.hasOwn(value, key));
        return ['error', errors[value.name] ? value.name : 'Error', own.map((key) => [key, write(key === 'cause' ? value.cause : String(value[key]))])];
      }
      if (value instanceof Number || value instanceof String || value instanceof Boolean) return ['boxed', write(value.valueOf())];
      if (value instanceof interop.Pointer || typeof value.then === 'function' || /^(Weak|Shared|Generator|Symbol)/.test(brand(value))) refuse(value);
      return ['object', entries(value)];
    };
    return stringify(write(root));
  }

  function decode(text, buffers) {
    const seen = [];
    const keep = (value) => (seen.push(value), value);
    const fill = (target, list) => {
      for (const [key, value] of list) {
        Object.defineProperty(target, key, { value: read(value), writable: true, enumerable: true, configurable: true });
      }
      return target;
    };
    const readers = {
      undefined: () => undefined,
      number: (text) => Number(text),
      bigint: (text) => BigInt(text),
      seen: (index) => seen[index],
      object: (list) => fill(keep({}), list),
      sparse: (length, list) => fill(keep(new Array(length)), list),
      array(items) {
        const array = keep([]);
        for (const item of items) array.push(read(item));
        return array;
      },
      map(list) {
        const map = keep(new Map());
        for (const [key, value] of list) map.set(read(key), read(value));
        return map;
      },
      set(items) {
        const set = keep(new Set());
        for (const item of items) set.add(read(item));
        return set;
      },
      buffer: (index) => keep(buffers[index]),
      view(kind, buffer, offset, length) {
        const index = seen.push(null) - 1;
        const View = kind === 'DataView' ? DataView : views[kind];
        return (seen[index] = new View(read(buffer), offset, length));
      },
      date: (time) => keep(new Date(read(time))),
      regexp: (source, flags) => keep(new RegExp(source, flags)),
      error(name, list) {
        const error = keep(new errors[name]());
        for (const [key, value] of list) {
          Object.defineProperty(error, key, { value: read(value), writable: true, enumerable: false, configurable: true });
        }
        return error;
      },
      boxed: (value) => keep(Object(read(value))),
    };
    const read = (value) => (Array.isArray(value) ? readers[value[0]](...value.slice(1)) : value);
    return read(parse(text));
  }

  natives.workerPost = (id, value) => {
    const buffers = [];
    workerPost(id, encode(value, buffers), buffers);
  };
  natives.workerSetDispatch = (dispatch) =>
    workerSetDispatch((id, type, data, buffers) => {
      if (type === 'message') {
        try {
          data = decode(data, buffers);
        } catch (e) {
          type = 'messageerror';
          data = String(e);
        }
      }
      dispatch(id, type, data);
    });
});
