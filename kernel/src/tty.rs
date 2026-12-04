//! Terminal line discipline state: the termios flags programs set through ioctl, the
//! translation of keys into terminal byte sequences, and the shell's command history.

const ISIG: u32 = 0x1;
const ICANON: u32 = 0x2;
const ECHO: u32 = 0x8;
const ICRNL: u32 = 0x100;

#[derive(Clone, Copy)]
struct Termios {
    iflag: u32,
    oflag: u32,
    cflag: u32,
    lflag: u32,
    line: u8,
    cc: [u8; 19],
}

const fn default_termios() -> Termios {
    let mut cc = [0u8; 19];
    cc[0] = 3; // VINTR
    cc[1] = 0x1C; // VQUIT
    cc[2] = 0x7F; // VERASE
    cc[3] = 0x15; // VKILL
    cc[4] = 4; // VEOF
    cc[6] = 1; // VMIN
    Termios { iflag: 0x500, oflag: 0x5, cflag: 0xBF, lflag: 0x8A3B, line: 0, cc }
}

static mut TERMIOS: Termios = default_termios();

pub unsafe fn is_terminal(fd: u64) -> bool {
    match fd {
        0 if crate::pipe::stdin_is_pipe() => false,
        1 if crate::pipe::capturing() => false,
        _ => crate::fs::is_tty(fd as usize),
    }
}

/// Back to a cooked terminal; run between programs so one cannot leave the next in raw mode.
pub unsafe fn reset() {
    TERMIOS = default_termios();
    PENDING_LEN = 0;
    PENDING_POS = 0;
}

/// Writes the kernel `struct termios` (36 bytes) for TCGETS.
pub unsafe fn get(out: *mut u8) {
    let t = TERMIOS;
    core::ptr::write_unaligned(out as *mut u32, t.iflag);
    core::ptr::write_unaligned(out.add(4) as *mut u32, t.oflag);
    core::ptr::write_unaligned(out.add(8) as *mut u32, t.cflag);
    core::ptr::write_unaligned(out.add(12) as *mut u32, t.lflag);
    *out.add(16) = t.line;
    core::ptr::copy_nonoverlapping(t.cc.as_ptr(), out.add(17), 19);
}

/// Reads the kernel `struct termios` for TCSETS / TCSETSW / TCSETSF.
pub unsafe fn set(src: *const u8) {
    TERMIOS.iflag = core::ptr::read_unaligned(src as *const u32);
    TERMIOS.oflag = core::ptr::read_unaligned(src.add(4) as *const u32);
    TERMIOS.cflag = core::ptr::read_unaligned(src.add(8) as *const u32);
    TERMIOS.lflag = core::ptr::read_unaligned(src.add(12) as *const u32);
    TERMIOS.line = *src.add(16);
    core::ptr::copy_nonoverlapping(src.add(17), TERMIOS.cc.as_mut_ptr(), 19);
}

pub unsafe fn canonical() -> bool {
    TERMIOS.lflag & ICANON != 0
}

pub unsafe fn echo() -> bool {
    TERMIOS.lflag & ECHO != 0
}

pub unsafe fn isig() -> bool {
    TERMIOS.lflag & ISIG != 0
}

pub unsafe fn vmin() -> usize {
    TERMIOS.cc[6] as usize
}

pub unsafe fn vtime() -> u64 {
    TERMIOS.cc[5] as u64
}

// ---------------------------------------------------------------- key translation

static mut PENDING: [u8; 8] = [0; 8];
static mut PENDING_LEN: usize = 0;
static mut PENDING_POS: usize = 0;

/// Bytes left over from a multi-byte key sequence that did not fit the caller's buffer.
pub unsafe fn next_pending() -> Option<u8> {
    if PENDING_POS < PENDING_LEN {
        PENDING_POS += 1;
        return Some(PENDING[PENDING_POS - 1]);
    }
    PENDING_LEN = 0;
    PENDING_POS = 0;
    None
}

