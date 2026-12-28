const { eq } = require('./harness');
// needs a global gc; JavaScriptCore never calls back
if (typeof gc === 'function' && !('jsc' in process.versions)) {
  let gone = 0;
  let after = 0;
  globalThis.registry = new FinalizationRegistry((held) => {
    gone += held;
    Promise.resolve().then(() => { after += held; });
  });
  (() => { for (let i = 0; i < 10; i++) registry.register({ i }, 1); })();
  let rounds = 0;
  setTimeout(function check() {
    gc();
    if (after < 9 && ++rounds < 20) return setTimeout(check, 1);
    // the last one may still be on the stack
    eq([gone >= 9, after >= 9], [true, true], 'FinalizationRegistry calls back');
  }, 1);
}
