#include <ark_runtime/jsvm.h>
#include <v8.h>

#include <string>
#include <vector>

#include "js_native_api.h"
extern "C" {
#include "jsr_common.h"
}

#ifdef __x86_64__
#define JUMP(target) "jmp " target "@PLT"
#else
#define JUMP(target) "b " target
#endif
#define FORWARD(name, target) \
  __asm__(".text\n.p2align 2\n.globl " #target "\n.type " #target ",%function\n" #target ":\n" JUMP(#name) "\n");
#include "forward.h"

extern "C" void standin_init(const char *flags);
extern "C" v8::Isolate *js_isolate(napi_env env);

struct JSVM_Script__ {
  napi_value source;
  std::string file;
};

// one per thread
static thread_local napi_env env_;
static JSVM_HandlerForPromiseReject reject_;

static napi_env in(JSVM_Env env) { return reinterpret_cast<napi_env>(env); }
static napi_value in(JSVM_Value value) { return reinterpret_cast<napi_value>(value); }
static napi_value *in(JSVM_Value *value) { return reinterpret_cast<napi_value *>(value); }
static napi_runtime in(JSVM_VM vm) { return reinterpret_cast<napi_runtime>(vm); }
static JSVM_Status out(napi_status status) { return static_cast<JSVM_Status>(status); }
static napi_callback in(JSVM_Callback c) { return c ? reinterpret_cast<napi_callback>(c->callback) : nullptr; }

static std::vector<napi_property_descriptor> convert(size_t count, const JSVM_PropertyDescriptor *properties) {
  std::vector<napi_property_descriptor> converted(count);
  for (size_t i = 0; i < count; i++) {
    const auto &p = properties[i];
    auto *any = p.method ? p.method : p.getter ? p.getter : p.setter;
    converted[i] = {p.utf8name, in(p.name), in(p.method), in(p.getter), in(p.setter), in(p.value),
                    static_cast<napi_property_attributes>(p.attributes & ~JSVM_NO_RECEIVER_CHECK), any ? any->data : nullptr};
  }
  return converted;
}

static void onReject(v8::PromiseRejectMessage message) {
  napi_handle_scope scope;
  napi_open_handle_scope(env_, &scope);
  napi_value info;
  napi_create_object(env_, &info);
  auto promise = message.GetPromise();
  auto value = message.GetValue();
  // engines/v8's napi_value is a v8::Local
  napi_set_named_property(env_, info, "promise", *reinterpret_cast<napi_value *>(&promise));
  if (!value.IsEmpty()) napi_set_named_property(env_, info, "value", *reinterpret_cast<napi_value *>(&value));
  static const JSVM_PromiseRejectEvent events[] = {JSVM_PROMISE_REJECT_WITH_NO_HANDLER, JSVM_PROMISE_ADD_HANDLER_AFTER_REJECTED,
                                                   JSVM_PROMISE_REJECT_AFTER_RESOLVED, JSVM_PROMISE_RESOLVE_AFTER_RESOLVED};
  reject_(reinterpret_cast<JSVM_Env>(env_), events[message.GetEvent()], reinterpret_cast<JSVM_Value>(info));
  napi_close_handle_scope(env_, scope);
}

extern "C" {

JSVM_Status OH_JSVM_Init(const JSVM_InitOptions *options) {
  std::string flags;
  for (int i = 1; i < *options->argc; i++) flags += std::string(options->argv[i]) + " ";
  standin_init(flags.c_str());
  return JSVM_OK;
}
JSVM_Status OH_JSVM_CreateVM(const JSVM_CreateVMOptions *, JSVM_VM *vm) {
  return out(js_create_runtime(reinterpret_cast<napi_runtime *>(vm)));
}
JSVM_Status OH_JSVM_DestroyVM(JSVM_VM vm) { return out(js_free_runtime(in(vm))); }
JSVM_Status OH_JSVM_OpenVMScope(JSVM_VM, JSVM_VMScope *) { return JSVM_OK; }
JSVM_Status OH_JSVM_CloseVMScope(JSVM_VM, JSVM_VMScope) { return JSVM_OK; }
JSVM_Status OH_JSVM_CreateEnv(JSVM_VM vm, size_t, const JSVM_PropertyDescriptor *, JSVM_Env *env) {
  auto status = js_create_napi_env(&env_, in(vm));
  *env = reinterpret_cast<JSVM_Env>(env_);
  js_isolate(env_)->SetPromiseRejectCallback(onReject);
  return out(status);
}
JSVM_Status OH_JSVM_DestroyEnv(JSVM_Env env) { return out(js_free_napi_env(in(env))); }
JSVM_Status OH_JSVM_OpenEnvScope(JSVM_Env, JSVM_EnvScope *) { return JSVM_OK; }
JSVM_Status OH_JSVM_CloseEnvScope(JSVM_Env, JSVM_EnvScope) { return JSVM_OK; }
JSVM_Status OH_JSVM_SetMicrotaskPolicy(JSVM_VM, JSVM_MicrotaskPolicy) { return JSVM_OK; }
JSVM_Status OH_JSVM_SetHandlerForPromiseReject(JSVM_VM, JSVM_HandlerForPromiseReject handler) {
  reject_ = handler;
  return JSVM_OK;
}
JSVM_Status OH_JSVM_PumpMessageLoop(JSVM_VM, bool *ran) {
  *ran = false;
  return JSVM_OK;
}
JSVM_Status OH_JSVM_PerformMicrotaskCheckpoint(JSVM_VM) { return out(js_execute_pending_jobs(env_)); }

JSVM_Status OH_JSVM_CompileScriptWithOrigin(JSVM_Env, JSVM_Value source, const uint8_t *, size_t, bool, bool *,
                                            JSVM_ScriptOrigin *origin, JSVM_Script *script) {
  *script = new JSVM_Script__{in(source), origin->resourceName};
  return JSVM_OK;
}
JSVM_Status OH_JSVM_OpenInspector(JSVM_Env, const char *, uint16_t) { return JSVM_GENERIC_FAILURE; }
JSVM_Status OH_JSVM_RunScript(JSVM_Env env, JSVM_Script script, JSVM_Value *result) {
  auto status = js_execute_script(in(env), script->source, script->file.c_str(), in(result));
  delete script;
  return out(status);
}
JSVM_Status OH_JSVM_CreateFunction(JSVM_Env env, const char *name, size_t length, JSVM_Callback cb, JSVM_Value *result) {
  return out(napi_create_function(in(env), name, length, in(cb), cb->data, in(result)));
}
JSVM_Status OH_JSVM_DefineProperties(JSVM_Env env, JSVM_Value object, size_t count, const JSVM_PropertyDescriptor *p) {
  return out(napi_define_properties(in(env), in(object), count, convert(count, p).data()));
}
JSVM_Status OH_JSVM_DefineClass(JSVM_Env env, const char *name, size_t length, JSVM_Callback ctor, size_t count,
                                const JSVM_PropertyDescriptor *p, JSVM_Value *result) {
  return out(napi_define_class(in(env), name, length, in(ctor), ctor->data, count, convert(count, p).data(), in(result)));
}
JSVM_Status OH_JSVM_CreateArrayBufferFromBackingStoreData(JSVM_Env env, void *data, size_t size, size_t offset,
                                                          size_t length, JSVM_Value *result) {
  if (!data || !size || !length || offset + length > size) return JSVM_INVALID_ARG;
  return out(napi_create_external_arraybuffer(in(env), static_cast<char *>(data) + offset, length, nullptr, nullptr, in(result)));
}
}
