//! stdout and stderr to hilog, where an app's output is read.

use std::ffi::{c_char, c_int, c_uint, CString};
use std::io::{BufRead, BufReader};
use std::os::fd::FromRawFd;

type Print = unsafe extern "C" fn(c_int, c_int, c_uint, *const c_char, *const c_char, ...) -> c_int;

const LOG_APP: c_int = 0;
const DOMAIN: c_uint = 0x4e53;
const INFO: c_int = 4;
const ERROR: c_int = 6;
/// hilog cuts longer lines
const LINE: usize = 3000;

pub fn redirect() {
    // SAFETY: OH_LOG_Print has this signature
    let print: Print = unsafe {
        let library = libc::dlopen(c"libhilog_ndk.z.so".as_ptr(), libc::RTLD_NOW);
        if library.is_null() {
            return;
        }
        let symbol = libc::dlsym(library, c"OH_LOG_Print".as_ptr());
        if symbol.is_null() {
            return;
        }
        std::mem::transmute(symbol)
    };
    for (fd, level) in [(1, INFO), (2, ERROR)] {
        let mut ends = [0; 2];
        // SAFETY: `ends` holds two fds; the read end is owned by the thread
        let reader = unsafe {
            if libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
                return;
            }
            libc::dup2(ends[1], fd);
            libc::close(ends[1]);
            std::fs::File::from_raw_fd(ends[0])
        };
        std::thread::spawn(move || {
            for line in BufReader::new(reader).split(b'\n').map_while(Result::ok) {
                for part in chunks(&String::from_utf8_lossy(&line)) {
                    let text = CString::new(part.replace('\0', " ")).unwrap();
                    unsafe { print(LOG_APP, level, DOMAIN, c"NativeScript".as_ptr(), c"%{public}s".as_ptr(), text.as_ptr()) };
                }
            }
        });
    }
}

fn chunks(mut text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    while text.len() > LINE {
        let (part, rest) = text.split_at(text.floor_char_boundary(LINE));
        parts.push(part);
        text = rest;
    }
    parts.push(text);
    parts
}
