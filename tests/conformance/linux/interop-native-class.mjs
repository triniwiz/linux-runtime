// NativeClass and initializer on GObject subclasses (NativeScript/rfcs#56)
import { eq } from '../harness.js';
import { NativeClass, initializer } from 'ns:interop';

const errorOf = (f) => { try { f(); } catch (e) { return `${e.constructor.name}: ${e.message}`; } return 'no error'; };
const warnings = [];
const warn = console.warn;
console.warn = (message) => warnings.push(String(message));

const Named = NativeClass({ name: 'NsNamedObject' })(class Named extends GObject {});
new Named();
eq(g_type_name(Named.$gtype), 'NsNamedObject', 'name sets the GType name');

const Items = NativeClass({ linux: { interfaces: [GListModelInterface] } })(class Items extends GObject {
  getItemType() { return G_TYPE_OBJECT; }
  getNItems() { return 3; }
  getItem() { return null; }
});
eq(g_list_model_get_n_items(new Items()), 3, 'linux.interfaces implements interfaces');

let seen;
const Owned = NativeClass(class Owned extends GObject {
  static properties = { count: { type: G_TYPE_INT, default: 0 } };
  constructor(options) {
    super(options);
    seen = options;
    if (!options[initializer.native]) this.owner = options.owner;
  }
});
const owned = new Owned({ owner: 'me', [initializer.args]: { count: 5 } });
eq([owned.count, owned.owner], [5, 'me'], '[initializer.args] holds the construct properties, string keys are the class\'s own');
eq(new Owned({ count: 7 }).count, 7, 'without [initializer.args], string keys are construct properties');
eq(new Owned({ [initializer.args]: undefined }).count, 0, 'empty [initializer.args]');

seen = undefined;
const born = g_object_new_with_properties(Owned.$gtype, 0, null, null);
const init = seen && seen[initializer.native];
eq([born instanceof Owned, typeof init, Object.isFrozen(init), init && init.args.length, seen && seen[initializer.args], born.owner],
  [true, 'object', true, 0, undefined, undefined], 'a GObject native code created runs its constructor with [initializer.native]');

NativeClass({ name: 'NsEagerObject', eager: true })(class Eager extends GObject {});
eq(g_type_from_name('NsEagerObject') !== 0, true, 'eager registers when decorated');

eq(errorOf(() => NativeClass({ interfaces: [] })), 'no error', 'options are checked when applied');
eq([
  errorOf(() => NativeClass({ interfaces: [] })(class extends GObject {})),
  errorOf(() => NativeClass({ id: 1 })(class extends GObject {})),
  errorOf(() => NativeClass({ name: '' })(class extends GObject {})),
  errorOf(() => NativeClass({ linux: { interfaces: GListModelInterface } })(class extends GObject {})),
  errorOf(() => NativeClass(5)),
  errorOf(() => NativeClass({ eager: true })(class NotNative {})),
].map((e) => e.split(':')[0]), ['TypeError', 'TypeError', 'TypeError', 'TypeError', 'TypeError', 'TypeError'], 'invalid options');

eq(warnings, [], 'decorated classes warn about nothing');
class Plain extends GObject {}
new Plain();
class Legacy extends GObject {
  static GTypeName = 'NsLegacyObject';
  static interfaces = [GListModelInterface];
  getItemType() { return G_TYPE_OBJECT; }
  getNItems() { return 1; }
  getItem() { return null; }
}
NativeClass(Legacy);
new Legacy();
eq([g_type_name(Legacy.$gtype), g_list_model_get_n_items(new Legacy())], ['NsLegacyObject', 1], 'deprecated statics still apply');
eq(warnings.map((w) => w.match(/"(\w+)"[^.]*?(not decorated|static \w+)/).slice(1).join(' ')),
  ['Plain not decorated', 'Legacy static interfaces', 'Legacy static GTypeName'], 'undecorated classes and deprecated statics warn');
console.warn = warn;

// an older build's ES5 output: NativeClass stripped by its bundler, constructor called with options by native code
console.warn = (message) => warnings.push(String(message));
warnings.length = 0;
let es5Args;
const Es5 = (function (_super) {
  function Es5() {
    es5Args = arguments.length;
    return _super.call(this) || this;
  }
  Object.setPrototypeOf(Es5, _super);
  Es5.prototype = Object.create(_super.prototype, { constructor: { value: Es5, writable: true, configurable: true } });
  return Es5;
})(GObject);
const es5 = new Es5();
g_object_new_with_properties(Es5.$gtype, 0, null, null);
eq([es5 instanceof Es5, es5Args, warnings], [true, 1, []], 'ES5 classes from older builds register without warnings');
console.warn = warn;
