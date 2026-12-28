// C calls, callbacks and struct access: ns-linux harmonyos/bench/ffi.js [filter]
const { call, done } = require('./harness.js');

const buf = new Uint8Array(64).fill(65);
buf[63] = 0;
const view = interop.alloc(64);
const out = interop.alloc(64);

call('empty JS call', () => {});

call('abs(int)', (i) => abs(-i));
call('abs(int), caller not inlined', (i) => abs(-i), { inlined: false });
call('sqrt(double)', (i) => sqrt(i));
call('getpid()', () => getpid());
call('labs(long)', (i) => labs(-i));
call('memcmp(buffer, buffer, size)', () => memcmp(buf, buf, 16));
call('memchr(ptr, int, size) -> Pointer', () => memchr(view, 0, 64));
call('strlen(string)', () => strlen('hello world'));
call('strcmp(string, string)', () => strcmp('nativescript', 'nativescript'));
call('getenv(string) -> Pointer', () => getenv('HOME'));
call('div(int, int) -> struct', (i) => div(i, 7));
call('snprintf(buf, n, "%d", int)', (i) => snprintf(out, 64, '%d', i));

const t = new tm({ tm_year: 100 });
call('struct field read', () => t.tm_year);
call('struct field write', (i) => { t.tm_year = i; });

const items = new Uint8Array(16);
const cmp = () => 0;
call('qsort(16, js comparator)', () => qsort(items, 16, 1, cmp));

done();
