const { eq } = require('./harness');

const bytes = new TextEncoder().encode('héllo €');
eq(Array.from(bytes), [104, 195, 169, 108, 108, 111, 32, 226, 130, 172], 'encode');
eq(new TextDecoder().decode(bytes), 'héllo €', 'decode');
eq(new TextDecoder().decode(bytes.buffer), 'héllo €', 'decode buffer');
let threw = false; try { new TextDecoder('utf-8', { fatal: true }).decode(new Uint8Array([0xff])); } catch { threw = true; }
eq(threw, true, 'fatal');
const dest = new Uint8Array(4);
eq(new TextEncoder().encodeInto('a€', dest), { read: 2, written: 4 }, 'encodeInto');
eq([btoa('hello'), atob('aGVsbG8=')], ['aGVsbG8=', 'hello'], 'base64');

// native classes, WHATWG semantics
eq([TextEncoder, TextDecoder].every((c) => /\[native code\]/.test(Function.prototype.toString.call(c))), true, 'native classes');
eq([Object.prototype.toString.call(new TextEncoder()), Object.prototype.toString.call(new TextDecoder())], ['[object TextEncoder]', '[object TextDecoder]'], 'toStringTag');
eq(Object.keys(TextDecoder.prototype).sort(), ['decode', 'encoding', 'fatal', 'ignoreBOM'], 'enumerable members');
const errorOf = (f) => { try { f(); } catch (e) { return `${e.constructor.name}: ${e.message}`; } return 'no error'; };
eq(errorOf(() => TextDecoder()), "TypeError: Class constructor TextDecoder cannot be invoked without 'new'", 'call without new');
eq(errorOf(() => TextDecoder.prototype.decode.call({}, new Uint8Array())), 'TypeError: Illegal invocation', 'brand check');
eq(errorOf(() => new TextDecoder('utf-32')), 'RangeError: The encoding "utf-32" is not supported', 'unsupported label');
eq(errorOf(() => new TextDecoder().decode('x')), 'TypeError: The "input" argument must be an ArrayBuffer, SharedArrayBuffer or ArrayBufferView', 'bad input');
eq(errorOf(() => new TextEncoder().encodeInto('x', [])), 'TypeError: The "destination" argument must be an instance of Uint8Array', 'bad destination');
eq([' UTF8 ', 'unicode-1-1-utf-8', 'utf-16', 'UTF-16BE', 'latin1'].map((l) => new TextDecoder(l).encoding), ['utf-8', 'utf-8', 'utf-16le', 'utf-16be', 'windows-1252'], 'labels');
const fatal = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });
eq([fatal.fatal, fatal.ignoreBOM, new TextDecoder().fatal], [true, true, false], 'options');

const euro = new TextEncoder().encode('€');
const streaming = new TextDecoder();
eq([streaming.decode(euro.subarray(0, 1), { stream: true }), streaming.decode(euro.subarray(1, 2), { stream: true }), streaming.decode(euro.subarray(2))], ['', '', '€'], 'stream across calls');
eq(new TextDecoder().decode(euro.subarray(0, 2)), '\uFFFD', 'unfinished character at the end');
eq(new TextDecoder().decode(new Uint8Array([0x61, 0xff, 0x62])), 'a\uFFFDb', 'replacement');
eq(new TextDecoder().decode(new Uint8Array([0xef, 0xbb, 0xbf, 0x78])), 'x', 'BOM dropped');
eq(new TextDecoder('utf-8', { ignoreBOM: true }).decode(new Uint8Array([0xef, 0xbb, 0xbf, 0x78])), '\uFEFFx', 'ignoreBOM keeps it');
eq(new TextDecoder().decode(new DataView(bytes.buffer, 7, 3)), '€', 'DataView with an offset');
const utf16 = new Uint8Array([0x61, 0x00, 0x3d, 0xd8, 0x00, 0xde]);
const le = new TextDecoder('utf-16le');
eq([le.decode(utf16.subarray(0, 3), { stream: true }), le.decode(utf16.subarray(3))], ['a', '😀'], 'utf-16le stream');
eq(new TextDecoder('utf-16be').decode(new Uint8Array([0xfe, 0xff, 0x00, 0x68, 0x00, 0x69])), 'hi', 'utf-16be with BOM');
eq(new TextDecoder('ascii').decode(new Uint8Array([0x80, 0xe9])), '€é', 'windows-1252');
eq(errorOf(() => new TextDecoder('utf-16le', { fatal: true }).decode(new Uint8Array([0x00, 0xd8]))), 'TypeError: The encoded data was not valid for encoding utf-16le', 'fatal utf-16');
eq(Array.from(new TextEncoder().encode('\ud800')), [0xef, 0xbf, 0xbd], 'lone surrogate encodes as U+FFFD');
eq(new TextEncoder().encodeInto('€€', new Uint8Array(4)), { read: 1, written: 3 }, 'encodeInto never splits a character');

// Hermes: a garbage collection while an array was made left it pointing at its buffer's old place
const kept = [];
for (let i = 0; i < 100000; i++) {
  const old = kept[i % 1000];
  if (old && !(old.length === 6 && old.buffer.byteLength === 6 && new TextDecoder().decode(old) === String(100000 + i - 1000))) throw new Error(`array ${i - 1000} changed`);
  kept[i % 1000] = new TextEncoder().encode(String(100000 + i));
}
