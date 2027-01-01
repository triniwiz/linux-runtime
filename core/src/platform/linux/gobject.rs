//! GObject classes implemented by a JS engine: GType registration, class and interface
//! initialization, the property / finalize / toggle-notify handlers, and GValues.
//! Vtable slots hold C function pointers the engine made for the class's methods.

use super::glib::gpointer;
use std::ffi::{c_char, c_long, c_ulong, CStr, CString};
use std::sync::{Mutex, OnceLock, PoisonError};

pub type GType = usize;

#[repr(C)]
#[derive(Default)]
pub struct GValue {
    pub g_type: GType,
    pub data: [u64; 2],
}

#[repr(C)]
struct GTypeQuery {
    type_: GType,
    type_name: *const c_char,
    class_size: u32,
    instance_size: u32,
}

#[repr(C)]
struct GTypeInfo {
    class_size: u16,
    base_init: usize,
    base_finalize: usize,
    class_init: Option<unsafe extern "C" fn(gpointer, gpointer)>,
    class_finalize: usize,
    class_data: gpointer,
    instance_size: u16,
    n_preallocs: u16,
    instance_init: usize,
    value_table: usize,
}

#[repr(C)]
struct GInterfaceInfo {
    interface_init: Option<unsafe extern "C" fn(gpointer, gpointer)>,
    interface_finalize: usize,
    interface_data: gpointer,
}

type ObjectFn = unsafe extern "C" fn(gpointer);
type PropertyFn = unsafe extern "C" fn(gpointer, u32, *mut GValue, gpointer);

#[repr(C)]
struct GObjectClass {
    g_type: GType,
    construct_properties: gpointer,
    constructor: usize,
    set_property: Option<PropertyFn>,
    get_property: Option<PropertyFn>,
    dispose: Option<ObjectFn>,
    finalize: Option<ObjectFn>,
}

#[repr(C)]
struct GParamSpec {
    g_type_instance: gpointer,
    name: *const c_char,
    flags: u32,
    value_type: GType,
    owner_type: GType,
    _nick: gpointer,
    _blurb: gpointer,
    _qdata: gpointer,
    _ref_count: u32,
    /// gobject.c's PARAM_SPEC_PARAM_ID
    param_id: u32,
}

#[repr(C)]
struct GSignalQuery {
    signal_id: u32,
    signal_name: *const c_char,
    itype: GType,
    signal_flags: u32,
    return_type: GType,
    n_params: u32,
    param_types: *const GType,
}

pub type ToggleNotify = unsafe extern "C" fn(gpointer, gpointer, i32);
/// GClosureMarshal: (closure, return value, n params, params, invocation hint, marshal data)
pub type Marshal = unsafe extern "C" fn(gpointer, *mut GValue, u32, *const GValue, gpointer, gpointer);
pub type ClosureNotify = unsafe extern "C" fn(gpointer, gpointer);

#[repr(C)]
struct GClosure {
    flags: u32,
    marshal: gpointer,
    data: gpointer,
    notifiers: gpointer,
}

