// ns:native and ns:interop (NativeScript/rfcs#56, rfcs#58)
import { eq } from '../harness.js';
import { createRequire } from 'node:module';
import libc from 'ns:native/harmonyos/libc';
import { namespace, resolve, tryResolve } from 'ns:native';
import { initializer, Pointer } from 'ns:interop';

const require = createRequire(import.meta.url);
const errorName = (f) => { try { f(); } catch (e) { return e.constructor.name; } return 'no error'; };

eq([libc === namespace('ns:native/harmonyos/libc'), libc === require('ns:native/harmonyos/libc'), (await import('ns:native/harmonyos/libc')).default === libc],
  [true, true, true], 'one namespace object via import, require, import() and namespace()');
eq([libc.strlen === strlen, resolve('ns:native/harmonyos/libc/strlen') === strlen],
  [true, true], 'members are the globals');
eq([libc.ArkUI_ColorStrategy === undefined, 'ArkUI_ColorStrategy' in libc, typeof namespace('ns:native/harmonyos/arkui').ArkUI_ColorStrategy],
  [true, false, 'object'], "a namespace exports its own module's names");
eq([tryResolve('ns:native/harmonyos/libc/nope') === undefined, 'nope' in libc, 'strlen' in libc, Object.keys(libc).length, Object.getPrototypeOf(libc) === Object.prototype],
  [true, false, true, 0, true], 'absent names, enumeration and prototype');
eq([errorName(() => { libc.strlen = 1; }), errorName(() => { delete libc.strlen; }), errorName(() => Object.freeze(libc))],
  ['TypeError', 'TypeError', 'TypeError'], 'read-only and extensible');
eq(namespace('ns:native/ios/UIKit').UIView === undefined, true, "another platform's namespace exports nothing");
eq([errorName(() => namespace('ns:native/harmonyos')), errorName(() => namespace('ns:native/harmonyos/libc/free')), errorName(() => require('ns:native/harmonyos/libc/free')), errorName(() => resolve('ns:native/harmonyos/libc/nope'))],
  ['TypeError', 'TypeError', 'Error', 'Error'], 'malformed specifiers and missing symbols');

eq([typeof initializer.args, typeof initializer.native, Object.isFrozen(initializer), globalThis.interop.initializer === initializer],
  ['symbol', 'symbol', true, true], 'ns:interop initializer');
eq([Pointer === globalThis.interop.Pointer, Object.isFrozen(require('ns:interop'))],
  [true, true], 'ns:interop members are the globals');
