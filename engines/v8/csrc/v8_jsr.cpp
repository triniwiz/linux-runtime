// napi-android's js_* host API over V8, for its v8-api.cpp shim (replaces the
// Android jsr.cpp). The platform and V8 itself are initialized from Rust
// (rusty_v8): its NewDefaultPlatform returns a libc++ std::unique_ptr this
// libstdc++ build can't take.

#include "v8-api.h"
#include "js_native_api.h"
#include "SimpleAllocator.h"

struct napi_runtime__ {
    v8::Isolate *isolate;
    void *owner;
};

extern "C" void ns_v8_fatal_error(const char *location, const char *message);
extern "C" void ns_v8_register_tasks(v8::Isolate *isolate);
extern "C" v8::Isolate *ns_v8_isolate_new(v8::ArrayBuffer::Allocator *allocator, void **owner);
extern "C" void ns_v8_isolate_dispose(void *owner);
extern "C" int ns_v8_debugger_start(v8::Isolate *isolate, v8::Context *context, const void *host);

static void OnFatalError(const char *location, const char *message) {
    ns_v8_fatal_error(location, message);
}

static void OnOOMError(const char *location, const v8::OOMDetails &details) {
    ns_v8_fatal_error(location, details.detail ? details.detail : "out of memory");
}

// Feeds the host's `onUnhandledPromiseRejectionTracker(promise, reason, handled)`
// (napi-android's convention, as the QuickJS shim does).
static void OnPromiseReject(v8::PromiseRejectMessage message) {
    auto event = message.GetEvent();
    if (event != v8::kPromiseRejectWithNoHandler && event != v8::kPromiseHandlerAddedAfterReject) return;
    v8::Local<v8::Promise> promise = message.GetPromise();
    v8::Isolate *isolate = v8::Isolate::GetCurrent();
    v8::HandleScope scope(isolate);
    v8::Local<v8::Context> context = isolate->GetCurrentContext();
    v8::Local<v8::Value> tracker;
    auto name = v8::String::NewFromUtf8Literal(isolate, "onUnhandledPromiseRejectionTracker");
    if (!context->Global()->Get(context, name).ToLocal(&tracker) || !tracker->IsFunction()) return;
    bool handled = event == v8::kPromiseHandlerAddedAfterReject;
    v8::Local<v8::Value> reason = handled ? v8::Undefined(isolate).As<v8::Value>() : message.GetValue();
    v8::Local<v8::Value> args[] = {promise, reason, v8::Boolean::New(isolate, handled)};
    v8::TryCatch tc(isolate);
    (void)tracker.As<v8::Function>()->Call(context, v8::Undefined(isolate), 3, args);
}