#[link(name = "gobject-2.0")]
extern "C" {
    fn g_type_query(type_: GType, query: *mut GTypeQuery);
    fn g_type_register_static(parent: GType, name: *const c_char, info: *const GTypeInfo, flags: u32) -> GType;
    fn g_type_add_interface_static(type_: GType, iface: GType, info: *const GInterfaceInfo);
    fn g_type_set_qdata(type_: GType, quark: u32, data: gpointer);
    fn g_type_get_qdata(type_: GType, quark: u32) -> gpointer;
    fn g_type_parent(type_: GType) -> GType;
    fn g_type_name(type_: GType) -> *const c_char;
    fn g_type_test_flags(type_: GType, flags: u32) -> i32;
    fn g_type_is_a(type_: GType, is_a_type: GType) -> i32;
    fn g_initially_unowned_get_type() -> GType;
    fn g_object_class_list_properties(class: gpointer, n: *mut u32) -> *mut gpointer;
    fn g_type_interfaces(type_: GType, n: *mut u32) -> *mut GType;
    fn g_object_get_property(object: gpointer, name: *const c_char, value: *mut GValue);
    fn g_object_set_property(object: gpointer, name: *const c_char, value: *const GValue);
    fn g_type_fundamental(type_: GType) -> GType;
    fn g_type_from_name(name: *const c_char) -> GType;
    fn g_type_class_ref(type_: GType) -> gpointer;
    fn g_type_class_unref(class: gpointer);
    fn g_object_class_install_property(class: gpointer, id: u32, pspec: gpointer);
    fn g_object_class_override_property(class: gpointer, id: u32, name: *const c_char);
    fn g_object_class_find_property(class: gpointer, name: *const c_char) -> gpointer;
    fn g_object_interface_find_property(iface: gpointer, name: *const c_char) -> gpointer;
    fn g_type_default_interface_ref(type_: GType) -> gpointer;
    fn g_type_class_peek(type_: GType) -> gpointer;
    fn g_type_interface_peek(class: gpointer, iface: GType) -> gpointer;
    fn g_type_default_interface_peek(type_: GType) -> gpointer;
    fn g_signal_handlers_disconnect_matched(
        instance: gpointer,
        mask: u32,
        id: u32,
        detail: u32,
        closure: gpointer,
        func: gpointer,
        data: gpointer,
    ) -> u32;
    fn g_param_spec_get_redirect_target(pspec: gpointer) -> gpointer;
    fn g_signal_newv(
        name: *const c_char,
        itype: GType,
        flags: u32,
        class_closure: gpointer,
        accumulator: gpointer,
        accu_data: gpointer,
        c_marshaller: gpointer,
        return_type: GType,
        n_params: u32,
        param_types: *const GType,
    ) -> u32;
    fn g_signal_parse_name(detailed: *const c_char, itype: GType, id: *mut u32, detail: *mut u32, force: i32) -> i32;
    fn g_signal_query(id: u32, query: *mut GSignalQuery);
    fn g_closure_new_simple(size: u32, data: gpointer) -> gpointer;
    fn g_closure_set_marshal(closure: gpointer, marshal: Marshal);
    fn g_closure_add_finalize_notifier(closure: gpointer, data: gpointer, notify: ClosureNotify);
    fn g_signal_connect_closure_by_id(instance: gpointer, id: u32, detail: u32, closure: gpointer, after: i32) -> c_ulong;
    fn g_signal_emitv(params: *const GValue, id: u32, detail: u32, ret: *mut GValue);
    pub fn g_object_new_with_properties(
        type_: GType,
        n: u32,
        names: *const *const c_char,
        values: *const GValue,
    ) -> gpointer;
    pub fn g_object_is_floating(object: gpointer) -> i32;
    pub fn g_object_ref_sink(object: gpointer) -> gpointer;
    pub fn g_object_unref(object: gpointer);
    pub fn g_object_add_toggle_ref(object: gpointer, notify: ToggleNotify, data: gpointer);
    pub fn g_object_remove_toggle_ref(object: gpointer, notify: ToggleNotify, data: gpointer);
    fn g_value_init(value: *mut GValue, type_: GType) -> *mut GValue;
    fn g_value_unset(value: *mut GValue);
    fn g_value_set_boolean(v: *mut GValue, x: i32);
    fn g_value_set_schar(v: *mut GValue, x: i8);
    fn g_value_set_uchar(v: *mut GValue, x: u8);
    fn g_value_set_int(v: *mut GValue, x: i32);
    fn g_value_set_uint(v: *mut GValue, x: u32);
    fn g_value_set_long(v: *mut GValue, x: c_long);
    fn g_value_set_ulong(v: *mut GValue, x: c_ulong);
    fn g_value_set_int64(v: *mut GValue, x: i64);
    fn g_value_set_uint64(v: *mut GValue, x: u64);
    fn g_value_set_float(v: *mut GValue, x: f32);
    fn g_value_set_double(v: *mut GValue, x: f64);
    fn g_value_set_string(v: *mut GValue, x: *const c_char);
    fn g_value_set_enum(v: *mut GValue, x: i32);
    fn g_value_set_flags(v: *mut GValue, x: u32);
    fn g_value_set_object(v: *mut GValue, x: gpointer);
    fn g_value_set_boxed(v: *mut GValue, x: gpointer);
    fn g_value_set_pointer(v: *mut GValue, x: gpointer);
    fn g_value_set_variant(v: *mut GValue, x: gpointer);
    fn g_value_set_param(v: *mut GValue, x: gpointer);
    fn g_value_get_boolean(v: *const GValue) -> i32;
    fn g_value_get_schar(v: *const GValue) -> i8;
    fn g_value_get_uchar(v: *const GValue) -> u8;
    fn g_value_get_int(v: *const GValue) -> i32;
    fn g_value_get_uint(v: *const GValue) -> u32;
    fn g_value_get_long(v: *const GValue) -> c_long;
    fn g_value_get_ulong(v: *const GValue) -> c_ulong;
    fn g_value_get_int64(v: *const GValue) -> i64;
    fn g_value_get_uint64(v: *const GValue) -> u64;
    fn g_value_get_float(v: *const GValue) -> f32;
    fn g_value_get_double(v: *const GValue) -> f64;
    fn g_value_get_string(v: *const GValue) -> *const c_char;
    fn g_value_get_enum(v: *const GValue) -> i32;
    fn g_value_get_flags(v: *const GValue) -> u32;
    fn g_value_get_object(v: *const GValue) -> gpointer;
    fn g_value_get_boxed(v: *const GValue) -> gpointer;
    fn g_value_get_pointer(v: *const GValue) -> gpointer;
    fn g_value_get_variant(v: *const GValue) -> gpointer;
    fn g_value_get_param(v: *const GValue) -> gpointer;
}

#[link(name = "glib-2.0")]
extern "C" {
    fn g_quark_from_static_string(s: *const c_char) -> u32;
    fn glib_check_version(major: u32, minor: u32, micro: u32) -> *const c_char;
}

// fundamental type n is n << 2
pub const G_TYPE_INTERFACE: GType = 2 << 2;
pub const G_TYPE_CHAR: GType = 3 << 2;
pub const G_TYPE_UCHAR: GType = 4 << 2;
pub const G_TYPE_BOOLEAN: GType = 5 << 2;
pub const G_TYPE_INT: GType = 6 << 2;
pub const G_TYPE_UINT: GType = 7 << 2;
pub const G_TYPE_LONG: GType = 8 << 2;
pub const G_TYPE_ULONG: GType = 9 << 2;
pub const G_TYPE_INT64: GType = 10 << 2;
pub const G_TYPE_UINT64: GType = 11 << 2;
pub const G_TYPE_ENUM: GType = 12 << 2;
pub const G_TYPE_FLAGS: GType = 13 << 2;
pub const G_TYPE_FLOAT: GType = 14 << 2;
pub const G_TYPE_DOUBLE: GType = 15 << 2;
pub const G_TYPE_STRING: GType = 16 << 2;
pub const G_TYPE_POINTER: GType = 17 << 2;
pub const G_TYPE_BOXED: GType = 18 << 2;
pub const G_TYPE_PARAM: GType = 19 << 2;
pub const G_TYPE_OBJECT: GType = 20 << 2;
pub const G_TYPE_VARIANT: GType = 21 << 2;
pub const G_TYPE_NONE: GType = 1 << 2;

/// Callbacks into the engine that defined a class, made on any thread.
pub trait Host: Sync {
    fn get_property(&self, class: u32, object: usize, index: usize, value: *mut GValue);
    fn set_property(&self, class: u32, object: usize, index: usize, value: *const GValue);
    /// The GObject is finalized: its JS object goes.
    fn finalize(&self, object: usize);
    fn toggle(&self, object: usize, is_last: bool);
}

pub struct Slot {
    pub offset: usize,
    pub code: usize,
}

pub enum Property {
    /// a GParamSpec made by the class
    Install(usize),
    /// a parent class's or interface's property, by name
    Override(std::ffi::CString),
}

pub struct Signal {
    pub name: std::ffi::CString,
    pub flags: u32,
    pub return_type: GType,
    pub params: Vec<GType>,
}

