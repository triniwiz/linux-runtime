const { eq } = require('./harness');

// C names are defaults: scripts can define their own globals with them, before or after first use.
const original = getppid;
eq(typeof original, 'function', 'resolved');
globalThis.getppid = () => 'mine';
eq(getppid(), 'mine', 'assigned after first use');
globalThis.getppid = original;

globalThis.getlogin = 1;
eq(getlogin, 1, 'assigned before first use');

// how DOM libraries register their element classes
Object.assign(globalThis, { getpgrp: 2 });
eq(getpgrp, 2, 'Object.assign over a C name');

eq(typeof getuid, 'function', 'resolved again');
eq(Object.keys(globalThis).includes('getuid'), false, 'not enumerable');
