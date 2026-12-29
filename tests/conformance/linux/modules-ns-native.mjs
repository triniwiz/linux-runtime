// ns:native and ns:interop (NativeScript/rfcs#56, rfcs#58)
import { eq } from '../harness.js';
import { createRequire } from 'node:module';
import GLib from 'ns:native/linux/GLib';
import { namespace, resolve, tryResolve } from 'ns:native';
import { initializer, Pointer, NativeClass } from 'ns:interop';

const require = createRequire(import.meta.url);
const errorName = (f) => { try { f(); } catch (e) { return e.constructor.name; } return 'no error'; };

eq([GLib === namespace('ns:native/linux/GLib'), GLib === require('ns:native/linux/GLib'), (await import('ns:native/linux/GLib')).default === GLib],
  [true, true, true], 'one namespace object via import, require, import() and namespace()');
eq([GLib.g_object_unref === g_object_unref, resolve('ns:native/linux/GLib/g_object_unref') === g_object_unref],
  [true, true], 'members are the globals');
eq([GLib.gtk_widget_get_type === undefined, 'gtk_widget_get_type' in GLib, typeof namespace('ns:native/linux/Gtk').gtk_widget_get_type],
  [true, false, 'function'], "a namespace exports its own module's names");
eq([tryResolve('ns:native/linux/GLib/nope') === undefined, 'nope' in GLib, 'g_object_unref' in GLib, Object.keys(GLib).length, Object.getPrototypeOf(GLib) === Object.prototype],
  [true, false, true, 0, true], 'absent names, enumeration and prototype');
eq([errorName(() => { GLib.g_object_unref = 1; }), errorName(() => { delete GLib.g_object_unref; }), errorName(() => Object.freeze(GLib))],
  ['TypeError', 'TypeError', 'TypeError'], 'read-only and extensible');
eq(namespace('ns:native/ios/UIKit').UIView === undefined, true, "another platform's namespace exports nothing");
eq([errorName(() => namespace('ns:native/linux')), errorName(() => namespace('ns:native/linux/GLib/g_free')), errorName(() => require('ns:native/linux/GLib/g_free')), errorName(() => resolve('ns:native/linux/GLib/nope'))],
  ['TypeError', 'TypeError', 'Error', 'Error'], 'malformed specifiers and missing symbols');

eq([typeof initializer.args, typeof initializer.native, Object.isFrozen(initializer), globalThis.interop.initializer === initializer],
  ['symbol', 'symbol', true, true], 'ns:interop initializer');
eq([Pointer === globalThis.interop.Pointer, NativeClass === globalThis.NativeClass, Object.isFrozen(require('ns:interop'))],
  [true, true, true], 'ns:interop members are the globals');