pub struct Interface {
    pub gtype: GType,
    pub slots: Vec<Slot>,
}

pub struct ClassDef {
    pub host: &'static dyn Host,
    /// the engine's index of the class
    pub class: u32,
    pub vfuncs: Vec<Slot>,
    pub interfaces: Vec<Interface>,
    pub properties: Vec<Property>,
    pub signals: Vec<Signal>,
    gtype: std::cell::Cell<GType>,
    /// GObjectClass.finalize of the nearest native ancestor
    parent_finalize: std::cell::Cell<Option<ObjectFn>>,
    /// a JS class's parent is a native class: its finalize is ours
    root: bool,
}

// read on other threads only after class_init wrote it, under GLib's type lock
unsafe impl Sync for ClassDef {}
unsafe impl Send for ClassDef {}

impl ClassDef {
    pub fn new(host: &'static dyn Host, class: u32, root: bool) -> Self {
        ClassDef {
            host,
            class,
            vfuncs: Vec::new(),
            interfaces: Vec::new(),
            properties: Vec::new(),
            signals: Vec::new(),
            gtype: std::cell::Cell::new(0),
            parent_finalize: std::cell::Cell::new(None),
            root,
        }
    }

    pub fn gtype(&self) -> GType {
        self.gtype.get()
    }
}

fn quark() -> u32 {
    static QUARK: OnceLock<u32> = OnceLock::new();
    *QUARK.get_or_init(|| unsafe { g_quark_from_static_string(c"nativescript-js-class".as_ptr()) })
}

/// The JS class definition of `gtype` (not of its ancestors).
pub fn class_def(gtype: GType) -> Option<&'static ClassDef> {
    let def = unsafe { g_type_get_qdata(gtype, quark()) } as *const ClassDef;
    (!def.is_null()).then(|| unsafe { &*def })
}

/// The JS class definition of an instance's class or its nearest JS ancestor.
pub fn instance_class(object: usize) -> Option<&'static ClassDef> {
    let mut gtype = instance_type(object);
    while gtype != 0 {
        if let Some(def) = class_def(gtype) {
            return Some(def);
        }
        gtype = unsafe { g_type_parent(gtype) };
    }
    None
}

/// GObject.ref_count
#[inline]
pub fn ref_count(object: usize) -> u32 {
    // after the GTypeInstance's class pointer
    unsafe { (*((object + std::mem::size_of::<usize>()) as *const std::sync::atomic::AtomicU32)).load(std::sync::atomic::Ordering::Relaxed) }
}

/// G_TYPE_FROM_INSTANCE
#[inline]
pub fn instance_type(object: usize) -> GType {
    unsafe { **(object as *const *const GType) }
}

pub fn type_query(gtype: GType) -> (u32, u32) {
    let mut q = GTypeQuery {
        type_: 0,
        type_name: std::ptr::null(),
        class_size: 0,
        instance_size: 0,
    };
    unsafe { g_type_query(gtype, &mut q) };
    (q.class_size, q.instance_size)
}

/// G_TYPE_FLAG_FINAL
fn is_final(gtype: GType) -> bool {
    // GLib before 2.70 has no final types, and reports flags it doesn't know as set
    static FINAL_TYPES: OnceLock<bool> = OnceLock::new();
    *FINAL_TYPES.get_or_init(|| unsafe { glib_check_version(2, 70, 0) }.is_null())
        && unsafe { g_type_test_flags(gtype, 1 << 6) } != 0
}

/// Registers `name`, or `name_2` and so on when it's taken, deriving from `parent`, implemented
/// by `def` (kept for the process's lifetime, as GTypes are).
pub fn register(parent: GType, name: &CStr, def: ClassDef) -> Result<GType, String> {
    let parent_name = || unsafe { CStr::from_ptr(g_type_name(parent)) }.to_string_lossy().into_owned();
    if is_final(parent) {
        return Err(format!("{} is final and can't be subclassed", parent_name()));
    }
    let (class_size, instance_size) = type_query(parent);
    if class_size == 0 {
        return Err(format!("{} can't be subclassed", parent_name()));
    }
    let def: &'static ClassDef = Box::leak(Box::new(def));
    let info = GTypeInfo {
        class_size: class_size as u16,
        base_init: 0,
        base_finalize: 0,
        class_init: Some(class_init),
        class_finalize: 0,
        class_data: def as *const ClassDef as gpointer,
        instance_size: instance_size as u16,
        n_preallocs: 0,
        instance_init: 0,
        value_table: 0,
    };
    // workers register classes too: a name found free has to stay free until it's taken
    static NAMES: Mutex<()> = Mutex::new(());
    let gtype = {
        let _lock = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
        let mut unique = name.to_owned();
        for n in 2.. {
            if type_from_name(&unique) == 0 {
                break;
            }
            unique = CString::new(format!("{}_{n}", name.to_string_lossy())).unwrap();
        }
        unsafe { g_type_register_static(parent, unique.as_ptr(), &info, 0) }
    };
    if gtype == 0 {
        return Err(format!("GLib refused to register {}", name.to_string_lossy()));
    }
    def.gtype.set(gtype);
    unsafe { g_type_set_qdata(gtype, quark(), def as *const ClassDef as gpointer) };
    for (i, iface) in def.interfaces.iter().enumerate() {
        let data: &'static (usize, usize) = Box::leak(Box::new((def as *const ClassDef as usize, i)));
        let info = GInterfaceInfo {
            interface_init: Some(interface_init),
            interface_finalize: 0,
            interface_data: data as *const (usize, usize) as gpointer,
        };
        unsafe { g_type_add_interface_static(gtype, iface.gtype, &info) };
    }
    Ok(gtype)
}

pub fn type_from_name(name: &CStr) -> GType {
    unsafe { g_type_from_name(name.as_ptr()) }
}

pub fn type_name(gtype: GType) -> &'static CStr {
    let name = unsafe { g_type_name(gtype) };
    if name.is_null() {
        c""
    } else {
        unsafe { CStr::from_ptr(name) }
    }
}

