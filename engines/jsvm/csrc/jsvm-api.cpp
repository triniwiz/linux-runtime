// Node-API and the js_* host API over JSVM-API, the system's V8. Types, enums and most functions
// only differ in name, so those are jumps, checked here against the SDK's header.
#include <ark_runtime/jsvm.h>

#include <memory>
#include <sstream>
#include <string>
#include <type_traits>
#include <vector>

#include "js_native_api.h"

// since API 18
#pragma weak OH_JSVM_SetMicrotaskPolicy
#pragma weak OH_JSVM_SetHandlerForPromiseReject

namespace {

template <class A, class B>
constexpr bool alike() {
  using P = std::remove_cv_t<A>;
  using Q = std::remove_cv_t<B>;
  if constexpr (std::is_same_v<P, Q>) return true;
  else if constexpr (std::is_pointer_v<P> && std::is_pointer_v<Q>) return alike<std::remove_pointer_t<P>, std::remove_pointer_t<Q>>();
  else if constexpr (std::is_enum_v<P> && std::is_enum_v<Q>) return sizeof(P) == sizeof(Q);
  else return (std::is_class_v<P> && std::is_class_v<Q>) || (std::is_function_v<P> && std::is_function_v<Q>);
}

template <class A, class B>
struct Same : std::false_type {};
template <class R, class... A, class S, class... B>
struct Same<R(A...), S(B...)> {
  static constexpr bool check() {
    if constexpr (sizeof...(A) == sizeof...(B)) return alike<R, S>() && (alike<A, B>() && ...);
    else return false;
  }
  static constexpr bool value = check();
};

static_assert(int(napi_would_deadlock) == int(JSVM_WOULD_DEADLOCK));
static_assert(int(napi_bigint) == int(JSVM_BIGINT));
static_assert(int(napi_biguint64_array) == int(JSVM_BIGUINT64_ARRAY));
static_assert(int(napi_static) == int(JSVM_STATIC) && int(napi_configurable) == int(JSVM_CONFIGURABLE));
static_assert(sizeof(napi_extended_error_info) == sizeof(JSVM_ExtendedErrorInfo));

#ifdef __x86_64__
#define JUMP(target) "jmp " target "@PLT"
#else
#define JUMP(target) "b " target
#endif
#define FORWARD(name, target)                                               \
  static_assert(Same<decltype(::name), decltype(::target)>::value, #name);  \
  __asm__(".text\n.p2align 2\n.globl " #name "\n.type " #name ",%function\n" #name ":\n" JUMP(#target) "\n");
#include "forward.h"

JSVM_Env in(napi_env env) { return reinterpret_cast<JSVM_Env>(env); }
JSVM_Value in(napi_value value) { return reinterpret_cast<JSVM_Value>(value); }
JSVM_Value *in(napi_value *value) { return reinterpret_cast<JSVM_Value *>(value); }
napi_status out(JSVM_Status status) { return static_cast<napi_status>(status); }

JSVM_CallbackStruct bind(napi_callback callback, void *data) {
  return {reinterpret_cast<decltype(JSVM_CallbackStruct::callback)>(callback), data};
}

}  // namespace

struct napi_runtime__ {
  JSVM_VM vm = nullptr;
  JSVM_VMScope vmScope = nullptr;
  JSVM_EnvScope envScope = nullptr;
  // JSVM keeps pointers to them
  std::vector<std::unique_ptr<JSVM_CallbackStruct>> callbacks;
};

namespace {

// one runtime per thread
thread_local napi_runtime runtime;

JSVM_Callback keep(napi_callback callback, void *data) {
  if (!callback) return nullptr;
  runtime->callbacks.push_back(std::make_unique<JSVM_CallbackStruct>(bind(callback, data)));
  return runtime->callbacks.back().get();
}

std::vector<JSVM_PropertyDescriptor> convert(size_t count, const napi_property_descriptor *properties, int extra) {
  std::vector<JSVM_PropertyDescriptor> converted(count);
  for (size_t i = 0; i < count; i++) {
    const auto &p = properties[i];
    converted[i] = {p.utf8name, in(p.name), keep(p.method, p.data), keep(p.getter, p.data), keep(p.setter, p.data),
                    in(p.value), static_cast<JSVM_PropertyAttributes>(p.attributes | extra)};
  }
  return converted;
}

// Feeds `onUnhandledPromiseRejectionTracker(promise, reason, handled)`.
void onPromiseReject(JSVM_Env env, JSVM_PromiseRejectEvent event, JSVM_Value info) {
  if (event != JSVM_PROMISE_REJECT_WITH_NO_HANDLER && event != JSVM_PROMISE_ADD_HANDLER_AFTER_REJECTED) return;
  JSVM_HandleScope scope;
  OH_JSVM_OpenHandleScope(env, &scope);
  JSVM_Value global, tracker, undefined, args[3];
  JSVM_ValueType type;
  OH_JSVM_GetGlobal(env, &global);
  OH_JSVM_GetUndefined(env, &undefined);
  args[1] = undefined;
  if (OH_JSVM_GetNamedProperty(env, global, "onUnhandledPromiseRejectionTracker", &tracker) == JSVM_OK &&
      OH_JSVM_Typeof(env, tracker, &type) == JSVM_OK && type == JSVM_FUNCTION &&
      OH_JSVM_GetNamedProperty(env, info, "promise", &args[0]) == JSVM_OK) {
    OH_JSVM_GetNamedProperty(env, info, "value", &args[1]);
    OH_JSVM_GetBoolean(env, event == JSVM_PROMISE_ADD_HANDLER_AFTER_REJECTED, &args[2]);
    OH_JSVM_CallFunction(env, undefined, tracker, 3, args, nullptr);
  }
  OH_JSVM_CloseHandleScope(env, scope);
}

}  // namespace

extern "C" {

napi_status napi_create_function(napi_env env, const char *name, size_t length, napi_callback callback, void *data,
                                 napi_value *result) {
  if (!callback || !result) return napi_invalid_arg;
  auto *bound = new JSVM_CallbackStruct(bind(callback, data));
  auto status = OH_JSVM_CreateFunction(in(env), name, length, bound, in(result));
  if (status != JSVM_OK) {
    delete bound;
    return out(status);
  }
  auto release = [](JSVM_Env, void *data, void *) { delete static_cast<JSVM_CallbackStruct *>(data); };
  return out(OH_JSVM_AddFinalizer(in(env), in(*result), bound, release, nullptr, nullptr));
}

napi_status napi_define_properties(napi_env env, napi_value object, size_t count,
                                   const napi_property_descriptor *properties) {
  auto converted = convert(count, properties, 0);
  return out(OH_JSVM_DefineProperties(in(env), in(object), count, converted.data()));
}

napi_status napi_define_class(napi_env env, const char *name, size_t length, napi_callback constructor, void *data,
                              size_t count, const napi_property_descriptor *properties, napi_value *result) {
  // Node-API lets methods be called on any receiver
  auto converted = convert(count, properties, JSVM_NO_RECEIVER_CHECK);
  return out(OH_JSVM_DefineClass(in(env), name, length, keep(constructor, data), count, converted.data(), in(result)));
}

napi_status napi_create_external_arraybuffer(napi_env env, void *data, size_t length, napi_finalize finalize,
                                             void *hint, napi_value *result) {
  auto status = data && length
                    ? OH_JSVM_CreateArrayBufferFromBackingStoreData(in(env), data, length, 0, length, in(result))
                    : OH_JSVM_CreateArraybuffer(in(env), 0, nullptr, in(result));
  if (status != JSVM_OK || !finalize) return out(status);
  return napi_add_finalizer(env, *result, data, finalize, hint, nullptr);
}

napi_status js_execute_script(napi_env env, napi_value source, const char *file, napi_value *result) {
  JSVM_ScriptOrigin origin{nullptr, file, 0, 0};
  JSVM_Script script;
  auto status = OH_JSVM_CompileScriptWithOrigin(in(env), in(source), nullptr, 0, true, nullptr, &origin, &script);
  if (status != JSVM_OK) return out(status);
  return out(OH_JSVM_RunScript(in(env), script, in(result)));
}

napi_status napi_run_script(napi_env env, napi_value source, napi_value *result) {
  return js_execute_script(env, source, "", result);
}

// `flags`: V8 flags, separated by spaces
void ns_jsvm_init(const char *flags) {
  static bool done = false;
  if (done) return;
  done = true;
  static std::vector<std::string> words{"nativescript"};
  std::istringstream stream(flags);
  for (std::string word; stream >> word;) words.push_back(word);
  static std::vector<char *> argv;
  for (auto &word : words) argv.push_back(word.data());
  int argc = static_cast<int>(argv.size());
  argv.push_back(nullptr);
  JSVM_InitOptions options{};
  options.argc = &argc;
  options.argv = argv.data();
  OH_JSVM_Init(&options);
}

napi_status js_create_runtime(napi_runtime *result) {
  ns_jsvm_init("");
  auto created = std::make_unique<napi_runtime__>();
  JSVM_CreateVMOptions options{};
  auto status = OH_JSVM_CreateVM(&options, &created->vm);
  if (status != JSVM_OK) return out(status);
  OH_JSVM_OpenVMScope(created->vm, &created->vmScope);
  // checkpoints come from js_execute_pending_jobs
  if (OH_JSVM_SetMicrotaskPolicy) OH_JSVM_SetMicrotaskPolicy(created->vm, JSVM_MICROTASK_EXPLICIT);
  if (OH_JSVM_SetHandlerForPromiseReject) OH_JSVM_SetHandlerForPromiseReject(created->vm, onPromiseReject);
  *result = runtime = created.release();
  return napi_ok;
}

napi_status js_create_napi_env(napi_env *env, napi_runtime rt) {
  auto status = OH_JSVM_CreateEnv(rt->vm, 0, nullptr, reinterpret_cast<JSVM_Env *>(env));
  return out(status == JSVM_OK ? OH_JSVM_OpenEnvScope(in(*env), &rt->envScope) : status);
}

napi_status js_free_napi_env(napi_env env) {
  OH_JSVM_CloseEnvScope(in(env), runtime->envScope);
  return out(OH_JSVM_DestroyEnv(in(env)));
}

napi_status js_free_runtime(napi_runtime rt) {
  OH_JSVM_CloseVMScope(rt->vm, rt->vmScope);
  auto status = OH_JSVM_DestroyVM(rt->vm);
  delete rt;
  runtime = nullptr;
  return out(status);
}

// JSVM-API can't stop a running script
void js_watch_termination(napi_runtime, const bool *) {}
void js_terminate(napi_runtime) {}

// JSVM serves DevTools itself.
int js_debugger_start(napi_env env, napi_runtime, uint16_t port, const void *) {
  return OH_JSVM_OpenInspector(in(env), "127.0.0.1", port) == JSVM_OK ? 2 : 0;
}
void *js_debugger_connect(napi_runtime, uint64_t) { return nullptr; }
void js_debugger_receive(void *, const char *, size_t) {}
void js_debugger_disconnect(void *) {}

// Platform tasks, then microtasks; a throw is left pending for the host.
napi_status js_execute_pending_jobs(napi_env env) {
  for (bool ran = true; ran && OH_JSVM_PumpMessageLoop(runtime->vm, &ran) == JSVM_OK;) {
  }
  OH_JSVM_PerformMicrotaskCheckpoint(runtime->vm);
  bool pending = false;
  OH_JSVM_IsExceptionPending(in(env), &pending);
  return pending ? napi_pending_exception : napi_ok;
}

}  // extern "C"
