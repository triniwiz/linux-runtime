//! Points a native addon's Node-API imports at the runtime: in an app, the dynamic linker finds
//! the system's `napi_*`, which are for ArkTS.

use std::ffi::{c_char, c_void, CStr};
use std::path::PathBuf;

#[repr(C)]
struct Dyn {
    tag: i64,
    value: usize,
}

#[repr(C)]
struct Rela {
    offset: u64,
    info: u64,
    addend: i64,
}

const DT_PLTRELSZ: i64 = 2;
const DT_STRTAB: i64 = 5;
const DT_SYMTAB: i64 = 6;
const DT_RELA: i64 = 7;
const DT_RELASZ: i64 = 8;
const DT_JMPREL: i64 = 23;

/// Relocations to a symbol's address: absolute, GOT entry, PLT entry.
#[cfg(target_arch = "aarch64")]
const ADDRESS_RELOCATIONS: [u32; 3] = [257, 1025, 1026];
#[cfg(target_arch = "x86_64")]
const ADDRESS_RELOCATIONS: [u32; 3] = [1, 6, 7];

/// The loaded object `address` is in.
unsafe fn object_of(address: *const c_void) -> Option<libc::Dl_info> {
    let mut info: libc::Dl_info = std::mem::zeroed();
    (libc::dladdr(address, &mut info) != 0 && !info.dli_fname.is_null()).then_some(info)
}

unsafe fn segments(base: usize) -> &'static [libc::Elf64_Phdr] {
    let header = &*(base as *const libc::Elf64_Ehdr);
    std::slice::from_raw_parts((base + header.e_phoff as usize) as *const _, header.e_phnum.into())
}

/// The part that's read-only after relocation, as whole pages.
unsafe fn read_only_range(base: usize) -> Option<(*mut c_void, usize)> {
    let relro = segments(base).iter().find(|s| s.p_type == libc::PT_GNU_RELRO)?;
    let page = libc::sysconf(libc::_SC_PAGESIZE) as usize;
    let start = (base + relro.p_vaddr as usize) & !(page - 1);
    let end = (base + (relro.p_vaddr + relro.p_memsz) as usize) & !(page - 1);
    (end > start).then_some((start as *mut c_void, end - start))
}

/// The file to load for the addon `name.node`: apps can only run code from `libs/`, as `libname.so`.
pub fn addon_file(path: PathBuf) -> PathBuf {
    let Some(name) = path.file_stem().map(|s| format!("lib{}.so", s.to_string_lossy())) else { return path };
    super::library_dirs().into_iter().map(|d| d.join(&name)).find(|p| p.exists()).unwrap_or(path)
}

/// # Safety
/// `init` is the init function of an addon that's just loaded, which no other thread uses yet.
pub unsafe fn bind_addon(init: *const c_void) {
    let Some(addon) = object_of(init) else { return };
    let Some(ours) = object_of(bind_addon as *const c_void) else { return };
    // null in an executable, whose symbols come first anyway
    let runtime = libc::dlopen(ours.dli_fname, libc::RTLD_NOW | libc::RTLD_NOLOAD);
    let base = addon.dli_fbase as usize;
    let Some(segment) = segments(base).iter().find(|s| s.p_type == libc::PT_DYNAMIC) else { return };
    if runtime.is_null() {
        return;
    }
    let mut dynamic = (base + segment.p_vaddr as usize) as *const Dyn;
    let (mut names, mut symbols, mut tables) = (0, 0, [(0, 0); 2]);
    while (*dynamic).tag != 0 {
        let value = base + (*dynamic).value;
        match (*dynamic).tag {
            DT_STRTAB => names = value,
            DT_SYMTAB => symbols = value,
            DT_RELA => tables[0].0 = value,
            DT_RELASZ => tables[0].1 = value - base,
            DT_JMPREL => tables[1].0 = value,
            DT_PLTRELSZ => tables[1].1 = value - base,
            _ => {}
        }
        dynamic = dynamic.add(1);
    }
    let symbol = |index: usize| &*(symbols as *const libc::Elf64_Sym).add(index);
    let mut slots = Vec::new();
    for (table, size) in tables.into_iter().filter(|t| t.0 != 0) {
        for relocation in std::slice::from_raw_parts(table as *const Rela, size / size_of::<Rela>()) {
            let symbol = symbol((relocation.info >> 32) as usize);
            if symbol.st_shndx != 0 || !ADDRESS_RELOCATIONS.contains(&(relocation.info as u32)) {
                continue;
            }
            let name = CStr::from_ptr((names + symbol.st_name as usize) as *const c_char);
            if name.to_bytes().starts_with(b"napi_") || name.to_bytes().starts_with(b"node_api_") {
                let address = libc::dlsym(runtime, name.as_ptr()) as usize;
                if address != 0 {
                    slots.push(((base + relocation.offset as usize) as *mut usize, address + relocation.addend as usize));
                }
            }
        }
    }
    let read_only = read_only_range(base);
    if let Some((start, size)) = read_only {
        if libc::mprotect(start, size, libc::PROT_READ | libc::PROT_WRITE) != 0 {
            return;
        }
    }
    for (slot, address) in slots {
        slot.write(address);
    }
    if let Some((start, size)) = read_only {
        libc::mprotect(start, size, libc::PROT_READ);
    }
}