pub fn type_parent(gtype: GType) -> GType {
    unsafe { g_type_parent(gtype) }
}

pub fn is_a(gtype: GType, of: GType) -> bool {
    unsafe { g_type_is_a(gtype, of) != 0 }
}

/// Whether a new instance's creation reference is the caller's: an InitiallyUnowned that
/// is no longer floating was sunk by someone else (a GtkWindow, for GTK's list of windows).
pub fn new_is_owned(gtype: GType, object: usize) -> bool {
    unsafe { g_object_is_floating(object as gpointer) != 0 || !is_a(gtype, g_initially_unowned_get_type()) }
}

/// G_TYPE_FLAG_ABSTRACT
pub fn is_abstract(gtype: GType) -> bool {
    unsafe { g_type_test_flags(gtype, 1 << 4) != 0 }
}

unsafe fn write_slots(memory: gpointer, slots: &[Slot]) {
    for slot in slots {
        unsafe { ((memory as usize + slot.offset) as *mut usize).write_unaligned(slot.code) };
    }
}

unsafe fn copy_slots(from: gpointer, to: gpointer, slots: &[Slot]) {
    for slot in slots {
        unsafe {
            let code = ((from as usize + slot.offset) as *const usize).read_unaligned();
            ((to as usize + slot.offset) as *mut usize).write_unaligned(code);
        }
    }
}

/// Gives the vfuncs of an engine's classes their parent class's implementations: the
/// engine goes, while GTypes and maybe some instances stay. `defs`: parents first.
pub fn restore_vfuncs(defs: impl Iterator<Item = &'static ClassDef>) {
    for def in defs {
        let parent = unsafe { g_type_class_peek(g_type_parent(def.gtype())) };
        let class = unsafe { g_type_class_peek(def.gtype()) };
        if class.is_null() || parent.is_null() {
            continue;
        }
        // a class starts as a copy of its parent, JS vfuncs included
        let mut gtype = def.gtype();
        while let Some(ancestor) = class_def(gtype) {
            unsafe { copy_slots(parent, class, &ancestor.vfuncs) };
            for iface in &ancestor.interfaces {
                unsafe {
                    let vtable = g_type_interface_peek(class, iface.gtype);
                    let mut from = g_type_interface_peek(parent, iface.gtype);
                    if from.is_null() {
                        from = g_type_default_interface_peek(iface.gtype);
                    }
                    if !vtable.is_null() && !from.is_null() {
                        copy_slots(from, vtable, &iface.slots);
                    }
                }
            }
            gtype = unsafe { g_type_parent(gtype) };
        }
    }
}

unsafe extern "C" fn class_init(klass: gpointer, data: gpointer) {
    let def = unsafe { &*(data as *const ClassDef) };
    let object_class = unsafe { &mut *(klass as *mut GObjectClass) };
    if def.root {
        def.parent_finalize.set(object_class.finalize);
        object_class.finalize = Some(finalize);
    }
    if !def.properties.is_empty() {
        // GObject checks the handlers are set before properties are installed
        object_class.set_property = Some(set_property);
        object_class.get_property = Some(get_property);
        for (i, property) in def.properties.iter().enumerate() {
            let id = i as u32 + 1;
            match property {
                Property::Install(pspec) => unsafe {
                    g_object_class_install_property(klass, id, *pspec as gpointer)
                },
                Property::Override(name) => unsafe {
                    g_object_class_override_property(klass, id, name.as_ptr())
                },
            }
        }
    }
    for signal in &def.signals {
        unsafe {
            g_signal_newv(
                signal.name.as_ptr(),
                def.gtype(),
                signal.flags,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                signal.return_type,
                signal.params.len() as u32,
                signal.params.as_ptr(),
            )
        };
    }
    unsafe { write_slots(klass, &def.vfuncs) };
}

unsafe extern "C" fn interface_init(vtable: gpointer, data: gpointer) {
    let &(def, i) = unsafe { &*(data as *const (usize, usize)) };
    let def = unsafe { &*(def as *const ClassDef) };
    unsafe { write_slots(vtable, &def.interfaces[i].slots) };
}

/// The JS class whose property `id` is `pspec`: the class that installed it, or for an
/// overridden property (GObject passes the interface's or parent's pspec) the class
/// in the instance's chain that overrode it.
unsafe fn owner(object: gpointer, id: u32, pspec: gpointer) -> Option<&'static ClassDef> {
    let pspec = unsafe { &*(pspec as *const GParamSpec) };
    if let Some(def) = class_def(pspec.owner_type) {
        return Some(def);
    }
    let name = unsafe { CStr::from_ptr(pspec.name) };
    let mut gtype = instance_type(object as usize);
    while gtype != 0 {
        if let Some(def) = class_def(gtype) {
            if let Some(Property::Override(n)) = def.properties.get(id as usize - 1) {
                if n.as_c_str() == name {
                    return Some(def);
                }
            }
        }
        gtype = unsafe { g_type_parent(gtype) };
    }
    None
}

unsafe extern "C" fn set_property(object: gpointer, id: u32, value: *mut GValue, pspec: gpointer) {
    if let Some(def) = unsafe { owner(object, id, pspec) } {
        def.host.set_property(def.class, object as usize, id as usize - 1, value);
    }
}

unsafe extern "C" fn get_property(object: gpointer, id: u32, value: *mut GValue, pspec: gpointer) {
    if let Some(def) = unsafe { owner(object, id, pspec) } {
        def.host.get_property(def.class, object as usize, id as usize - 1, value);
    }
}

unsafe extern "C" fn finalize(object: gpointer) {
    // the root JS class of the instance's class chain installed this, and holds the
    // native ancestor's finalize
    let mut gtype = instance_type(object as usize);
    let mut root = None;
    while gtype != 0 {
        if let Some(def) = class_def(gtype) {
            if def.root {
                root = Some(def);
                break;
            }
        }
        gtype = unsafe { g_type_parent(gtype) };
    }
    let Some(def) = root else { return };
    def.host.finalize(object as usize);
    if let Some(parent) = def.parent_finalize.get() {
        unsafe { parent(object) };
    }
}

