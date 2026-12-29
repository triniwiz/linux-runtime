#!/usr/bin/env python3
"""Writes a libace_napi.z.so that forwards to the Node-API of the Node process it's loaded in."""
import re, sys

names = re.findall(r'= "(napi_\w+)"', open(sys.argv[1]).read()) + ["napi_module_register"]
names.remove("napi_load_module_with_info")
names.remove("napi_get_new_target")
names.remove("napi_create_string_utf16")
for name in ("napi_create_ark_runtime", "napi_destroy_ark_runtime", "napi_run_event_loop"):
    names.remove(name)
print("""#define _GNU_SOURCE
#include <dlfcn.h>
#include <stddef.h>
typedef void *p;
""")
for n in names:
    print(f"""__attribute__((visibility("hidden"))) p slot_{n};
__attribute__((naked)) void {n}(void) {{
  __asm__("adrp x16, slot_{n}\\n ldr x16, [x16, :lo12:slot_{n}]\\n br x16");
}}""")
print("__attribute__((constructor)) static void init(void) {")
for n in names:
    print(f'  slot_{n} = dlsym(RTLD_DEFAULT, "{n}");')
print("""}
// there's no second environment to be had from Node's Node-API
int napi_create_ark_runtime(p *env) { return 9; }
int napi_destroy_ark_runtime(p *env) { return 9; }
int napi_run_event_loop(p env, int mode) { return 9; }
// HarmonyOS throws when there's no `new`
int napi_get_new_target(p env, p info, p *result) {
  int status = ((int (*)(p, p, p *))dlsym(RTLD_DEFAULT, "napi_get_new_target"))(env, info, result);
  if (!status && !*result)
    ((int (*)(p, const char *, const char *))dlsym(RTLD_DEFAULT, "napi_throw_type_error"))(env, 0, "InstanceOf error when type of target is not Object");
  return status;
}
// HarmonyOS reads the first unit even when the length is 0
int napi_create_string_utf16(p env, const volatile unsigned short *text, size_t length, p *result) {
  (void)text[0];
  return ((int (*)(p, const volatile unsigned short *, size_t, p *))dlsym(RTLD_DEFAULT, "napi_create_string_utf16"))(env, text, length, result);
}
int napi_load_module_with_info(p env, const char *path, const char *info, p *result) {
  p global, load, args[2];
  ((int (*)(p, p *))slot_napi_get_global)(env, &global);
  ((int (*)(p, p, const char *, p *))slot_napi_get_named_property)(env, global, "loadArkTS", &load);
  int (*string)(p, const char *, size_t, p *) = (int (*)(p, const char *, size_t, p *))dlsym(RTLD_DEFAULT, "napi_create_string_utf8");
  string(env, path, (size_t)-1, &args[0]);
  string(env, info ? info : "", (size_t)-1, &args[1]);
  return ((int (*)(p, p, p, size_t, p *, p *))slot_napi_call_function)(env, global, load, 2, args, result);
}""")
