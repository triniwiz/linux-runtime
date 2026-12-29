// The js_debugger_* host API over Hermes' DevTools agent, and console messages for it.

#include "hermes_runtime.h"

#ifdef HERMES_ENABLE_DEBUGGER

#include <chrono>
#include <memory>
#include <string>
#include <utility>

namespace cdp = facebook::hermes::cdp;
namespace jsi = facebook::jsi;
using facebook::hermes::HermesRuntime;
using facebook::hermes::debugger::RuntimeTask;

namespace {

constexpr int kExecutionContext = 1;

// Runs `task` on the JS thread, or frees it when `runtime` is null.
struct Task {
  HermesRuntime *runtime;
  RuntimeTask run;
};

void runTask(void *data, bool cancelled) {
  std::unique_ptr<Task> task(static_cast<Task *>(data));
  if (cancelled)
    return;
  try {
    task->run(*task->runtime);
  } catch (const std::exception &e) {
    fprintf(stderr, "Hermes: a debugger task failed: %s\n", e.what());
  }
}

const char *kConsole = R"((function (report) {
  const { console } = globalThis;
  for (const name of ['log', 'debug', 'info', 'error', 'warn', 'dir', 'trace', 'assert']) {
    const print = console[name];
    console[name] = (...args) => {
      if (name !== 'assert') report(name, ...args);
      else if (!args[0]) report(name, ...args.slice(1));
      return print(...args);
    };
  }
}))";

cdp::ConsoleAPIType typeOf(const std::string &name) {
  using Type = cdp::ConsoleAPIType;
  if (name == "debug") return Type::kDebug;
  if (name == "info") return Type::kInfo;
  if (name == "error") return Type::kError;
  if (name == "warn") return Type::kWarning;
  if (name == "dir") return Type::kDir;
  if (name == "trace") return Type::kTrace;
  if (name == "assert") return Type::kAssert;
  return Type::kLog;
}

} // namespace

extern "C" {

JS_API int js_debugger_start(napi_env, napi_runtime runtime, uint16_t, const js_debugger_host *host) {
  HermesRuntime &hermes = *runtime->jsi;
  runtime->debuggerHost = *host;
  runtime->debugger = cdp::CDPDebugAPI::create(hermes);
  runtime->flags.debug = true;
  runtime->flags.emitAsyncBreakCheck = true;
  auto report = [runtime](jsi::Runtime &rt, const jsi::Value &, const jsi::Value *args, size_t count) {
    std::vector<jsi::Value> values;
    for (size_t i = 1; i < count; i++)
      values.emplace_back(rt, args[i]);
    double now = std::chrono::duration<double, std::milli>(std::chrono::system_clock::now().time_since_epoch()).count();
    runtime->debugger->addConsoleMessage(
        {now, typeOf(args[0].getString(rt).utf8(rt)), std::move(values), runtime->jsi->getDebugger().captureStackTrace()});
    return jsi::Value();
  };
  try {
    hermes.evaluateJavaScript(std::make_shared<jsi::StringBuffer>(kConsole), "nativescript:console")
        .getObject(hermes)
        .getFunction(hermes)
        .call(hermes, jsi::Function::createFromHostFunction(hermes, jsi::PropNameID::forAscii(hermes, "report"), 1, report));
  } catch (const std::exception &e) {
    fprintf(stderr, "Hermes: console messages won't reach the debugger: %s\n", e.what());
  }
  return 1;
}

JS_API void *js_debugger_connect(napi_runtime runtime, uint64_t connection) {
  js_debugger_host host = runtime->debuggerHost;
  HermesRuntime *hermes = runtime->jsi.get();
  return cdp::CDPAgent::create(
             kExecutionContext,
             *runtime->debugger,
             [host, hermes](RuntimeTask task) { host.post(host.context, runTask, new Task{hermes, std::move(task)}); },
             [host, connection](const std::string &json) { host.send(host.context, connection, json.data(), json.size()); })
      .release();
}

JS_API void js_debugger_receive(void *session, const char *json, size_t length) {
  static_cast<cdp::CDPAgent *>(session)->handleCommand(std::string(json, length));
}

JS_API void js_debugger_disconnect(void *session) {
  delete static_cast<cdp::CDPAgent *>(session);
}

} // extern "C"

#else

extern "C" {
JS_API int js_debugger_start(napi_env, napi_runtime, uint16_t, const js_debugger_host *) { return 0; }
JS_API void *js_debugger_connect(napi_runtime, uint64_t) { return nullptr; }
JS_API void js_debugger_receive(void *, const char *, size_t) {}
JS_API void js_debugger_disconnect(void *) {}
}

#endif
