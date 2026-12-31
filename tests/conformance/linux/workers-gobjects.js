const { eq } = require('../harness');

// the objects a worker made are finalized when it ends; those it shared keep working without it
const timeout = setTimeout(() => { throw new Error('timed out'); }, 20000);
const until = async (done, what) => {
  for (let i = 0; !done(); i++) {
    if (i === 500) throw new Error(what());
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
};

async function run(how, classes) {
  const action = g_simple_action_new('shared', null);
  const store = g_list_store_new(G_TYPE_OBJECT);
  const finalized = interop.alloc(4);
  const freed = () => g_atomic_int_get(finalized);
  const worker = new Worker(`${__dirname}/../workers/gobjects.js`);
  const ready = new Promise((resolve, reject) => {
    worker.onmessage = (e) => resolve(e.data);
    worker.onerror = (e) => reject(new Error(e.message));
  });
  worker.postMessage({ how, classes, action: action.toBigInt(), store: store.toBigInt(), finalized: finalized.toBigInt() });
  const created = await ready;
  if (how === 'terminate') worker.terminate();
  await until(() => freed() >= created, () => `${how}: ${freed()} of ${created} objects finalized`);
  eq(freed(), created, `${how}: finalized once`);

  // its handler would run in a runtime that is gone
  g_action_activate(action, null);
  if (classes) {
    const group = g_list_model_get_item(store, 0);
    eq([g_action_group_get_action_enabled(group, 'none'), g_action_group_has_action(group, 'none')], [0, 0], `${how}: an object that outlives its class's worker`);
    g_object_unref(group);
  }
  g_list_store_remove_all(store);
}

(async () => {
  // JSC has no native constructor subclassing
  const classes = !('jsc' in process.versions);
  for (const how of ['close', 'terminate']) for (let i = 0; i < 3; i++) await run(how, classes);
  clearTimeout(timeout);
})();
