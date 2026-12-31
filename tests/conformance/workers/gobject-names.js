onmessage = ({ data: { workers, started } }) => {
  const count = new interop.Pointer(started);
  g_atomic_int_inc(count);
  while (g_atomic_int_get(count) < workers);
  const names = [];
  for (let i = 0; i < 100; i++) {
    const SharedName = NativeClass(class SharedName extends GObject {});
    new SharedName();
    names.push(g_type_name(SharedName.$gtype));
  }
  postMessage(names);
};
