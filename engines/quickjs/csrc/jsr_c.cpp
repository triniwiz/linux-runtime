// The shim's jsr_common.h has no extern "C": declare it C before the definitions.
extern "C" {
#include "jsr_common.h"
}
#include "jsr.cpp"

#include "quickjs.h"

extern "C" void js_watch_termination(napi_runtime runtime, const bool *terminated) {
  // the runtime's first member
  auto *engine = *reinterpret_cast<JSRuntime **>(runtime);
  auto poll = [](JSRuntime *, void *flag) -> int { return __atomic_load_n(static_cast<const bool *>(flag), __ATOMIC_RELAXED); };
  JS_SetInterruptHandler(engine, poll, const_cast<bool *>(terminated));
}

// the interrupt handler sees the flag
extern "C" void js_terminate(napi_runtime) {}

extern "C" {
int js_debugger_start(napi_env, napi_runtime, uint16_t, const void *) { return 0; }
void *js_debugger_connect(napi_runtime, uint64_t) { return nullptr; }
void js_debugger_receive(void *, const char *, size_t) {}
void js_debugger_disconnect(void *) {}
}
