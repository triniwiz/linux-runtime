const { eq } = require('./harness');

nativescript.ref();
const js = pthread_self().toString();
let calls = 0;
const thread = interop.alloc(8);
pthread_create(thread, null, () => {
  calls++;
  eq(pthread_self().toString(), js, "same thread");
  nativescript.unref();
  return null;
}, null);
setTimeout(() => eq(calls, 1, "called"), 50);
