//! stdout and stderr to the app, which has Tizen's log.

use std::io::{BufRead, BufReader};
use std::os::fd::FromRawFd;
use std::sync::Once;

/// (UTF-8 line, length, whether it's an error), called on a thread of its own
pub type Print = unsafe extern "C" fn(*const u8, i32, i32);

pub fn redirect(print: Print) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        for fd in [1, 2] {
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
                    unsafe { print(line.as_ptr(), line.len() as i32, (fd == 2) as i32) };
                }
            });
        }
    });
}