/// Toggle-notify of JS objects' references: `data` is the instance's ClassDef.
pub unsafe extern "C" fn toggle_notify(data: gpointer, object: gpointer, is_last: i32) {
    let def = unsafe { &*(data as *const ClassDef) };
    def.host.toggle(object as usize, is_last != 0);
}

pub fn param_value_type(pspec: usize) -> GType {
    unsafe { (*(pspec as *const GParamSpec)).value_type }
}

/// GParamSpec of the property `name` (canonical form) of `gtype`'s class.
pub fn find_property(gtype: GType, name: &CStr) -> Option<usize> {
    unsafe {
        let klass = g_type_class_ref(gtype);
        let pspec = g_object_class_find_property(klass, name.as_ptr());
        g_type_class_unref(klass);
        (!pspec.is_null()).then_some(pspec as usize)
    }
}

pub struct SignalInfo {
    pub id: u32,
    pub detail: u32,
    pub return_type: GType,
    pub params: Vec<GType>,
}

/// (signal id, detail quark) of a signal name with an optional `::detail`.
pub fn parse_signal(gtype: GType, detailed: &CStr) -> Option<(u32, u32)> {
    let (mut id, mut detail) = (0u32, 0u32);
    (unsafe { g_signal_parse_name(detailed.as_ptr(), gtype, &mut id, &mut detail, 1) } != 0).then_some((id, detail))
}

/// Connects a GClosure whose `data` is `data`, called through `marshal` with the
/// signal's GValues; `notify` runs when GLib finalizes it.
pub fn connect_closure(
    instance: usize,
    (id, detail): (u32, u32),
    marshal: Marshal,
    data: usize,
    notify: ClosureNotify,
    notify_data: usize,
    after: bool,
) -> u64 {
    unsafe {
        let closure = g_closure_new_simple(std::mem::size_of::<GClosure>() as u32, data as gpointer);
        g_closure_set_marshal(closure, marshal);
        g_closure_add_finalize_notifier(closure, notify_data as gpointer, notify);
        g_signal_connect_closure_by_id(instance as gpointer, id, detail, closure, after as i32) as u64
    }
}

/// Disconnects the handler of `instance` whose closure has this `data`.
pub fn disconnect_data(instance: usize, data: usize) {
    const MATCH_DATA: u32 = 1 << 4;
    unsafe { g_signal_handlers_disconnect_matched(instance as gpointer, MATCH_DATA, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), data as gpointer) };
}

/// Disconnects the handler of `instance` that calls the C function `code`.
pub fn disconnect_code(instance: usize, code: usize) {
    const MATCH_FUNC: u32 = 1 << 3;
    unsafe { g_signal_handlers_disconnect_matched(instance as gpointer, MATCH_FUNC, 0, 0, std::ptr::null_mut(), code as gpointer, std::ptr::null_mut()) };
}

/// The `data` of a closure made by [`connect_closure`].
///
/// # Safety
/// `closure` is a GClosure.
pub unsafe fn closure_data(closure: gpointer) -> usize {
    unsafe { (*(closure as *const GClosure)).data as usize }
}

pub fn signal_info(gtype: GType, detailed: &CStr) -> Option<SignalInfo> {
    let (id, detail) = parse_signal(gtype, detailed)?;
    let mut q = GSignalQuery {
        signal_id: 0,
        signal_name: std::ptr::null(),
        itype: 0,
        signal_flags: 0,
        return_type: 0,
        n_params: 0,
        param_types: std::ptr::null(),
    };
    unsafe { g_signal_query(id, &mut q) };
    // G_SIGNAL_TYPE_STATIC_SCOPE is the low bit
    let params = (0..q.n_params as usize)
        .map(|i| unsafe { *q.param_types.add(i) } & !1)
        .collect();
    Some(SignalInfo { id, detail, return_type: q.return_type & !1, params })
}

/// Emits with `values[0]` the instance; `ret` initialized to the return type, if any.
pub fn emit(values: &[GValue], signal: &SignalInfo, ret: Option<&mut GValue>) {
    let ret = ret.map_or(std::ptr::null_mut(), |r| r as *mut GValue);
    unsafe { g_signal_emitv(values.as_ptr(), signal.id, signal.detail, ret) };
}

/// A GValue initialized to a type, unset when dropped.
pub struct Value(pub GValue);

impl Value {
    pub fn new(gtype: GType) -> Self {
        let mut v = Value(GValue::default());
        unsafe { g_value_init(&mut v.0, gtype) };
        v
    }
}

impl Drop for Value {
    fn drop(&mut self) {
        unsafe { g_value_unset(&mut self.0) };
    }
}

/// GValues initialized to `types`, unset when dropped.
pub struct Values(pub Vec<GValue>);

impl Values {
    pub fn with_types(types: &[GType]) -> Self {
        let mut v: Vec<GValue> = types.iter().map(|_| GValue::default()).collect();
        for (value, &t) in v.iter_mut().zip(types) {
            unsafe { g_value_init(value, t) };
        }
        Values(v)
    }
}

impl Drop for Values {
    fn drop(&mut self) {
        for v in &mut self.0 {
            if v.g_type != 0 {
                unsafe { g_value_unset(v) };
            }
        }
    }
}

pub fn value_init(value: &mut GValue, gtype: GType) {
    unsafe { g_value_init(value, gtype) };
}

/// A GValue's contents, independent of the engine.
pub enum Val<'a> {
    None,
    Bool(bool),
    I64(i64),
    U64(u64),
    F64(f64),
    Str(Option<&'a CStr>),
    /// a GObject (or an object implementing an interface)
    Object(usize),
    /// boxed, pointer, variant and param values
    Pointer(usize),
}

pub fn fundamental(gtype: GType) -> GType {
    if gtype <= G_TYPE_VARIANT {
        gtype
    } else {
        unsafe { g_type_fundamental(gtype) }
    }
}

