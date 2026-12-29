const { eq } = require('./harness.js');
const worker = (name) => new Worker(`${__dirname}/workers/${name}`);
const once = (target, type) => new Promise((resolve) => target.addEventListener(type, resolve, { once: true }));

const cycle = { name: 'cycle' };
cycle.self = cycle;
const bytes = new Uint8Array([7, 8, 9]);
const sparse = [1];
sparse[3] = 4;
const message = {
  numbers: [1.5, -0, NaN, -Infinity, 2n ** 70n],
  text: 'é\u{1F600}\ud800"',
  nothing: undefined,
  sparse,
  map: new Map([[{ k: 1 }, new Set([1, 'two'])]]),
  date: new Date(Date.UTC(2020, 0, 1)),
  regexp: /a+/gi,
  error: new RangeError('out'),
  cycle,
  view: bytes.subarray(1),
  same: bytes.buffer,
  words: new Uint16Array([500, 600]),
  data: new DataView(bytes.buffer, 2),
  __proto__: { inherited: true },
};

// a promise that never settles would end the script early
const timeout = setTimeout(() => { throw new Error('timed out'); }, 20000);

(async () => {
  const echo = worker('echo.js');
  // posted before the worker started: queued
  echo.postMessage(message);
  const { data } = await once(echo, 'message');
  const m = data.echo;
  eq(data.length, 13, 'native calls in a worker');
  eq(m.numbers.map((n) => (Object.is(n, -0) ? '-0' : String(n))), ['1.5', '-0', 'NaN', '-Infinity', String(2n ** 70n)], 'numbers');
  eq([m.text === message.text, 'nothing' in m, m.nothing, m.inherited], [true, true, undefined, undefined], 'text and undefined');
  eq([m.sparse.length, 1 in m.sparse, m.sparse[3]], [4, false, 4], 'sparse array');
  const [[key, set]] = m.map;
  eq([m.map instanceof Map, key.k, set instanceof Set, [...set]], [true, 1, true, [1, 'two']], 'map and set');
  eq([m.date.getUTCFullYear(), m.regexp.source, m.regexp.flags], [2020, 'a+', 'gi'], 'date and regexp');
  eq([m.error instanceof RangeError, m.error.message], [true, 'out'], 'error');
  eq([m.cycle.self === m.cycle, m.cycle.name], [true, 'cycle'], 'cycle');
  eq([[...m.view], [...m.words], m.data.getUint8(0)], [[8, 9], [500, 600], 9], 'views');
  eq([m.view.buffer === m.same, m.same.byteLength], [true, 3], 'views keep sharing their buffer');

  for (const value of [() => {}, Symbol('s'), { deep: [new WeakMap()] }]) {
    let refused = false;
    try {
      echo.postMessage(value);
    } catch {
      refused = true;
    }
    eq(refused, true, 'refuses what cannot be cloned');
  }
  echo.postMessage({ last: true });
  await once(echo, 'message');

  // JSVM has no way to stop a running script
  if (!('jsvm' in process.versions)) {
    const spin = worker('spin.js');
    await once(spin, 'message');
    spin.terminate();
  }

  const failure = await once(worker('throws.mjs'), 'error');
  eq(failure.message.includes('worker failed'), true, 'error event');

  eq((await once(worker('nested.mjs'), 'message')).data, ['string', 5], 'ES module worker with a worker of its own');

  let missing = '';
  try {
    worker('missing.js');
  } catch (e) {
    missing = e.message;
  }
  eq(missing.startsWith('Worker script not found'), true, 'missing script');

  const { port1, port2 } = new MessageChannel();
  const received = new Promise((resolve) => (port2.onmessage = (e) => resolve(e.data)));
  port1.postMessage({ a: [1, 2] });
  eq(await received, { a: [1, 2] }, 'message channel');
  clearTimeout(timeout);
})();
