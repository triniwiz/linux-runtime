const { eq } = require('../harness');

// functions of a type are methods of its objects, named without the type's prefix
const action = g_simple_action_new('go', null);
eq(action.get_name(), 'go', 'method');
action.set_enabled(0);
eq(g_action_get_enabled(action), 0, 'method calls the C function');

// GObject properties, camelCase
eq(action.enabled, false, 'property');
action.enabled = true;
eq([action.enabled, action.parameterType], [true, null], 'property set');
const setter = Object.getOwnPropertyDescriptor(GSimpleAction.prototype, 'enabled').set;
// JSC's native functions have no names
if (g_simple_action_set_enabled.name) eq(setter.name, 'g_simple_action_set_enabled', 'written by the C setter when there is one');
const throws = (f) => { try { f(); return false; } catch (e) { return e.constructor.name; } };
eq(throws(() => { 'use strict'; action.name = 'other'; }), 'TypeError', 'construct-only properties are read-only');
eq(action.name, 'go', 'unchanged');

// inherited and interface methods
const menu = g_menu_new();
menu.append('A', 'app.a');
eq(menu.get_n_items(), 1, 'parent class method');
const store = g_list_store_new(G_TYPE_OBJECT);
store.append(menu);
eq([store.get_n_items(), store.get_item_type() === G_TYPE_OBJECT], [1, true], 'interface method');

// signals
const seen = [];
const id = action.connect('activate', (self) => seen.push(self === action));
action.activate(null);
action.disconnect(id);
action.activate(null);
eq(seen, [true], 'connect, disconnect');

// JS subclasses inherit them
class Tagged extends GObject {}
const tagged = new Tagged();
tagged.set_data('tag', new interop.Pointer(7));
eq(tagged.get_data('tag').toNumber(), 7, 'methods on JS class instances');

// a method with a vfunc of the same name: super reaches the parent class's implementation
const calls = [];
class App extends GApplication {
  activate() {
    calls.push('js');
    super.activate();
  }
}
const app = new App({ flags: 32 /* G_APPLICATION_NON_UNIQUE */ });
app.connect('activate', () => calls.push('handler'));
app.register(null, null);
g_application_activate(app);
eq(calls, ['handler', 'js'], 'super of a paired vfunc');
calls.length = 0;
app.activate();
eq(calls, ['js'], 'a method a JS class overrides is its override');

// a vfunc of an interface the parent implements, with the interface declared again and without
const group = (interfaces) => {
  const cls = GSimpleActionGroup.extend({
    interfaces,
    get_action_enabled(name) {
      calls.push(name);
      return this.super.get_action_enabled(name);
    },
  });
  const g = new cls();
  g.add_action(action);
  return g;
};
calls.length = 0;
for (const g of [group([]), group([GActionGroupInterface])]) {
  eq([g.get_action_enabled('go'), g.get_action_enabled('none')], [1, 0], 'super of an interface vfunc');
}
eq(calls, ['go', 'none', 'go', 'none'], 'each override ran once');
calls.length = 0;
eq([g_action_group_get_action_enabled(group([GActionGroupInterface]), 'go'), calls], [1, ['go']], 'called from C');
class Actions extends GSimpleActionGroup {
  get_action_enabled(name) {
    return super.get_action_enabled(name) ? 0 : 1;
  }
}
const actions = new Actions();
actions.add_action(action);
eq([actions.get_action_enabled('go'), actions.get_action_enabled('none')], [0, 1], 'super in a class');

// however the parent's method is reached, and however often: ES5 classes, a method saved before its class exists
const { get_action_enabled } = GSimpleActionGroup.prototype;
const Es5 = (function (_super) {
  function Es5() {
    return _super.call(this) || this;
  }
  Object.setPrototypeOf(Es5, _super);
  Es5.prototype = Object.create(_super.prototype, { constructor: { value: Es5, writable: true, configurable: true } });
  Es5.prototype.get_action_enabled = function (name) {
    return _super.prototype.get_action_enabled.call(this, name) + 10;
  };
  Es5.interfaces = [GActionGroupInterface];
  return Es5;
})(GSimpleActionGroup);
class Saved extends GSimpleActionGroup {
  static interfaces = [GActionGroupInterface];
  get_action_enabled(name) {
    return get_action_enabled.call(this, name) + 20;
  }
}
class Plain extends GSimpleActionGroup {}
const plain = g_simple_action_group_new();
const groups = [new Es5(), new Saved(), new Plain(), plain];
for (const g of groups) g.add_action(action);
const enabled = (g) => g.get_action_enabled('go');
for (let i = 0; i < 20000; i++) {
  const g = i & 3;
  if (enabled(groups[g]) !== [11, 21, 1, 1][g]) throw new Error(`call ${i}: ${enabled(groups[g])}`);
}
eq(GSimpleActionGroup.prototype.get_action_enabled === get_action_enabled, true, 'classes leave the native method alone');
eq(throws(() => plain.get_action_enabled()), 'Error', 'missing arguments throw');
eq(throws(() => groups[0].get_action_enabled(Symbol('x'))) !== false, true, 'errors of the parent class reach the caller');

// the parent's slot is empty: super does nothing
class Quiet extends GObject {
  notify(pspec) {
    super.notify(pspec);
  }
}
new Quiet().notify('no-such-property');