/// # Safety
/// `value` is an initialized GValue.
pub unsafe fn read<'a>(value: *const GValue) -> Val<'a> {
    unsafe {
        match fundamental((*value).g_type) {
            G_TYPE_BOOLEAN => Val::Bool(g_value_get_boolean(value) != 0),
            G_TYPE_CHAR => Val::I64(g_value_get_schar(value) as i64),
            G_TYPE_UCHAR => Val::I64(g_value_get_uchar(value) as i64),
            G_TYPE_INT => Val::I64(g_value_get_int(value) as i64),
            G_TYPE_UINT => Val::I64(g_value_get_uint(value) as i64),
            G_TYPE_LONG => Val::I64(g_value_get_long(value) as i64),
            G_TYPE_ULONG => Val::U64(g_value_get_ulong(value) as u64),
            G_TYPE_INT64 => Val::I64(g_value_get_int64(value)),
            G_TYPE_UINT64 => Val::U64(g_value_get_uint64(value)),
            G_TYPE_FLOAT => Val::F64(g_value_get_float(value) as f64),
            G_TYPE_DOUBLE => Val::F64(g_value_get_double(value)),
            G_TYPE_ENUM => Val::I64(g_value_get_enum(value) as i64),
            G_TYPE_FLAGS => Val::I64(g_value_get_flags(value) as i64),
            G_TYPE_STRING => {
                let s = g_value_get_string(value);
                Val::Str((!s.is_null()).then(|| CStr::from_ptr(s)))
            }
            G_TYPE_OBJECT | G_TYPE_INTERFACE => Val::Object(g_value_get_object(value) as usize),
            G_TYPE_BOXED => Val::Pointer(g_value_get_boxed(value) as usize),
            G_TYPE_POINTER => Val::Pointer(g_value_get_pointer(value) as usize),
            G_TYPE_VARIANT => Val::Pointer(g_value_get_variant(value) as usize),
            G_TYPE_PARAM => Val::Pointer(g_value_get_param(value) as usize),
            _ => Val::None,
        }
    }
}

/// The JS value of a GValue's type, as the engine converted it.
pub enum In<'a> {
    Bool(bool),
    Number(f64),
    BigInt(i64),
    BigUint(u64),
    Str(Option<&'a CStr>),
    /// an address: a GObject, Pointer, struct view or NULL
    Address(usize),
}

impl In<'_> {
    fn int(&self) -> i64 {
        match *self {
            In::Bool(b) => b as i64,
            In::Number(n) => n as i64,
            In::BigInt(n) => n,
            In::BigUint(n) => n as i64,
            In::Address(a) => a as i64,
            In::Str(_) => 0,
        }
    }
    fn float(&self) -> f64 {
        match *self {
            In::Number(n) => n,
            In::BigInt(n) => n as f64,
            In::BigUint(n) => n as f64,
            ref other => other.int() as f64,
        }
    }
    fn address(&self) -> usize {
        match *self {
            In::Address(a) => a,
            _ => 0,
        }
    }
}

/// Sets an initialized GValue; `Err` names the unsupported type.
///
/// # Safety
/// `value` is an initialized GValue.
pub unsafe fn write(value: *mut GValue, v: In) -> Result<(), String> {
    unsafe {
        let gtype = (*value).g_type;
        match fundamental(gtype) {
            G_TYPE_BOOLEAN => g_value_set_boolean(value, match v {
                In::Bool(b) => b as i32,
                ref other => (other.float() != 0.0) as i32,
            }),
            G_TYPE_CHAR => g_value_set_schar(value, v.int() as i8),
            G_TYPE_UCHAR => g_value_set_uchar(value, v.int() as u8),
            G_TYPE_INT => g_value_set_int(value, v.int() as i32),
            G_TYPE_UINT => g_value_set_uint(value, v.int() as u32),
            G_TYPE_LONG => g_value_set_long(value, v.int() as c_long),
            G_TYPE_ULONG => g_value_set_ulong(value, match v {
                In::BigUint(n) => n as c_ulong,
                ref other => other.int() as c_ulong,
            }),
            G_TYPE_INT64 => g_value_set_int64(value, v.int()),
            G_TYPE_UINT64 => g_value_set_uint64(value, match v {
                In::BigUint(n) => n,
                ref other => other.int() as u64,
            }),
            G_TYPE_FLOAT => g_value_set_float(value, v.float() as f32),
            G_TYPE_DOUBLE => g_value_set_double(value, v.float()),
            G_TYPE_ENUM => g_value_set_enum(value, v.int() as i32),
            G_TYPE_FLAGS => g_value_set_flags(value, v.int() as u32),
            G_TYPE_STRING => match v {
                In::Str(s) => g_value_set_string(value, s.map_or(std::ptr::null(), |s| s.as_ptr())),
                _ => g_value_set_string(value, std::ptr::null()),
            },
            G_TYPE_OBJECT | G_TYPE_INTERFACE => g_value_set_object(value, v.address() as gpointer),
            G_TYPE_BOXED => g_value_set_boxed(value, v.address() as gpointer),
            G_TYPE_POINTER => g_value_set_pointer(value, v.address() as gpointer),
            G_TYPE_VARIANT => g_value_set_variant(value, v.address() as gpointer),
            G_TYPE_PARAM => g_value_set_param(value, v.address() as gpointer),
            _ => return Err(format!("values of GType {gtype} are not supported")),
        }
    }
    Ok(())
}

/// What a JS value converts to for a GValue of `gtype`.
pub enum Want {
    Bool,
    Number,
    /// 64-bit: a Number or a BigInt
    Int64,
    UInt64,
    Str,
    Address,
}

pub fn want(gtype: GType) -> Option<Want> {
    Some(match fundamental(gtype) {
        G_TYPE_BOOLEAN => Want::Bool,
        G_TYPE_CHAR | G_TYPE_UCHAR | G_TYPE_INT | G_TYPE_UINT | G_TYPE_ENUM | G_TYPE_FLAGS
        | G_TYPE_FLOAT | G_TYPE_DOUBLE => Want::Number,
        G_TYPE_LONG | G_TYPE_INT64 => Want::Int64,
        G_TYPE_ULONG | G_TYPE_UINT64 => Want::UInt64,
        G_TYPE_STRING => Want::Str,
        G_TYPE_OBJECT | G_TYPE_INTERFACE | G_TYPE_BOXED | G_TYPE_POINTER | G_TYPE_VARIANT
        | G_TYPE_PARAM => Want::Address,
        _ => return None,
    })
}