/// Keeps the tail of a key sequence that did not fit the caller's buffer for the next read.
pub unsafe fn stash(bytes: &[u8]) {
    for &b in bytes {
        if PENDING_LEN < PENDING.len() {
            PENDING[PENDING_LEN] = b;
            PENDING_LEN += 1;
        }
    }
    PENDING_POS = 0;
}

/// Translates one key from the keyboard into the bytes a terminal would send (raw mode).
/// Returns the number of bytes written to `out` (at most 4).
pub unsafe fn translate(key: u8, out: &mut [u8; 4]) -> usize {
    match key {
        0x81..=0x84 => {
            let letter = match key {
                0x81 => b'A',
                0x82 => b'B',
                0x83 => b'D',
                _ => b'C',
            };
            let introducer = if crate::desktop::app_cursor() { b'O' } else { b'[' };
            *out = [0x1B, introducer, letter, 0];
            3
        }
        b'\r' | b'\n' => {
            out[0] = if TERMIOS.iflag & ICRNL != 0 { b'\n' } else { b'\r' };
            1
        }
        8 | 0x7F => {
            out[0] = 0x7F;
            1
        }
        _ => {
            out[0] = key;
            1
        }
    }
}

// ---------------------------------------------------------------- shell history

const HISTORY_LINES: usize = 32;
const LINE_MAX: usize = 128;
static mut LINES: [[u8; LINE_MAX]; HISTORY_LINES] = [[0; LINE_MAX]; HISTORY_LINES];
static mut LENGTHS: [usize; HISTORY_LINES] = [0; HISTORY_LINES];
static mut STORED: usize = 0;
static mut CURSOR: usize = 0;

pub unsafe fn history_add(line: &[u8]) {
    let line = &line[..line.len().min(LINE_MAX)];
    let trimmed_len = line.iter().rposition(|b| *b != b'\n' && *b != b' ').map_or(0, |at| at + 1);
    if trimmed_len == 0 {
        CURSOR = STORED;
        return;
    }
    let last = (STORED + HISTORY_LINES - 1) % HISTORY_LINES;
    let same = STORED > 0 && LENGTHS[last] == trimmed_len && LINES[last][..trimmed_len] == line[..trimmed_len];
    if !same {
        let slot = STORED % HISTORY_LINES;
        LINES[slot][..trimmed_len].copy_from_slice(&line[..trimmed_len]);
        LENGTHS[slot] = trimmed_len;
        STORED += 1;
    }
    CURSOR = STORED;
}

fn oldest() -> usize {
    unsafe { STORED.saturating_sub(HISTORY_LINES) }
}

/// Steps back through history; None when already at the oldest line.
pub unsafe fn history_up() -> Option<&'static [u8]> {
    if CURSOR <= oldest() {
        return None;
    }
    CURSOR -= 1;
    let slot = CURSOR % HISTORY_LINES;
    Some(&LINES[slot][..LENGTHS[slot]])
}

/// Steps forward; returns an empty line once past the newest entry, None if already there.
pub unsafe fn history_down() -> Option<&'static [u8]> {
    if CURSOR >= STORED {
        return None;
    }
    CURSOR += 1;
    if CURSOR == STORED {
        return Some(&[]);
    }
    let slot = CURSOR % HISTORY_LINES;
    Some(&LINES[slot][..LENGTHS[slot]])
}

pub unsafe fn history_rewind() {
    CURSOR = STORED;
}

// ---------------------------------------------------------------- input readiness

/// True if a key, pasted text or serial byte is waiting.
pub unsafe fn input_ready() -> bool {
    crate::virtio_input::poll();
    crate::keyboard::poll_ps2();
    PENDING_POS < PENDING_LEN || crate::desktop::paste_pending() || crate::keyboard::has_byte() || crate::serial::has_byte()
}

/// Sleeps until the next interrupt, so waiting loops do not burn a CPU core.
pub unsafe fn idle() {
    crate::proc::idle_enter();
    // The flags live in memory, and the `hlt` must stay between the two writes: a compiler
    // barrier (the asm has no memory clobber) keeps the CPU accounting honest.
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
    core::arch::asm!("sti", "hlt", "cli", options(nomem, nostack));
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
    crate::proc::idle_leave();
}
