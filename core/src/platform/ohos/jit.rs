//! Whether this process may generate machine code. Phones only allow it with
//! `ohos.permission.kernel.ALLOW_WRITABLE_CODE_MEMORY`; without it V8 aborts unless `--jitless`,
//! which interprets JS and regular expressions and has no WebAssembly.

/// `$NS_JITLESS` (1 or 0) decides when set, else whether the system refuses executable memory.
pub fn jitless() -> bool {
    match std::env::var("NS_JITLESS").as_deref() {
        Ok("1") => true,
        Ok("0") => false,
        _ => !executable_memory(),
    }
}

/// Tries what V8 does: write code, then make it executable, and writable again.
fn executable_memory() -> bool {
    use libc::*;
    let size = unsafe { sysconf(_SC_PAGESIZE) } as usize;
    let allowed = |initial: i32, then: &[i32]| unsafe {
        let page = mmap(std::ptr::null_mut(), size, initial, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
        if page == MAP_FAILED {
            return false;
        }
        if initial & PROT_WRITE != 0 {
            *(page as *mut u32) = 0xd65f_03c0; // ret
        }
        let ok = then.iter().all(|p| mprotect(page, size, *p) == 0);
        munmap(page, size);
        ok
    };
    let (rw, rx) = (PROT_READ | PROT_WRITE, PROT_READ | PROT_EXEC);
    allowed(rw | PROT_EXEC, &[]) && allowed(PROT_NONE, &[rw | PROT_EXEC]) && allowed(rw, &[rx, rw])
}
