const { eq } = require('../harness');

// C names are defaults: scripts can define their own globals with them, before or after first use.
const original = g_get_host_name;
eq(typeof original, 'function', 'resolved');
globalThis.g_get_host_name = () => 'mine';
eq(g_get_host_name(), 'mine', 'assigned after first use');
globalThis.g_get_host_name = original;

globalThis.g_get_user_name = 1;
eq(g_get_user_name, 1, 'assigned before first use');

// how DOM libraries register their element classes
Object.assign(globalThis, { g_get_real_name: 2 });
eq(g_get_real_name, 2, 'Object.assign over a C name');

eq(typeof g_get_prgname, 'function', 'resolved again');
eq(Object.keys(globalThis).includes('g_get_prgname'), false, 'not enumerable');
