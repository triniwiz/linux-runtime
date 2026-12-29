//! The system's Node-API (libace_napi.z.so), looked up by name: the runtimes export `napi_*`
//! functions of their own.

use std::ffi::{c_char, c_int, c_void};
use std::sync::OnceLock;

pub type Env = *mut c_void;
pub type Value = *mut c_void;
pub type Ref = *mut c_void;
pub type Deferred = *mut c_void;
pub type Info = *mut c_void;
pub type Callback = unsafe extern "C" fn(Env, Info) -> Value;
pub type Finalize = unsafe extern "C" fn(Env, *mut c_void, *mut c_void);

pub const PENDING_EXCEPTION: c_int = 10;

/// napi_valuetype
pub mod kind {
    pub const UNDEFINED: i32 = 0;
    pub const NULL: i32 = 1;
    pub const BOOLEAN: i32 = 2;
    pub const NUMBER: i32 = 3;
    pub const STRING: i32 = 4;
    pub const SYMBOL: i32 = 5;
    pub const FUNCTION: i32 = 7;
    pub const EXTERNAL: i32 = 8;
    pub const BIGINT: i32 = 9;
}

macro_rules! api {
    ($($field:ident = $symbol:literal ($($arg:ty),*);)*) => {
        pub struct Api {
            $(pub $field: unsafe extern "C" fn(Env $(, $arg)*) -> c_int,)*
        }

        impl Api {
            fn load() -> Result<Self, String> {
                // SAFETY: a system library; each symbol has the signature declared below
                unsafe {
                    let library = libc::dlopen(c"libace_napi.z.so".as_ptr(), libc::RTLD_NOW);
                    if library.is_null() {
                        return Err(crate::dlerror());
                    }
                    Ok(Api {
                        $($field: {
                            let symbol = libc::dlsym(library, concat!($symbol, "\0").as_ptr().cast());
                            if symbol.is_null() {
                                return Err(concat!("libace_napi.z.so has no ", $symbol).into());
                            }
                            std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Env $(, $arg)*) -> c_int>(symbol)
                        },)*
                    })
                }
            }
        }
    };
}

api! {
    type_of = "napi_typeof" (Value, *mut c_int);
    get_undefined = "napi_get_undefined" (*mut Value);
    get_null = "napi_get_null" (*mut Value);
    get_global = "napi_get_global" (*mut Value);
    get_boolean = "napi_get_boolean" (bool, *mut Value);
    create_double = "napi_create_double" (f64, *mut Value);
    create_string = "napi_create_string_utf16" (*const u16, usize, *mut Value);
    create_bigint = "napi_create_bigint_words" (c_int, usize, *const u64, *mut Value);
    create_object = "napi_create_object" (*mut Value);
    create_array = "napi_create_array_with_length" (usize, *mut Value);
    create_function = "napi_create_function" (*const c_char, usize, Callback, *mut c_void, *mut Value);
    create_error = "napi_create_error" (Value, Value, *mut Value);
    create_date = "napi_create_date" (f64, *mut Value);
    create_arraybuffer = "napi_create_arraybuffer" (usize, *mut *mut c_void, *mut Value);
    create_typedarray = "napi_create_typedarray" (c_int, usize, Value, usize, *mut Value);
    create_dataview = "napi_create_dataview" (usize, Value, usize, *mut Value);
    create_promise = "napi_create_promise" (*mut Deferred, *mut Value);
    resolve_deferred = "napi_resolve_deferred" (Deferred, Value);
    reject_deferred = "napi_reject_deferred" (Deferred, Value);
    get_bool = "napi_get_value_bool" (Value, *mut bool);
    get_double = "napi_get_value_double" (Value, *mut f64);
    get_string = "napi_get_value_string_utf16" (Value, *mut u16, usize, *mut usize);
    get_bigint = "napi_get_value_bigint_words" (Value, *mut c_int, *mut usize, *mut u64);
    get_date = "napi_get_date_value" (Value, *mut f64);
    is_array = "napi_is_array" (Value, *mut bool);
    is_arraybuffer = "napi_is_arraybuffer" (Value, *mut bool);
    is_typedarray = "napi_is_typedarray" (Value, *mut bool);
    is_dataview = "napi_is_dataview" (Value, *mut bool);
    is_promise = "napi_is_promise" (Value, *mut bool);
    is_error = "napi_is_error" (Value, *mut bool);
    is_date = "napi_is_date" (Value, *mut bool);
    get_array_length = "napi_get_array_length" (Value, *mut u32);
    get_arraybuffer_info = "napi_get_arraybuffer_info" (Value, *mut *mut c_void, *mut usize);
    get_typedarray_info = "napi_get_typedarray_info" (Value, *mut c_int, *mut usize, *mut *mut c_void, *mut Value, *mut usize);
    get_dataview_info = "napi_get_dataview_info" (Value, *mut usize, *mut *mut c_void, *mut Value, *mut usize);
    get_property = "napi_get_property" (Value, Value, *mut Value);
    set_property = "napi_set_property" (Value, Value, Value);
    has_property = "napi_has_property" (Value, Value, *mut bool);
    delete_property = "napi_delete_property" (Value, Value, *mut bool);
    get_named_property = "napi_get_named_property" (Value, *const c_char, *mut Value);
    get_element = "napi_get_element" (Value, u32, *mut Value);
    set_element = "napi_set_element" (Value, u32, Value);
    call_function = "napi_call_function" (Value, Value, usize, *const Value, *mut Value);
    new_instance = "napi_new_instance" (Value, usize, *const Value, *mut Value);
    instance_of = "napi_instanceof" (Value, Value, *mut bool);
    define_class = "napi_define_class" (*const c_char, usize, Callback, *mut c_void, usize, *const c_void, *mut Value);
    get_new_target = "napi_get_new_target" (Info, *mut Value);
    get_cb_info = "napi_get_cb_info" (Info, *mut usize, *mut Value, *mut Value, *mut *mut c_void);
    create_reference = "napi_create_reference" (Value, u32, *mut Ref);
    delete_reference = "napi_delete_reference" (Ref);
    get_reference_value = "napi_get_reference_value" (Ref, *mut Value);
    add_finalizer = "napi_add_finalizer" (Value, *mut c_void, Finalize, *mut c_void, *mut Ref);
    open_scope = "napi_open_handle_scope" (*mut *mut c_void);
    close_scope = "napi_close_handle_scope" (*mut c_void);
    throw = "napi_throw" (Value);
    is_exception_pending = "napi_is_exception_pending" (*mut bool);
    take_exception = "napi_get_and_clear_last_exception" (*mut Value);
    load_module = "napi_load_module_with_info" (*const c_char, *const c_char, *mut Value);
    get_uv_loop = "napi_get_uv_event_loop" (*mut *mut c_void);
    run_event_loop = "napi_run_event_loop" (c_int);
    create_runtime = "napi_create_ark_runtime" ();
    destroy_runtime = "napi_destroy_ark_runtime" ();
}

pub fn api() -> Result<&'static Api, String> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(Api::load).as_ref().map_err(Clone::clone)
}
