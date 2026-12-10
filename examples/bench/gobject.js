// GObject wrapper overhead micro benchmarks (no display needed): ns-linux examples/bench/gobject.js [filter]
const filter = process.argv[2];
function bench(name, fn, n = 1_000_000) {
  if (filter && !name.includes(filter)) return;
  for (let i = 0; i < 10_000; i++) fn(i);
  const t0 = performance.now();
  for (let i = 0; i < n; i++) fn(i);
  const ms = performance.now() - t0;
  console.log(`${name.padEnd(36)} ${(ms * 1e6 / n).toFixed(1).padStart(8)} ns/op`);
}

const action = g_simple_action_new('go', null);
let hits = 0;
action.connect('activate', () => { hits++; });
const store = g_list_store_new(G_TYPE_OBJECT);
store.append(action);

class Counter extends GObject {
  static properties = { count: { type: G_TYPE_INT, default: 0 } };
  static signals = { ticked: { params: [G_TYPE_INT] } };
}
const counter = new Counter();
counter.connect('ticked', () => { hits++; });

class Items extends GObject {
  static interfaces = [GListModelInterface];
  getItemType() { return G_TYPE_OBJECT; }
  getNItems() { return 3; }
  getItem() { return null; }
}
const items = new Items();

// methods and properties of native classes
bench('action.get_enabled()', () => action.get_enabled());
bench('action.get_name() -> string', () => action.get_name());
bench('action.set_enabled(bool)', (i) => action.set_enabled(i & 1));
bench('action.enabled (interface getter)', () => action.enabled);
bench('action.enabled = v (C setter)', (i) => { action.enabled = (i & 1) === 1; });
bench('store.nItems (GValue)', () => store.nItems);
bench('store.get_item(0) -> GObject', () => store.get_item(0));
bench('g_list_model_get_n_items(store)', () => g_list_model_get_n_items(store));

// C calling JS
bench('action.activate() -> JS handler', () => action.activate(null));
bench('counter.emit(signal, int)', (i) => counter.emit('ticked', i));
bench('JS vfunc from C (get_n_items)', () => g_list_model_get_n_items(items));
bench('JS property set (notify)', (i) => { counter.count = i; });

// lifetimes
bench('connect + disconnect', () => action.disconnect(action.connect('activate', () => {})), 100_000);
const busy = g_simple_action_new('busy', null);
if (!filter || 'connect + disconnect, 2000 live'.includes(filter)) for (let i = 0; i < 2000; i++) busy.connect('activate', () => {});
bench('connect + disconnect, 2000 live', () => action.disconnect(action.connect('activate', () => {})), 100_000);
// unannotated: the caller owns a reference, as in C
bench('g_simple_action_new() + unref', () => g_object_unref(g_simple_action_new('x', null)), 100_000);
bench('new Counter()', () => new Counter(), 100_000);
