const { eq } = require('../harness');
// JSC has no native constructor subclassing
if ('jsc' in process.versions) return;

// workers registering classes of the same name at the same time each get a name of their own
const timeout = setTimeout(() => { throw new Error('timed out'); }, 20000);
const workers = 4;
const started = interop.alloc(4);

const registered = Array.from({ length: workers }, () => new Promise((resolve, reject) => {
  const worker = new Worker(`${__dirname}/../workers/gobject-names.js`);
  worker.onmessage = (e) => { worker.terminate(); resolve(e.data); };
  worker.onerror = (e) => reject(new Error(e.message));
  worker.postMessage({ workers, started: started.toBigInt() });
}));

Promise.all(registered).then((lists) => {
  eq(g_atomic_int_get(started), workers, 'started together');
  const names = lists.flat();
  eq([names.length, new Set(names).size], [workers * 100, workers * 100], 'every class has its own name');
  eq([names.includes('SharedName'), names.every((name) => /^SharedName(_\d+)?$/.test(name))], [true, true], 'names derive from the class');
  clearTimeout(timeout);
});