/// `itemCount` / `item_count` -> `item-count`, GObject's canonical property names.
pub fn canonical_name(key: &str) -> String {
    let mut out = String::with_capacity(key.len() + 4);
    let chars: Vec<char> = key.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if c == '_' {
            out.push('-');
            continue;
        }
        if c.is_ascii_uppercase() && i > 0 {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_ascii_lowercase());
            if prev.is_ascii_lowercase() || prev.is_ascii_digit() || (prev.is_ascii_uppercase() && next_lower) {
                out.push('-');
            }
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// Creates an instance with construct properties.
pub fn new_object(gtype: GType, names: &[std::ffi::CString], values: &Values) -> usize {
    let ptrs: Vec<*const c_char> = names.iter().map(|n| n.as_ptr()).collect();
    unsafe {
        g_object_new_with_properties(gtype, ptrs.len() as u32, ptrs.as_ptr(), values.0.as_ptr()) as usize
    }
}

#[link(name = "glib-2.0")]
extern "C" {
    fn g_free(mem: gpointer);
}

/// The prefix of a type's functions (`gtk_label` for GtkLabel, `g_dbus_proxy` for
/// GDBusProxy): the type name split at capitals the way its `*_get_type` function is.
pub fn function_prefix(meta: &crate::metadata::MetaSet, type_name: &str) -> Option<String> {
    let mut words: Vec<&str> = Vec::new();
    let mut start = 0;
    for (i, c) in type_name.char_indices() {
        if c.is_ascii_uppercase() && i > 0 {
            words.push(&type_name[start..i]);
            start = i;
        }
    }
    words.push(&type_name[start..]);
    let n = (words.len() - 1).min(10);
    for mask in (0..1u32 << n).rev() {
        let mut prefix = words[0].to_ascii_lowercase();
        for (i, w) in words[1..].iter().enumerate() {
            if mask & (1 << i) != 0 {
                prefix.push('_');
            }
            prefix.push_str(&w.to_ascii_lowercase());
        }
        let found = meta
            .find(&format!("{prefix}_get_type"))
            .is_some_and(|m| m.kind() == crate::metadata::MetaKind::Function);
        if found {
            return Some(prefix);
        }
    }
    None
}

pub struct Method {
    /// the function's name without the type's prefix
    pub name: String,
    pub function: String,
}

/// Functions named `prefix_*` whose first parameter points to the struct `receiver`.
pub fn methods(native: &crate::native::Native, prefix: &str, receiver: &str) -> Vec<Method> {
    use crate::metadata::Type;
    let start = format!("{prefix}_");
    let receiver = receiver.trim_start_matches('_');
    let mut out = Vec::new();
    for (_, id) in native.functions_with_prefix(&start) {
        let Some(m) = native.meta.meta_at(*id) else { continue };
        let Some(name) = m.js_name().strip_prefix(&start) else { continue };
        if name.is_empty() || name == "get_type" {
            continue;
        }
        let Some(signature) = m.signature() else { continue };
        let takes = match signature.get(1) {
            Some(Type::Pointer(inner)) => matches!(&**inner, Type::Struct(s) if s.trim_start_matches('_') == receiver),
            _ => false,
        };
        if takes {
            out.push(Method { name: name.to_owned(), function: m.js_name().to_owned() });
        }
    }
    out
}

pub struct PropertyInfo {
    pub name: String,
    pub pspec: usize,
    pub readable: bool,
    /// writable after construction
    pub writable: bool,
    /// a C function reading it without a GValue (`gtk_widget_get_opacity`)
    pub getter: Option<String>,
    pub setter: Option<String>,
    /// a gboolean: the getter's int result reads as a boolean
    pub boolean: bool,
}

/// GObject properties `gtype` installs (not its ancestors'), with the class's C
/// functions reading and writing them when their types match the property's.
pub fn properties(native: &crate::native::Native, gtype: GType) -> Vec<PropertyInfo> {
    let type_name = type_name(gtype).to_string_lossy().into_owned();
    let prefix = function_prefix(&native.meta, &type_name);
    // a class implementing an interface's property often has only the interface's
    // functions for it (GSimpleAction:enabled is g_action_get_enabled)
    let interfaces: Vec<(GType, String, String)> = all_interfaces(gtype)
        .into_iter()
        .filter_map(|iface| {
            let name = self::type_name(iface).to_string_lossy().into_owned();
            let prefix = function_prefix(&native.meta, &name)?;
            Some((iface, name, prefix))
        })
        .collect();
    own_properties(gtype)
        .into_iter()
        .map(|(name, pspec)| {
            let (flags, value_type) = unsafe { ((*(pspec as *const GParamSpec)).flags, (*(pspec as *const GParamSpec)).value_type) };
            let value = fundamental(value_type);
            let snake = name.replace('-', "_");
            let find = |prefix: &str, receiver: &str, kind: &str, args: usize| {
                let candidates: &[&str] = if kind == "set" { &["set"] } else { &["get", "is"] };
                candidates.iter().find_map(|verb| {
                    let function = format!("{prefix}_{verb}_{snake}");
                    let meta = native.meta.find(&function).filter(|m| m.kind() == crate::metadata::MetaKind::Function && !m.is_variadic())?;
                    let signature = meta.signature()?;
                    let fits = signature.len() == args + 2
                        && receives(&signature[1], receiver)
                        && if kind == "set" { carries(value, &signature[2], false) } else { carries(value, &signature[0], true) };
                    fits.then_some(function)
                })
            };
            let accessor = |kind: &str, args: usize| {
                if let Some(f) = prefix.as_ref().and_then(|p| find(p, &type_name, kind, args)) {
                    return Some(f);
                }
                let cname = std::ffi::CString::new(name.as_str()).ok()?;
                interfaces.iter().find_map(|(iface, iface_name, iface_prefix)| {
                    interface_has_property(*iface, &cname).then(|| find(iface_prefix, iface_name, kind, args)).flatten()
                })
            };
            const READABLE: u32 = 1;
            const WRITABLE: u32 = 2;
            const CONSTRUCT_ONLY: u32 = 8;
            PropertyInfo {
                readable: flags & READABLE != 0,
                writable: flags & WRITABLE != 0 && flags & CONSTRUCT_ONLY == 0,
                getter: accessor("get", 0),
                setter: accessor("set", 1),
                boolean: value == G_TYPE_BOOLEAN,
                name,
                pspec,
            }
        })
        .collect()
}

fn receives(ty: &crate::metadata::Type, type_name: &str) -> bool {
    use crate::metadata::Type;
    matches!(ty, Type::Pointer(inner) if matches!(&**inner, Type::Struct(s) if s.trim_start_matches('_') == type_name))
}

/// Whether a C value of `ty` is the property's value as the GValue would give it.
/// Results returning a string to free (`char *`) don't qualify: the GValue copies.
fn carries(value: GType, ty: &crate::metadata::Type, result: bool) -> bool {
    use crate::metadata::Type;
    match value {
        G_TYPE_BOOLEAN => matches!(ty, Type::Bool | Type::Int | Type::UInt),
        G_TYPE_CHAR | G_TYPE_UCHAR | G_TYPE_INT | G_TYPE_UINT | G_TYPE_ENUM | G_TYPE_FLAGS => {
            matches!(ty, Type::Char | Type::UChar | Type::Short | Type::UShort | Type::Int | Type::UInt)
        }
        G_TYPE_LONG | G_TYPE_ULONG if std::mem::size_of::<c_long>() == 4 => matches!(ty, Type::Int | Type::UInt),
        G_TYPE_LONG | G_TYPE_ULONG | G_TYPE_INT64 | G_TYPE_UINT64 => {
            matches!(ty, Type::Long | Type::ULong | Type::LongLong | Type::ULongLong)
        }
        G_TYPE_FLOAT => matches!(ty, Type::Float),
        G_TYPE_DOUBLE => matches!(ty, Type::Double),
        G_TYPE_STRING => matches!(ty, Type::ConstCString) || !result && matches!(ty, Type::CString),
        G_TYPE_OBJECT | G_TYPE_INTERFACE => match ty {
            Type::Pointer(inner) => match &**inner {
                Type::Struct(s) => {
                    let gtype = std::ffi::CString::new(s.trim_start_matches('_')).map_or(0, |c| type_from_name(&c));
                    matches!(fundamental(gtype), G_TYPE_OBJECT | G_TYPE_INTERFACE) && gtype != 0
                }
                _ => false,
            },
            _ => false,
        },
        _ => false,
    }
}

/// GObject properties `gtype` installs (not its ancestors'): (name, GParamSpec).
fn own_properties(gtype: GType) -> Vec<(String, usize)> {
    if fundamental(gtype) != G_TYPE_OBJECT {
        return Vec::new();
    }
    let mut out = Vec::new();
    unsafe {
        // classes stay referenced: their GParamSpecs are kept by JS
        let class = g_type_class_ref(gtype);
        let mut n = 0;
        let list = g_object_class_list_properties(class, &mut n);
        for i in 0..n as usize {
            let pspec = *list.add(i) as *const GParamSpec;
            if (*pspec).owner_type == gtype {
                out.push((CStr::from_ptr((*pspec).name).to_string_lossy().into_owned(), pspec as usize));
            }
        }
        g_free(list as gpointer);
    }
    out
}

/// Every interface `gtype` implements, its ancestors' included.
fn all_interfaces(gtype: GType) -> Vec<GType> {
    unsafe {
        let mut n = 0;
        let list = g_type_interfaces(gtype, &mut n);
        let out = (0..n as usize).map(|i| *list.add(i)).collect();
        g_free(list as gpointer);
        out
    }
}

fn interface_has_property(iface: GType, name: &CStr) -> bool {
    // default vtables stay referenced, like the classes
    unsafe { !g_object_interface_find_property(g_type_default_interface_ref(iface), name.as_ptr()).is_null() }
}

/// Interfaces `gtype` implements that its parent doesn't.
pub fn own_interfaces(gtype: GType) -> Vec<GType> {
    let parent = type_parent(gtype);
    let mut out = Vec::new();
    unsafe {
        let mut n = 0;
        let list = g_type_interfaces(gtype, &mut n);
        for i in 0..n as usize {
            let iface = *list.add(i);
            if parent == 0 || !is_a(parent, iface) {
                out.push(iface);
            }
        }
        g_free(list as gpointer);
    }
    out
}

/// Reads a property the way `g_object_get_property` does once it has found the
/// GParamSpec: through the owner class's `get_property`.
pub fn read_property(object: usize, pspec: usize) -> Value {
    let spec = pspec as *const GParamSpec;
    let mut value = Value::new(unsafe { (*spec).value_type });
    unsafe {
        let class = g_type_class_peek((*spec).owner_type) as *const GObjectClass;
        match class.as_ref().and_then(|c| c.get_property) {
            Some(get) => {
                // overridden interface and parent properties
                let target = g_param_spec_get_redirect_target(pspec as gpointer);
                let target = if target.is_null() { pspec as gpointer } else { target };
                get(object as gpointer, (*spec).param_id, &mut value.0, target);
            }
            None => g_object_get_property(object as gpointer, (*spec).name, &mut value.0),
        }
    }
    value
}

/// A GValue of the property's type, for [`write_property`].
pub fn property_value(pspec: usize) -> Values {
    Values::with_types(&[unsafe { (*(pspec as *const GParamSpec)).value_type }])
}

pub fn write_property(object: usize, pspec: usize, value: &GValue) {
    unsafe { g_object_set_property(object as gpointer, (*(pspec as *const GParamSpec)).name, value) };
}

/// `max-width-chars` -> `maxWidthChars`
pub fn camel_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut upper = false;
    for c in name.chars() {
        if c == '-' || c == '_' {
            upper = true;
        } else if upper {
            out.push(c.to_ascii_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}
