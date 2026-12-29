#pragma once

#include "hermes/BCGen/HBC/BCProviderFromSrc.h"
#include "hermes/VM/Runtime.h"
#include "hermes/hermes.h"
#include "hermes_node_api.h"
#include "js_debugger.h"
#ifdef HERMES_ENABLE_DEBUGGER
#include "hermes/cdp/CDPAgent.h"
#include "hermes/cdp/CDPDebugAPI.h"
#endif

#include <deque>
#include <memory>

// Hermes builds with -fvisibility=hidden
#define JS_API __attribute__((visibility("default")))

// Node-API finalizers posted from the GC, run by js_execute_pending_jobs.
class TaskQueue final : public ::hermes::node_api::TaskRunner {
 public:
  void post(std::unique_ptr<::hermes::node_api::Task> task) noexcept override {
    tasks_.push_back(std::move(task));
  }

  void run() {
    while (!tasks_.empty()) {
      auto task = std::move(tasks_.front());
      tasks_.pop_front();
      task->invoke();
    }
  }

 private:
  std::deque<std::unique_ptr<::hermes::node_api::Task>> tasks_;
};

struct napi_runtime__ {
  std::unique_ptr<facebook::hermes::HermesRuntime> jsi;
  ::hermes::vm::Runtime *vm{};
  std::shared_ptr<TaskQueue> tasks = std::make_shared<TaskQueue>();
  ::hermes::hbc::CompileFlags flags{};
  napi_env env{};
#ifdef HERMES_ENABLE_DEBUGGER
  js_debugger_host debuggerHost{};
  std::unique_ptr<facebook::hermes::cdp::CDPDebugAPI> debugger;
#endif
};
typedef napi_runtime__ *napi_runtime;
