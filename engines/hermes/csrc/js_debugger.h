#pragma once

#include <stddef.h>
#include <stdint.h>

typedef struct {
  void *context;
  // Runs `task(data, false)` on the JS thread, or `task(data, true)` to free it.
  void (*post)(void *context, void (*task)(void *data, bool cancelled), void *data);
  void (*send)(void *context, uint64_t connection, const char *json, size_t length);
} js_debugger_host;