extern "C" {

napi_status js_create_runtime(napi_runtime__ **runtime) {
    if (!runtime) return napi_invalid_arg;
    auto *rt = new napi_runtime__();
    rt->isolate = ns_v8_isolate_new(new tns::SimpleAllocator(), &rt->owner);
    rt->isolate->SetFatalErrorHandler(&OnFatalError);
    rt->isolate->SetOOMErrorHandler(&OnOOMError);
    // checkpoints come from js_execute_pending_jobs
    rt->isolate->SetMicrotasksPolicy(v8::MicrotasksPolicy::kExplicit);
    rt->isolate->SetPromiseRejectCallback(&OnPromiseReject);
    rt->isolate->SetCaptureStackTraceForUncaughtExceptions(true, 50);
    *runtime = rt;
    return napi_ok;
}

// Enters the isolate and a context for the life of the env, with a napi
// handle scope open so the host can make handles outside callbacks.
napi_status js_create_napi_env(napi_env *env, napi_runtime__ *rt) {
    if (!env || !rt) return napi_invalid_arg;
    v8::Isolate *isolate = rt->isolate;
    isolate->Enter();
    {
        v8::HandleScope handle_scope(isolate);
        v8::Local<v8::Context> context = v8::Context::New(isolate);
        context->Enter();
        // not NAPI_VERSION_EXPERIMENTAL: that runs finalizers inside the GC, where the
        // runtime's (deleting references) are fatal; these queue for js_execute_pending_jobs
        *env = new napi_env__(context, 8);
    }
    return napi_ok;
}

napi_status js_free_napi_env(napi_env env) {
    if (!env) return napi_invalid_arg;
    v8::Isolate *isolate = env->isolate;
    {
        v8::HandleScope scope(isolate);
        env->context()->Exit();
    }
    env->DeleteMe();
    isolate->Exit();
    return napi_ok;
}

napi_status js_free_runtime(napi_runtime__ *rt) {
    if (!rt) return napi_invalid_arg;
    ns_v8_isolate_dispose(rt->owner);
    delete rt;
    return napi_ok;
}

napi_status js_execute_script(napi_env env, napi_value script, const char *file,
                              napi_value *result) {
    return napi_run_script_source(env, script, file, result);
}

void ns_v8_low_memory(napi_env env) {
    env->isolate->LowMemoryNotification();
}

// Runs a script, using cached code if V8 accepts it. Otherwise sets `made` to the compiled script,
// which ns_v8_code creates the cache from.
napi_status ns_v8_run_cached(napi_env env, napi_value source, const char *file, const uint8_t *code,
                             size_t length, void **made, napi_value *result) {
    NAPI_PREAMBLE(env);
    v8::Isolate *isolate = env->isolate;
    v8::Local<v8::Context> context = env->context();
    v8::ScriptOrigin origin(v8::String::NewFromUtf8(isolate, file).FromMaybe(v8::String::Empty(isolate)));
    auto *cached = code ? new v8::ScriptCompiler::CachedData(code, (int) length) : nullptr;
    v8::ScriptCompiler::Source text(v8impl::V8LocalValueFromJsValue(source).As<v8::String>(), origin, cached);
    auto options = cached ? v8::ScriptCompiler::kConsumeCodeCache : v8::ScriptCompiler::kNoCompileOptions;
    auto script = v8::ScriptCompiler::CompileUnboundScript(isolate, &text, options);
    CHECK_MAYBE_EMPTY(env, script, napi_generic_failure);
    if (!cached || cached->rejected) {
        *made = new v8::Global<v8::UnboundScript>(isolate, script.ToLocalChecked());
    }
    auto value = script.ToLocalChecked()->BindToCurrentContext()->Run(context);
    CHECK_MAYBE_EMPTY(env, value, napi_generic_failure);
    *result = v8impl::JsValueFromV8LocalValue(value.ToLocalChecked());
    return GET_RETURN_STATUS(env);
}

void ns_v8_code(napi_env env, void *made, void *out, void (*take)(void *, const uint8_t *, size_t)) {
    v8::HandleScope scope(env->isolate);
    auto *script = static_cast<v8::Global<v8::UnboundScript> *>(made);
    std::unique_ptr<v8::ScriptCompiler::CachedData> code(v8::ScriptCompiler::CreateCodeCache(script->Get(env->isolate)));
    delete script;
    if (code) take(out, code->data, code->length);
}

// Runs microtasks; a throw is left pending for the host.
napi_status js_execute_pending_jobs(napi_env env) {
    v8::Isolate *isolate = env->isolate;
    ns_v8_register_tasks(isolate);
    v8::HandleScope scope(isolate);
    env->DrainPendingFinalizers();
    v8::TryCatch tc(isolate);
    isolate->PerformMicrotaskCheckpoint();
    if (tc.HasCaught() && !tc.HasTerminated()) {
        env->last_exception.Reset(isolate, tc.Exception());
        return napi_pending_exception;
    }
    return napi_ok;
}

void js_watch_termination(napi_runtime__ *, const bool *) {}

void js_terminate(napi_runtime__ *rt) {
    rt->isolate->TerminateExecution();
}

// The other js_debugger_* functions are in Rust: this libstdc++ build can't take V8's inspector.
int js_debugger_start(napi_env env, napi_runtime__ *, uint16_t, const void *host) {
    v8::HandleScope scope(env->isolate);
    // never freed, as the inspector's client keeps the context
    auto *context = new v8::Global<v8::Context>(env->isolate, env->context());
    return ns_v8_debugger_start(env->isolate, *reinterpret_cast<v8::Context **>(context), host);
}

napi_status js_get_runtime_version(napi_env env, napi_value *version) {
    return napi_create_string_utf8(env, "V8", NAPI_AUTO_LENGTH, version);
}

v8::Isolate *js_isolate(napi_env env) {
    return env ? env->isolate : nullptr;
}

} // extern "C"
