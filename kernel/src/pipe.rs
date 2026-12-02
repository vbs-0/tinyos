//! Kernel pipe used by the shell to run `left | right`.
//!
//! The shell captures the left program's stdout into this buffer (syscall 514), waits for it to
//! exit, then runs the right program, whose stdin reads drain the buffer before falling back to
//! the keyboard. One pipe, 64 KiB, no blocking: it is a staging buffer, not a scheduler primitive.

const PIPE_SIZE: usize = 64 * 1024;

static mut PIPE: [u8; PIPE_SIZE] = [0; PIPE_SIZE];
static mut LENGTH: usize = 0;
static mut POSITION: usize = 0;
static mut CAPTURE: bool = false;
static mut STDIN_MODE: bool = false;

pub fn stdin_mode(enabled: bool) {
    unsafe { STDIN_MODE = enabled }
}

pub fn stdin_is_pipe() -> bool {
    unsafe { STDIN_MODE }
}

pub fn capture(enabled: bool) {
    unsafe { CAPTURE = enabled }
}

pub fn capturing() -> bool {
    unsafe { CAPTURE }
}

pub fn reset() {
    unsafe {
        LENGTH = 0;
        POSITION = 0;
    }
}

/// Appends to the pipe; returns how many bytes were stored (may drop the tail when full).
pub unsafe fn write(bytes: &[u8]) -> usize {
    let mut written = 0usize;
    for byte in bytes {
        if LENGTH < PIPE_SIZE {
            PIPE[LENGTH] = *byte;
            LENGTH += 1;
            written += 1;
        }
    }
    written
}

pub unsafe fn available() -> usize {
    LENGTH.saturating_sub(POSITION)
}

/// Copies up to `out.len()` bytes out of the pipe and advances the read position.
pub unsafe fn read(out: &mut [u8]) -> usize {
    let count = available().min(out.len());
    out[..count].copy_from_slice(&PIPE[POSITION..POSITION + count]);
    POSITION += count;
    count
}
