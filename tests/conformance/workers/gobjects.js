onmessage = ({ data: { how, classes, action, store, finalized } }) => {
  const pointer = (address) => new interop.Pointer(address);
  const count = dlsym(null, 'g_atomic_int_inc');
  let created = 0;
  // still referenced when the worker ends
  const keep = (globalThis.keep = []);
  const track = (object) => {
    keep.push(object);
    g_object_weak_ref(object, count, pointer(finalized));
    created++;
    return object;
  };
  // the runtime's reference is the only one left
  const made = (object) => {
    track(object);
    g_object_unref(object);
    return object;
  };
  for (let i = 0; i < 50; i++) made(g_simple_action_new('a', null));
  const list = made(g_list_store_new(G_TYPE_OBJECT));
  for (const object of keep.slice(0, 50)) list.append(object);
  g_object_set_data_full(keep[0], 'destructor', pointer(1), interop.callback(() => { throw new Error('destructor'); }, { returns: interop.types.void, args: [interop.types.pointer] }));
  // a handler referring to its own object
  const self = made(g_simple_action_new('self', null));
  self.connect('activate', () => self.get_name());
  g_signal_connect(pointer(action), 'activate', () => { throw new Error('handler of a worker that ended'); });

  if (classes) {
    // neither runs once the worker ended
    const Item = NativeClass({ linux: { interfaces: [GActionGroupInterface] } })(class Item extends GSimpleActionGroup {
      static properties = { label: { type: 'gchararray', default: 'x' } };
      static signals = { changed: {} };
      get_action_enabled() { return 1; }
      dispose() { super.dispose(); }
    });
    const Child = NativeClass(class Child extends Item {});
    for (const Class of [Item, Child]) {
      for (let i = 0; i < 20; i++) {
        const item = track(new Class());
        item.label = `item ${i}`;
        item.connect('changed', () => item.label);
        item.connect('notify::label', () => item.label);
        list.append(item);
      }
    }
    const shared = new Child();
    if (g_action_group_get_action_enabled(shared, 'none') !== 1) throw new Error('not overridden');
    g_list_store_append(pointer(store), shared);
  }
  postMessage(created);
  if (how === 'close') close();
};
