#include <node_api.h>
#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define CHECK(call)                                       \
  if ((call) != napi_ok) {                                \
    napi_throw_error(env, "E_NAPI", #call " failed");     \
    return NULL;                                          \
  }

static _Thread_local int finalized = 0;
static char shared[16] = "zero-copy";

static napi_value Add(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value argv[2], r;
  double a, b;
  CHECK(napi_get_cb_info(env, info, &argc, argv, NULL, NULL));
  CHECK(napi_get_value_double(env, argv[0], &a));
  CHECK(napi_get_value_double(env, argv[1], &b));
  CHECK(napi_create_double(env, a + b, &r));
  return r;
}

static napi_value Greet(napi_env env, napi_callback_info info) {
  size_t argc = 1, len;
  napi_value arg, r;
  char name[64], out[96];
  CHECK(napi_get_cb_info(env, info, &argc, &arg, NULL, NULL));
  CHECK(napi_get_value_string_utf8(env, arg, name, sizeof(name), &len));
  strcpy(out, "hello ");
  strcat(out, name);
  CHECK(napi_create_string_utf8(env, out, NAPI_AUTO_LENGTH, &r));
  return r;
}

static napi_value CallWith21(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value fn, arg, undefined, r;
  CHECK(napi_get_cb_info(env, info, &argc, &fn, NULL, NULL));
  CHECK(napi_create_int32(env, 21, &arg));
  CHECK(napi_get_undefined(env, &undefined));
  if (napi_call_function(env, undefined, fn, 1, &arg, &r) != napi_ok) return NULL;  // propagate JS exception
  return r;
}

static napi_value Throw(napi_env env, napi_callback_info info) {
  napi_throw_error(env, "E_BOOM", "boom from C");
  return NULL;
}

typedef struct { int value; } Counter;

static void CounterFinalize(napi_env env, void* data, void* hint) {
  free(data);
  finalized++;
}

static const napi_type_tag counter_tag = {0x9c1d6a5e3f2b4c71ULL, 0x8e0f7a6b5c4d3e2fULL};
static _Thread_local napi_ref counter_ctor = NULL;
static _Thread_local int from_factory = 0;

static napi_value CounterNew(napi_env env, napi_callback_info info) {
  napi_value self;
  CHECK(napi_get_cb_info(env, info, NULL, NULL, &self, NULL));
  // napi-rs constructs instances for native return values this way and wraps them itself
  if (from_factory) return NULL;
  Counter* c = calloc(1, sizeof(Counter));
  if (napi_wrap(env, self, c, CounterFinalize, NULL, NULL) != napi_ok) {
    free(c);
    napi_throw_error(env, "E_NAPI", "napi_wrap failed");
    return NULL;
  }
  CHECK(napi_type_tag_object(env, self, &counter_tag));
  return self;
}

static Counter* ThisCounter(napi_env env, napi_callback_info info) {
  napi_value self;
  bool tagged = false;
  Counter* c = NULL;
  if (napi_get_cb_info(env, info, NULL, NULL, &self, NULL) != napi_ok ||
      napi_check_object_type_tag(env, self, &counter_tag, &tagged) != napi_ok || !tagged ||
      napi_unwrap(env, self, (void**)&c) != napi_ok) {
    napi_throw_type_error(env, "E_NOT_COUNTER", "not a Counter");
    return NULL;
  }
  return c;
}

static napi_value CounterInc(napi_env env, napi_callback_info info) {
  napi_value r;
  Counter* c = ThisCounter(env, info);
  if (!c) return NULL;
  CHECK(napi_create_int32(env, ++c->value, &r));
  return r;
}

static napi_value CounterValue(napi_env env, napi_callback_info info) {
  napi_value r;
  Counter* c = ThisCounter(env, info);
  if (!c) return NULL;
  CHECK(napi_create_int32(env, c->value, &r));
  return r;
}

static napi_value IsCounter(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value arg, r;
  bool tagged;
  CHECK(napi_get_cb_info(env, info, &argc, &arg, NULL, NULL));
  CHECK(napi_check_object_type_tag(env, arg, &counter_tag, &tagged));
  CHECK(napi_get_boolean(env, tagged, &r));
  return r;
}

static napi_value CounterFrom(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value arg, ctor, instance;
  int32_t start;
  CHECK(napi_get_cb_info(env, info, &argc, &arg, NULL, NULL));
  CHECK(napi_get_value_int32(env, arg, &start));
  CHECK(napi_get_reference_value(env, counter_ctor, &ctor));
  from_factory = 1;
  napi_status status = napi_new_instance(env, ctor, 0, NULL, &instance);
  from_factory = 0;
  CHECK(status);
  Counter* c = calloc(1, sizeof(Counter));
  c->value = start;
  if (napi_wrap(env, instance, c, CounterFinalize, NULL, NULL) != napi_ok) {
    free(c);
    napi_throw_error(env, "E_NAPI", "napi_wrap failed");
    return NULL;
  }
  CHECK(napi_type_tag_object(env, instance, &counter_tag));
  return instance;
}

static napi_status SetInt(napi_env env, napi_value obj, const char* key, int32_t value) {
  napi_value v;
  napi_status status = napi_create_int32(env, value, &v);
  return status == napi_ok ? napi_set_named_property(env, obj, key, v) : status;
}

static napi_status SetBool(napi_env env, napi_value obj, const char* key, bool value) {
  napi_value v;
  napi_status status = napi_get_boolean(env, value, &v);
  return status == napi_ok ? napi_set_named_property(env, obj, key, v) : status;
}

static napi_value WrapSemantics(napi_env env, napi_callback_info info) {
  static int first, second;
  static const napi_type_tag other_tag = {1, 2};
  napi_value obj, plain, r;
  void* out = NULL;
  bool tagged;
  CHECK(napi_create_object(env, &obj));
  CHECK(napi_create_object(env, &plain));
  CHECK(napi_create_object(env, &r));
  CHECK(SetInt(env, r, "wrap", napi_wrap(env, obj, &first, NULL, NULL, NULL)));
  CHECK(SetInt(env, r, "wrapAgain", napi_wrap(env, obj, &second, NULL, NULL, NULL)));
  CHECK(SetBool(env, r, "unwrapPlain", napi_unwrap(env, plain, &out) == napi_ok));
  CHECK(napi_unwrap(env, obj, &out));
  CHECK(SetBool(env, r, "keepsFirst", out == &first));
  CHECK(napi_check_object_type_tag(env, obj, &counter_tag, &tagged));
  CHECK(SetBool(env, r, "taggedBefore", tagged));
  CHECK(SetInt(env, r, "tag", napi_type_tag_object(env, obj, &counter_tag)));
  CHECK(SetInt(env, r, "tagAgain", napi_type_tag_object(env, obj, &other_tag)));
  CHECK(napi_check_object_type_tag(env, obj, &counter_tag, &tagged));
  CHECK(SetBool(env, r, "tagged", tagged));
  CHECK(napi_check_object_type_tag(env, obj, &other_tag, &tagged));
  CHECK(SetBool(env, r, "otherTag", tagged));
  CHECK(SetInt(env, r, "removeWrap", napi_remove_wrap(env, obj, &out)));
  CHECK(SetInt(env, r, "wrapAfterRemove", napi_wrap(env, obj, &second, NULL, NULL, NULL)));
  CHECK(napi_unwrap(env, obj, &out));
  CHECK(SetBool(env, r, "rewrapped", out == &second));
  return r;
}

static napi_value Finalized(napi_env env, napi_callback_info info) {
  napi_value r;
  CHECK(napi_create_int32(env, finalized, &r));
  return r;
}

static napi_value ExternalBuffer(napi_env env, napi_callback_info info) {
  napi_value r;
  CHECK(napi_create_external_buffer(env, strlen(shared), shared, NULL, NULL, &r));
  return r;
}

static napi_value MutateShared(napi_env env, napi_callback_info info) {
  shared[0] = 'Z';
  return NULL;
}

static napi_value SumBytes(napi_env env, napi_callback_info info) {
  size_t argc = 1, len;
  napi_value arg, r;
  uint8_t* data;
  uint32_t sum = 0;
  CHECK(napi_get_cb_info(env, info, &argc, &arg, NULL, NULL));
  CHECK(napi_get_buffer_info(env, arg, (void**)&data, &len));
  for (size_t i = 0; i < len; i++) sum += data[i];
  data[0] = 99;  // writes are visible to JS (same memory)
  CHECK(napi_create_uint32(env, sum, &r));
  return r;
}

typedef struct {
  napi_async_work work;
  napi_deferred deferred;
  int input, output;
} Work;

static void Execute(napi_env env, void* data) {
  Work* w = data;
  w->output = w->input * 2;
}

static void Complete(napi_env env, napi_status status, void* data) {
  Work* w = data;
  napi_value v;
  napi_create_int32(env, w->output, &v);
  napi_resolve_deferred(env, w->deferred, v);
  napi_delete_async_work(env, w->work);
  free(w);
}

static napi_value DoubleAsync(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value arg, promise, name;
  Work* w = calloc(1, sizeof(Work));
  CHECK(napi_get_cb_info(env, info, &argc, &arg, NULL, NULL));
  CHECK(napi_get_value_int32(env, arg, &w->input));
  CHECK(napi_create_promise(env, &w->deferred, &promise));
  CHECK(napi_create_string_utf8(env, "double", NAPI_AUTO_LENGTH, &name));
  CHECK(napi_create_async_work(env, NULL, name, Execute, Complete, w, &w->work));
  CHECK(napi_queue_async_work(env, w->work));
  return promise;
}

static void CallJs(napi_env env, napi_value js_cb, void* context, void* data) {
  napi_value v, undefined;
  napi_create_int32(env, (int)(intptr_t)data, &v);
  napi_get_undefined(env, &undefined);
  napi_call_function(env, undefined, js_cb, 1, &v, NULL);
}

static void* ThreadMain(void* arg) {
  napi_threadsafe_function tsfn = arg;
  for (intptr_t i = 1; i <= 3; i++) napi_call_threadsafe_function(tsfn, (void*)i, napi_tsfn_blocking);
  napi_release_threadsafe_function(tsfn, napi_tsfn_release);
  return NULL;
}

static napi_value FromThread(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value fn, name;
  napi_threadsafe_function tsfn;
  pthread_t t;
  CHECK(napi_get_cb_info(env, info, &argc, &fn, NULL, NULL));
  CHECK(napi_create_string_utf8(env, "tsfn", NAPI_AUTO_LENGTH, &name));
  CHECK(napi_create_threadsafe_function(env, fn, NULL, name, 0, 1, NULL, NULL, NULL, CallJs, &tsfn));
  pthread_create(&t, NULL, ThreadMain, tsfn);
  pthread_detach(t);
  return NULL;
}

static _Thread_local napi_ref stored = NULL;

static napi_value Store(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value arg;
  CHECK(napi_get_cb_info(env, info, &argc, &arg, NULL, NULL));
  if (stored) napi_delete_reference(env, stored);
  CHECK(napi_create_reference(env, arg, 1, &stored));
  return NULL;
}

static napi_value Load(napi_env env, napi_callback_info info) {
  napi_value r;
  CHECK(napi_get_reference_value(env, stored, &r));
  return r;
}

static napi_value Describe(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value arg, keys, r;
  napi_valuetype t;
  uint32_t n;
  CHECK(napi_get_cb_info(env, info, &argc, &arg, NULL, NULL));
  CHECK(napi_typeof(env, arg, &t));
  if (t != napi_object) {
    CHECK(napi_create_int32(env, -(int)t, &r));
    return r;
  }
  CHECK(napi_get_property_names(env, arg, &keys));
  CHECK(napi_get_array_length(env, keys, &n));
  CHECK(napi_create_uint32(env, n, &r));
  return r;
}

static void DeleteRefOnFinalize(napi_env env, void* data, void* hint) {
  napi_delete_reference(env, *(napi_ref*)data);
  free(data);
}

// The finalizer deletes the reference that keeps its external alive, which an env teardown has to allow
static napi_value HoldUntilExit(napi_env env, napi_callback_info info) {
  napi_value ext;
  napi_ref* ref = malloc(sizeof(napi_ref));
  CHECK(napi_create_external(env, ref, DeleteRefOnFinalize, NULL, &ext));
  CHECK(napi_create_reference(env, ext, 1, ref));
  return NULL;
}

static napi_value ArrayBuffersWithoutData(napi_env env, napi_callback_info info) {
  napi_value empty, sized, view, r, v;
  size_t len;
  CHECK(napi_create_arraybuffer(env, 0, NULL, &empty));
  CHECK(napi_create_arraybuffer(env, 16, NULL, &sized));
  CHECK(napi_create_typedarray(env, napi_uint8_array, 0, empty, 0, &view));
  CHECK(napi_create_array_with_length(env, 3, &r));
  CHECK(napi_get_arraybuffer_info(env, empty, NULL, &len));
  CHECK(napi_create_uint32(env, (uint32_t)len, &v));
  CHECK(napi_set_element(env, r, 0, v));
  CHECK(napi_get_arraybuffer_info(env, sized, NULL, &len));
  CHECK(napi_create_uint32(env, (uint32_t)len, &v));
  CHECK(napi_set_element(env, r, 1, v));
  CHECK(napi_get_typedarray_info(env, view, NULL, &len, NULL, NULL, NULL));
  CHECK(napi_create_uint32(env, (uint32_t)len, &v));
  CHECK(napi_set_element(env, r, 2, v));
  return r;
}

static napi_value EchoBigInt(napi_env env, napi_callback_info info) {
  size_t argc = 1, count = 0;
  napi_value arg, r;
  int sign;
  uint64_t words[4];
  CHECK(napi_get_cb_info(env, info, &argc, &arg, NULL, NULL));
  CHECK(napi_get_value_bigint_words(env, arg, NULL, &count, NULL));
  if (count > 4) return NULL;
  CHECK(napi_get_value_bigint_words(env, arg, &sign, &count, words));
  CHECK(napi_create_bigint_words(env, sign, count, words, &r));
  return r;
}

static napi_status PushBool(napi_env env, napi_value array, bool value) {
  uint32_t n;
  napi_value v;
  napi_status status = napi_get_array_length(env, array, &n);
  if (status == napi_ok) status = napi_get_boolean(env, value, &v);
  return status == napi_ok ? napi_set_element(env, array, n, v) : status;
}

static napi_status PushHas(napi_env env, napi_value array, napi_value object, napi_value key) {
  bool has, own;
  napi_status status = napi_has_property(env, object, key, &has);
  if (status == napi_ok) status = napi_has_own_property(env, object, key, &own);
  if (status == napi_ok) status = PushBool(env, array, has);
  return status == napi_ok ? PushBool(env, array, own) : status;
}

// Sets and deletes object[key]: whether it's there and its own before, in between and after, and the value read
static napi_value KeyedProperty(napi_env env, napi_callback_info info) {
  size_t argc = 3;
  napi_value argv[3], r, v;
  bool deleted;
  CHECK(napi_get_cb_info(env, info, &argc, argv, NULL, NULL));
  CHECK(napi_create_array(env, &r));
  CHECK(PushHas(env, r, argv[0], argv[1]));
  CHECK(napi_set_property(env, argv[0], argv[1], argv[2]));
  CHECK(PushHas(env, r, argv[0], argv[1]));
  CHECK(napi_get_property(env, argv[0], argv[1], &v));
  CHECK(napi_delete_property(env, argv[0], argv[1], &deleted));
  CHECK(PushBool(env, r, deleted));
  CHECK(PushHas(env, r, argv[0], argv[1]));
  CHECK(napi_set_element(env, r, 7, v));
  return r;
}

static napi_value Init(napi_env env, napi_value exports) {
  napi_property_descriptor props[] = {
      {"add", NULL, Add, NULL, NULL, NULL, napi_default, NULL},
      {"greet", NULL, Greet, NULL, NULL, NULL, napi_default, NULL},
      {"callWith21", NULL, CallWith21, NULL, NULL, NULL, napi_default, NULL},
      {"throws", NULL, Throw, NULL, NULL, NULL, napi_default, NULL},
      {"finalized", NULL, Finalized, NULL, NULL, NULL, napi_default, NULL},
      {"externalBuffer", NULL, ExternalBuffer, NULL, NULL, NULL, napi_default, NULL},
      {"mutateShared", NULL, MutateShared, NULL, NULL, NULL, napi_default, NULL},
      {"sumBytes", NULL, SumBytes, NULL, NULL, NULL, napi_default, NULL},
      {"doubleAsync", NULL, DoubleAsync, NULL, NULL, NULL, napi_default, NULL},
      {"fromThread", NULL, FromThread, NULL, NULL, NULL, napi_default, NULL},
      {"store", NULL, Store, NULL, NULL, NULL, napi_default, NULL},
      {"load", NULL, Load, NULL, NULL, NULL, napi_default, NULL},
      {"describe", NULL, Describe, NULL, NULL, NULL, napi_default, NULL},
      {"counterFrom", NULL, CounterFrom, NULL, NULL, NULL, napi_default, NULL},
      {"isCounter", NULL, IsCounter, NULL, NULL, NULL, napi_default, NULL},
      {"wrapSemantics", NULL, WrapSemantics, NULL, NULL, NULL, napi_default, NULL},
      {"holdUntilExit", NULL, HoldUntilExit, NULL, NULL, NULL, napi_default, NULL},
      {"arrayBuffersWithoutData", NULL, ArrayBuffersWithoutData, NULL, NULL, NULL, napi_default, NULL},
      {"echoBigInt", NULL, EchoBigInt, NULL, NULL, NULL, napi_default, NULL},
      {"keyedProperty", NULL, KeyedProperty, NULL, NULL, NULL, napi_default, NULL},
  };
  napi_property_descriptor counter_props[] = {
      {"inc", NULL, CounterInc, NULL, NULL, NULL, napi_default_method, NULL},
      {"value", NULL, NULL, CounterValue, NULL, NULL, napi_default, NULL},
  };
  napi_value counter;
  CHECK(napi_define_properties(env, exports, sizeof(props) / sizeof(props[0]), props));
  CHECK(napi_define_class(env, "Counter", NAPI_AUTO_LENGTH, CounterNew, NULL, 2, counter_props, &counter));
  CHECK(napi_create_reference(env, counter, 1, &counter_ctor));
  CHECK(napi_set_named_property(env, exports, "Counter", counter));
  return exports;
}

NAPI_MODULE(NODE_GYP_MODULE_NAME, Init)
