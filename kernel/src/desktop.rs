//! TinyOS desktop: a small software compositor drawn straight into the framebuffer.
//!
//! Windows are rectangles in a z-ordered array; the whole scene is redrawn into a back
//! buffer when something changes and copied to the screen, and the pointer is drawn on
//! top. Apps (Terminal, Files, Software, Monitor, Tasks, Network) are plain functions that
//! draw into their window and handle clicks. Everything is driven by `tick`, which is
//! called from the shell's read loop and from every syscall, so the desktop stays alive
//! while programs run.

use core::arch::x86_64::_rdtsc;
use core::fmt::Write;

use font8x8::legacy::BASIC_LEGACY;

use crate::uefi::GopInfo;
use crate::{apk, exec, fs, gfx, memory, net, pv};

const SW: i32 = 1280;
const SH: i32 = 800;
const TITLE: i32 = 28;
const BAR: i32 = 40;
const COLS: usize = 80;
const ROWS: usize = 24;
const MAX_COLS: usize = SW as usize / 8;
const MAX_ROWS: usize = SH as usize / 16;
const TERM_PAD: i32 = 7;
const CYCLES_PER_MS: u64 = 2_000_000;

const TEXT: u32 = 0x00E6_EAF2;
const MUTED: u32 = 0x008A_94A6;
const ACCENT: u32 = 0x003B_82F6;
const GREEN: u32 = 0x004A_DE80;
const RED: u32 = 0x00E5_484D;
const PANEL: u32 = 0x0015_1B26;
const TITLE_ACTIVE: u32 = 0x0026_3A5E;
const TITLE_IDLE: u32 = 0x001F_2735;
const TERM_BG: u32 = 0x000A_0F18;

#[derive(Clone, Copy, PartialEq)]
enum App {
    Terminal,
    Files,
    Software,
    Monitor,
    Tasks,
    Network,
    Editor,
    Browser,
    Gfx,
}

const APPS: [App; 8] = [App::Terminal, App::Files, App::Editor, App::Browser, App::Software, App::Monitor, App::Tasks, App::Network];

fn app_name(app: App) -> &'static str {
    match app {
        App::Terminal => "Terminal",
        App::Files => "Files",
        App::Software => "Software",
        App::Monitor => "Monitor",
        App::Tasks => "Tasks",
        App::Network => "Network",
        App::Editor => "Editor",
        App::Browser => "Browser",
        App::Gfx => "Program",
    }
}

fn app_size(app: App) -> (i32, i32) {
    match app {
        App::Terminal => (COLS as i32 * 8 + 2 * TERM_PAD + 2, ROWS as i32 * 16 + TITLE + 2 * TERM_PAD + 1),
        App::Files => (560, 460),
        App::Software => (640, 470),
        App::Monitor => (460, 340),
        App::Tasks => (460, 280),
        App::Network => (440, 300),
        App::Editor => (720, 520),
        App::Browser => (760, 560),
        App::Gfx => {
            let (width, height) = gfx::size();
            (width as i32 + 2, height as i32 + TITLE + 1)
        }
    }
}

#[derive(Clone, Copy)]
struct Win {
    open: bool,
    min: bool,
    max: bool,
    restore: (i32, i32, i32, i32),
    app: App,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

const NO_WIN: Win = Win { open: false, min: false, max: false, restore: (0, 0, 0, 0), app: App::Terminal, x: 0, y: 0, w: 0, h: 0 };

static mut BACK: [u32; (SW * SH) as usize] = [0; (SW * SH) as usize];
static mut FB: *mut u32 = core::ptr::null_mut();
static mut STRIDE: i32 = SW;
static mut READY: bool = false;

static mut WINS: [Win; 8] = [NO_WIN; 8];
static mut Z: [u8; 8] = [0; 8];
static mut ZN: usize = 0;
static mut DRAG: Option<(usize, i32, i32)> = None;
static mut MENU: bool = false;

static mut MX: i32 = SW / 2;
static mut MY: i32 = SH / 2;
static mut BUTTONS: u8 = 0;
static mut SHOWN_X: i32 = -100;
static mut SHOWN_Y: i32 = -100;
static mut LAST_CLICK: u64 = 0;
static mut RELEASED_AT: u64 = 0;
static mut IN_POLL: bool = false;
static mut LAST_CLICK_AT: (i32, i32) = (0, 0);

static mut DIRTY: bool = true;
static mut LAST_TICK: u64 = 0;
static mut LAST_SECOND: u64 = 0;
static mut LAST_HOVER: u64 = 0;
static mut HOVER_MX: i32 = -1;
static mut HOVER_MY: i32 = -1;
static mut BLINK_PHASE: bool = false;
static mut BOOT_TSC: u64 = 0;
static mut BOOT_FRAMES: u64 = 0;
pub static mut SYSCALLS: u64 = 0;
static mut HISTORY: [u8; 60] = [0; 60];

static mut TERM: [[u8; MAX_COLS]; MAX_ROWS] = [[b' '; MAX_COLS]; MAX_ROWS];
static mut TERM_ROW: usize = 0;
static mut TERM_COL: usize = 0;

static mut FILE_DIR: [u8; 64] = [0; 64];
static mut FILE_DIR_LEN: usize = 1;
static mut FILE_SEL: i32 = -1;
static mut FILE_SCROLL: i32 = 0;

static mut SEARCH: [u8; 24] = [0; 24];
static mut SEARCH_LEN: usize = 0;
static mut STATUS: [u8; 96] = [0; 96];
static mut STATUS_LEN: usize = 0;
static mut SOFT_SCROLL: i32 = 0;
static mut NET_RESULT: [u8; 96] = [0; 96];
static mut NET_RESULT_LEN: usize = 0;

struct Line {
    data: [u8; 120],
    length: usize,
}

impl Write for Line {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        for byte in text.bytes() {
            if self.length < self.data.len() {
                self.data[self.length] = byte;
                self.length += 1;
            }
        }
        Ok(())
    }
}

fn line(args: core::fmt::Arguments) -> Line {
    let mut text = Line { data: [0; 120], length: 0 };
    let _ = text.write_fmt(args);
    text
}

unsafe fn set_status(args: core::fmt::Arguments) {
    let text = line(args);
    let n = text.length.min(96);
    (&raw mut STATUS as *mut u8).copy_from_nonoverlapping(text.data.as_ptr(), n);
    STATUS_LEN = n;
    DIRTY = true;
}

unsafe fn back() -> *mut u32 {
    (&raw mut BACK) as *mut u32
}

unsafe fn rect(x: i32, y: i32, w: i32, h: i32, color: u32) {
    let (x0, y0) = (x.max(0), y.max(0));
    let (x1, y1) = ((x + w).min(SW), (y + h).min(SH));
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let mut row = y0;
    while row < y1 {
        let base = back().add((row * SW) as usize);
        let mut col = x0;
        while col < x1 {
            *base.add(col as usize) = color;
            col += 1;
        }
        row += 1;
    }
}

unsafe fn frame(x: i32, y: i32, w: i32, h: i32, color: u32) {
    rect(x, y, w, 1, color);
    rect(x, y + h - 1, w, 1, color);
    rect(x, y, 1, h, color);
    rect(x + w - 1, y, 1, h, color);
}

unsafe fn glyph(x: i32, y: i32, ch: u8, color: u32) {
    let rows = BASIC_LEGACY[(ch & 0x7F) as usize];
    let mut r = 0;
    while r < 8 {
        let bits = rows[r as usize];
        if bits != 0 {
            let mut b = 0;
            while b < 8 {
                if (bits >> b) & 1 == 1 {
                    let (px, py) = (x + b, y + r * 2);
                    if px >= 0 && px < SW && py >= 0 && py + 1 < SH {
                        *back().add((py * SW + px) as usize) = color;
                        *back().add(((py + 1) * SW + px) as usize) = color;
                    }
                }
                b += 1;
            }
        }
        r += 1;
    }
}

unsafe fn text(x: i32, y: i32, s: &[u8], color: u32) {
    for (i, ch) in s.iter().enumerate() {
        glyph(x + i as i32 * 8, y, *ch, color);
    }
}

unsafe fn say(x: i32, y: i32, color: u32, args: core::fmt::Arguments) {
    let t = line(args);
    text(x, y, &t.data[..t.length], color);
}

unsafe fn say_right(right: i32, y: i32, color: u32, args: core::fmt::Arguments) {
    let t = line(args);
    text(right - t.length as i32 * 8, y, &t.data[..t.length], color);
}

fn inside(px: i32, py: i32, x: i32, y: i32, w: i32, h: i32) -> bool {
    px >= x && py >= y && px < x + w && py < y + h
}

unsafe fn hover(x: i32, y: i32, w: i32, h: i32) -> bool {
    inside(MX, MY, x, y, w, h)
}

unsafe fn button(x: i32, y: i32, w: i32, h: i32, label: &str, color: u32) {
    let shade = if hover(x, y, w, h) { color.wrapping_add(0x0010_1010) } else { color };
    rect(x, y, w, h, shade);
    text(x + (w - label.len() as i32 * 8) / 2, y + (h - 16) / 2, label.as_bytes(), 0x00FF_FFFF);
}

unsafe fn gradient(y0: i32, y1: i32, top: u32, bottom: u32) {
    let mut y = y0;
    while y < y1 {
        let t = (y - y0) * 255 / (y1 - y0).max(1);
        let mix = |a: u32, b: u32| (a * (255 - t as u32) + b * t as u32) / 255;
        let r = mix((top >> 16) & 0xFF, (bottom >> 16) & 0xFF);
        let g = mix((top >> 8) & 0xFF, (bottom >> 8) & 0xFF);
        let b = mix(top & 0xFF, bottom & 0xFF);
        rect(0, y, SW, 1, (r << 16) | (g << 8) | b);
        y += 1;
    }
}

fn uptime_ms() -> u64 {
    unsafe { (_rdtsc().wrapping_sub(BOOT_TSC)) / CYCLES_PER_MS }
}

pub unsafe fn init(info: GopInfo) {
    FB = info.base as *mut u32;
    STRIDE = info.stride as i32;
    BOOT_TSC = _rdtsc();
    FILE_DIR[0] = b'/';
    FILE_DIR_LEN = 1;
    BOOT_FRAMES = memory::free_frames();
    let (w, h) = app_size(App::Terminal);
    WINS[0] = Win { open: true, min: false, max: false, restore: (0, 0, 0, 0), app: App::Terminal, x: 112, y: 24, w, h };
    let (w, h) = app_size(App::Monitor);
    WINS[1] = Win { open: true, min: false, max: false, restore: (0, 0, 0, 0), app: App::Monitor, x: SW - w - 20, y: 24, w, h };
    Z[0] = 1;
    Z[1] = 0;
    ZN = 2;
    READY = true;
    tick(true);
}

// ---------------------------------------------------------------- terminal

// Cell attributes: bits 0-4 foreground (0 = default, n = palette index n-1), bits 5-9 background
// (same), bit 10 bold, bit 11 underline, bit 12 reverse.
static mut TERM_ROWS: usize = ROWS;
static mut TERM_COLS: usize = COLS;
static mut ATTR: [[u16; MAX_COLS]; MAX_ROWS] = [[0; MAX_COLS]; MAX_ROWS];
static mut CUR_ATTR: u16 = 0;
static mut SAVED_SCREEN: [[u8; MAX_COLS]; MAX_ROWS] = [[b' '; MAX_COLS]; MAX_ROWS];
static mut SAVED_ATTR: [[u16; MAX_COLS]; MAX_ROWS] = [[0; MAX_COLS]; MAX_ROWS];
static mut ALT_ACTIVE: bool = false;
static mut ALT_CURSOR: (usize, usize) = (0, 0);
static mut SAVE_CURSOR: (usize, usize) = (0, 0);
static mut SCROLL_TOP: usize = 0;
static mut SCROLL_BOT: usize = ROWS - 1;
static mut CURSOR_VISIBLE: bool = true;
static mut APP_CURSOR: bool = false;
static mut WRAP_PENDING: bool = false;
static mut GRAPHICS: bool = false;

// 0 normal, 1 after ESC, 2 inside CSI, 3 inside OSC, 4 swallow one byte (charset, ESC #).
static mut ESC_STATE: u8 = 0;
static mut PARAMS: [i32; 8] = [0; 8];
static mut PARAM_COUNT: usize = 0;
static mut PARAM: i32 = 0;
static mut PRIVATE: u8 = 0;
static mut CHARSET_SLOT: u8 = 0;

const PALETTE: [u32; 16] = [
    0x001E_222A, 0x00E0_6C75, 0x0098_C379, 0x00E5_C07B, 0x0061_AFEF, 0x00C6_78DD, 0x0056_B6C2, 0x00DC_DFE4,
    0x005C_6370, 0x00FF_7B86, 0x00B1_E18B, 0x00F2_D08E, 0x0080_C4FF, 0x00DD_92F0, 0x0078_D0DC, 0x00FF_FFFF,
];
const DEFAULT_FG: u32 = 0x00C8_E6C8;

/// True while a program asked for application cursor keys (ESC[?1h), as full-screen programs do.
pub fn app_cursor() -> bool {
    unsafe { APP_CURSOR }
}

unsafe fn blank_row(row: usize) {
    TERM[row] = [b' '; MAX_COLS];
    ATTR[row] = [0; MAX_COLS];
}

unsafe fn scroll_up(count: usize) {
    for _ in 0..count.min(SCROLL_BOT - SCROLL_TOP + 1) {
        let mut r = SCROLL_TOP + 1;
        while r <= SCROLL_BOT {
            TERM[r - 1] = TERM[r];
            ATTR[r - 1] = ATTR[r];
            r += 1;
        }
        blank_row(SCROLL_BOT);
    }
}

unsafe fn scroll_down(count: usize) {
    for _ in 0..count.min(SCROLL_BOT - SCROLL_TOP + 1) {
        let mut r = SCROLL_BOT;
        while r > SCROLL_TOP {
            TERM[r] = TERM[r - 1];
            ATTR[r] = ATTR[r - 1];
            r -= 1;
        }
        blank_row(SCROLL_TOP);
    }
}

unsafe fn line_feed() {
    if TERM_ROW == SCROLL_BOT {
        scroll_up(1);
    } else if TERM_ROW + 1 < TERM_ROWS {
        TERM_ROW += 1;
    }
}

unsafe fn reverse_index() {
    if TERM_ROW == SCROLL_TOP {
        scroll_down(1);
    } else if TERM_ROW > 0 {
        TERM_ROW -= 1;
    }
}

unsafe fn erase_cells(row: usize, from: usize, to: usize) {
    let mut c = from.min(TERM_COLS);
    while c < to.min(TERM_COLS) {
        TERM[row][c] = b' ';
        ATTR[row][c] = 0;
        c += 1;
    }
}

unsafe fn put_char(byte: u8) {
    if WRAP_PENDING {
        TERM_COL = 0;
        line_feed();
        WRAP_PENDING = false;
    }
    let shown = if GRAPHICS {
        match byte {
            b'q' => b'-',
            b'x' => b'|',
            b'l' | b'k' | b'm' | b'j' | b'n' | b't' | b'u' | b'v' | b'w' => b'+',
            b'a' => b'#',
            _ => byte,
        }
    } else {
        byte
    };
    TERM[TERM_ROW][TERM_COL] = shown;
    ATTR[TERM_ROW][TERM_COL] = CUR_ATTR;
    if TERM_COL + 1 >= TERM_COLS {
        WRAP_PENDING = true;
    } else {
        TERM_COL += 1;
    }
}

unsafe fn enter_alt_screen() {
    if ALT_ACTIVE {
        return;
    }
    SAVED_SCREEN = TERM;
    SAVED_ATTR = ATTR;
    ALT_CURSOR = (TERM_ROW, TERM_COL);
    ALT_ACTIVE = true;
    for r in 0..TERM_ROWS {
        blank_row(r);
    }
    TERM_ROW = 0;
    TERM_COL = 0;
}

unsafe fn leave_alt_screen() {
    if !ALT_ACTIVE {
        return;
    }
    TERM = SAVED_SCREEN;
    ATTR = SAVED_ATTR;
    (TERM_ROW, TERM_COL) = ALT_CURSOR;
    ALT_ACTIVE = false;
}

/// Puts the terminal back to its normal state after a program ends, so a program that
/// crashed or was killed cannot leave the shell in the alternate screen or odd colours.
pub unsafe fn term_reset_modes() {
    leave_alt_screen();
    CUR_ATTR = 0;
    SCROLL_TOP = 0;
    SCROLL_BOT = TERM_ROWS - 1;
    CURSOR_VISIBLE = true;
    APP_CURSOR = false;
    GRAPHICS = false;
    WRAP_PENDING = false;
    ESC_STATE = 0;
    if !exec::active() {
        size();
    }
    DIRTY = true;
}

unsafe fn set_mode(on: bool) {
    for i in 0..=PARAM_COUNT.min(7) {
        match (PRIVATE, PARAMS[i]) {
            (b'?', 1) => APP_CURSOR = on,
            (b'?', 25) => CURSOR_VISIBLE = on,
            (b'?', 47) | (b'?', 1047) | (b'?', 1049) => {
                if on {
                    enter_alt_screen()
                } else {
                    leave_alt_screen()
                }
            }
            _ => {}
        }
    }
}

fn nearest_16(index: i32) -> u16 {
    let index = index.clamp(0, 255);
    if index < 16 {
        return index as u16;
    }
    if index >= 232 {
        return if index < 244 { 8 } else { 7 };
    }
    let cube = index - 16;
    let (r, g, b) = (cube / 36, (cube / 6) % 6, cube % 6);
    let bright = (r + g + b) > 7;
    ((r > 2) as u16 | (((g > 2) as u16) << 1) | (((b > 2) as u16) << 2)) + if bright { 8 } else { 0 }
}

unsafe fn sgr() {
    let mut i = 0;
    let count = (PARAM_COUNT + 1).min(8);
    while i < count {
        let code = PARAMS[i];
        match code {
            0 => CUR_ATTR = 0,
            1 => CUR_ATTR |= 1 << 10,
            4 => CUR_ATTR |= 1 << 11,
            7 => CUR_ATTR |= 1 << 12,
            22 => CUR_ATTR &= !(1 << 10),
            24 => CUR_ATTR &= !(1 << 11),
            27 => CUR_ATTR &= !(1 << 12),
            30..=37 => CUR_ATTR = (CUR_ATTR & !0x1F) | (code - 29) as u16,
            39 => CUR_ATTR &= !0x1F,
            40..=47 => CUR_ATTR = (CUR_ATTR & !(0x1F << 5)) | (((code - 39) as u16) << 5),
            49 => CUR_ATTR &= !(0x1F << 5),
            90..=97 => CUR_ATTR = (CUR_ATTR & !0x1F) | (code - 81) as u16,
            100..=107 => CUR_ATTR = (CUR_ATTR & !(0x1F << 5)) | (((code - 91) as u16) << 5),
            38 | 48 => {
                let foreground = code == 38;
                let mode = if i + 1 < count { PARAMS[i + 1] } else { 0 };
                let color = if mode == 5 && i + 2 < count {
                    i += 2;
                    Some(nearest_16(PARAMS[i]) + 1)
                } else if mode == 2 {
                    i += 4;
                    None
                } else {
                    None
                };
                if let Some(color) = color {
                    if foreground {
                        CUR_ATTR = (CUR_ATTR & !0x1F) | color;
                    } else {
                        CUR_ATTR = (CUR_ATTR & !(0x1F << 5)) | (color << 5);
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
}

unsafe fn push_reply(bytes: &[u8]) {
    for &b in bytes {
        crate::keyboard::push_byte(b);
    }
}

unsafe fn push_decimal(value: usize) {
    let mut digits = [0u8; 6];
    let (mut n, mut v) = (0, value);
    loop {
        digits[n] = b'0' + (v % 10) as u8;
        n += 1;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    while n > 0 {
        n -= 1;
        crate::keyboard::push_byte(digits[n]);
    }
}

unsafe fn csi_command(final_byte: u8) {
    let first = PARAMS[0].max(1) as usize;
    let second = PARAMS[1].max(1) as usize;
    let (rows, cols) = (TERM_ROWS, TERM_COLS);
    WRAP_PENDING = false;
    match final_byte {
        b'H' | b'f' => {
            TERM_ROW = (first - 1).min(rows - 1);
            TERM_COL = (second - 1).min(cols - 1);
        }
        b'A' => TERM_ROW = TERM_ROW.saturating_sub(first).max(if TERM_ROW >= SCROLL_TOP { SCROLL_TOP } else { 0 }),
        b'B' => TERM_ROW = (TERM_ROW + first).min(if TERM_ROW <= SCROLL_BOT { SCROLL_BOT } else { rows - 1 }),
        b'C' => TERM_COL = (TERM_COL + first).min(cols - 1),
        b'D' => TERM_COL = TERM_COL.saturating_sub(first),
        b'E' => {
            TERM_ROW = (TERM_ROW + first).min(rows - 1);
            TERM_COL = 0;
        }
        b'F' => {
            TERM_ROW = TERM_ROW.saturating_sub(first);
            TERM_COL = 0;
        }
        b'G' | b'`' => TERM_COL = (first - 1).min(cols - 1),
        b'd' => TERM_ROW = (first - 1).min(rows - 1),
        b'J' => match PARAMS[0] {
            0 => {
                erase_cells(TERM_ROW, TERM_COL, cols);
                for r in TERM_ROW + 1..rows {
                    blank_row(r);
                }
            }
            1 => {
                for r in 0..TERM_ROW {
                    blank_row(r);
                }
                erase_cells(TERM_ROW, 0, TERM_COL + 1);
            }
            _ => {
                for r in 0..rows {
                    blank_row(r);
                }
            }
        },
        b'K' => match PARAMS[0] {
            0 => erase_cells(TERM_ROW, TERM_COL, cols),
            1 => erase_cells(TERM_ROW, 0, TERM_COL + 1),
            _ => erase_cells(TERM_ROW, 0, cols),
        },
        b'L' => {
            if TERM_ROW >= SCROLL_TOP && TERM_ROW <= SCROLL_BOT {
                let saved_top = SCROLL_TOP;
                SCROLL_TOP = TERM_ROW;
                scroll_down(first);
                SCROLL_TOP = saved_top;
            }
        }
        b'M' => {
            if TERM_ROW >= SCROLL_TOP && TERM_ROW <= SCROLL_BOT {
                let saved_top = SCROLL_TOP;
                SCROLL_TOP = TERM_ROW;
                scroll_up(first);
                SCROLL_TOP = saved_top;
            }
        }
        b'@' => {
            let n = first.min(cols - TERM_COL);
            for c in (TERM_COL + n..cols).rev() {
                TERM[TERM_ROW][c] = TERM[TERM_ROW][c - n];
                ATTR[TERM_ROW][c] = ATTR[TERM_ROW][c - n];
            }
            erase_cells(TERM_ROW, TERM_COL, TERM_COL + n);
        }
        b'P' => {
            let n = first.min(cols - TERM_COL);
            let mut c = TERM_COL;
            while c + n < cols {
                TERM[TERM_ROW][c] = TERM[TERM_ROW][c + n];
                ATTR[TERM_ROW][c] = ATTR[TERM_ROW][c + n];
                c += 1;
            }
            erase_cells(TERM_ROW, cols - n, cols);
        }
        b'X' => erase_cells(TERM_ROW, TERM_COL, TERM_COL + first),
        b'S' => scroll_up(first),
        b'T' => scroll_down(first),
        b'r' => {
            let top = (PARAMS[0].max(1) as usize - 1).min(rows - 1);
            let bottom = if PARAMS[1] <= 0 { rows - 1 } else { (PARAMS[1] as usize - 1).min(rows - 1) };
            if top < bottom {
                SCROLL_TOP = top;
                SCROLL_BOT = bottom;
            }
            TERM_ROW = 0;
            TERM_COL = 0;
        }
        b's' => SAVE_CURSOR = (TERM_ROW, TERM_COL),
        b'u' => (TERM_ROW, TERM_COL) = SAVE_CURSOR,
        b'm' => sgr(),
        b'h' => set_mode(true),
        b'l' => set_mode(false),
        b'n' => {
            if PARAMS[0] == 6 && PRIVATE == 0 {
                // Cursor position report: answer as a terminal would.
                push_reply(b"\x1b[");
                push_decimal(TERM_ROW + 1);
                push_reply(b";");
                push_decimal(TERM_COL + 1);
                push_reply(b"R");
            }
        }
        _ => {}
    }
    DIRTY = true;
}

pub unsafe fn term_write(bytes: &[u8]) {
    if !READY {
        return;
    }
    for &byte in bytes {
        match ESC_STATE {
            1 => {
                ESC_STATE = 0;
                match byte {
                    b'[' => {
                        ESC_STATE = 2;
                        PARAM_COUNT = 0;
                        PARAM = 0;
                        PARAMS = [0; 8];
                        PRIVATE = 0;
                    }
                    b']' => ESC_STATE = 3,
                    b'(' | b')' | b'*' | b'+' | b'#' | b' ' => {
                        CHARSET_SLOT = byte;
                        ESC_STATE = 4;
                    }
                    b'7' => SAVE_CURSOR = (TERM_ROW, TERM_COL),
                    b'8' => (TERM_ROW, TERM_COL) = SAVE_CURSOR,
                    b'M' => reverse_index(),
                    b'D' => line_feed(),
                    b'E' => {
                        TERM_COL = 0;
                        line_feed();
                    }
                    b'c' => {
                        term_reset_modes();
                        for r in 0..TERM_ROWS {
                            blank_row(r);
                        }
                        TERM_ROW = 0;
                        TERM_COL = 0;
                    }
                    _ => {}
                }
                DIRTY = true;
                continue;
            }
            2 => {
                match byte {
                    b'0'..=b'9' => PARAM = (PARAM * 10 + (byte - b'0') as i32).min(100_000),
                    b';' | b':' => {
                        if PARAM_COUNT < 7 {
                            PARAMS[PARAM_COUNT] = PARAM;
                            PARAM_COUNT += 1;
                        }
                        PARAM = 0;
                    }
                    b'?' | b'>' | b'=' | b'<' => PRIVATE = byte,
                    0x20..=0x2F => {}
                    0x40..=0x7E => {
                        if PARAM_COUNT < 8 {
                            PARAMS[PARAM_COUNT] = PARAM;
                        }
                        csi_command(byte);
                        ESC_STATE = 0;
                    }
                    0x1B => ESC_STATE = 1,
                    _ => {}
                }
                continue;
            }
            3 => {
                if byte == 7 {
                    ESC_STATE = 0;
                } else if byte == 0x1B {
                    ESC_STATE = 1;
                }
                continue;
            }
            4 => {
                if CHARSET_SLOT == b'(' {
                    GRAPHICS = byte == b'0';
                }
                ESC_STATE = 0;
                continue;
            }
            _ => {}
        }
        match byte {
            0x1B => ESC_STATE = 1,
            b'\n' | 0x0B | 0x0C => {
                TERM_COL = 0;
                WRAP_PENDING = false;
                line_feed();
            }
            b'\r' => {
                TERM_COL = 0;
                WRAP_PENDING = false;
            }
            8 => {
                WRAP_PENDING = false;
                TERM_COL = TERM_COL.saturating_sub(1);
            }
            b'\t' => {
                TERM_COL = (((TERM_COL / 8) + 1) * 8).min(TERM_COLS - 1);
                WRAP_PENDING = false;
            }
            0x0E | 0x0F => GRAPHICS = byte == 0x0E,
            32..=126 => put_char(byte),
            0xC0..=0xFF => put_char(b'?'),
            _ => {}
        }
    }
    DIRTY = true;
}

fn terminal_capacity(width: i32, height: i32) -> (usize, usize) {
    let rows = ((height - 2 * TERM_PAD) / 16).clamp(1, MAX_ROWS as i32) as usize;
    let cols = ((width - 2 * TERM_PAD) / 8).clamp(1, MAX_COLS as i32) as usize;
    (rows, cols)
}

fn resize_screen(
    screen: &mut [[u8; MAX_COLS]; MAX_ROWS],
    attrs: &mut [[u16; MAX_COLS]; MAX_ROWS],
    cursor: (usize, usize),
    old_rows: usize,
    rows: usize,
    cols: usize,
) -> (usize, usize) {
    // When shrinking vertically, keep the cursor and the lines immediately above it.
    let drop = cursor.0.saturating_sub(rows - 1);
    let keep = (old_rows - drop).min(rows);
    screen.copy_within(drop..drop + keep, 0);
    attrs.copy_within(drop..drop + keep, 0);
    for r in 0..keep {
        screen[r][cols..].fill(b' ');
        attrs[r][cols..].fill(0);
    }
    screen[keep..].fill([b' '; MAX_COLS]);
    attrs[keep..].fill([0; MAX_COLS]);
    (cursor.0 - drop, cursor.1.min(cols - 1))
}

/// Synchronizes the grid with its window when the shell is idle or an app asks for its size.
pub unsafe fn size() -> (u16, u16) {
    if let Some(index) = find_open(App::Terminal) {
        let (_, _, width, height) = content(&WINS[index]);
        let (rows, cols) = terminal_capacity(width, height);
        if (rows, cols) != (TERM_ROWS, TERM_COLS) {
            let old_rows = TERM_ROWS;
            (TERM_ROW, TERM_COL) = resize_screen(
                &mut *(&raw mut TERM), &mut *(&raw mut ATTR), (TERM_ROW, TERM_COL), old_rows, rows, cols,
            );
            if ALT_ACTIVE {
                ALT_CURSOR = resize_screen(
                    &mut *(&raw mut SAVED_SCREEN), &mut *(&raw mut SAVED_ATTR), ALT_CURSOR, old_rows, rows, cols,
                );
            }
            SAVE_CURSOR = (SAVE_CURSOR.0.min(rows - 1), SAVE_CURSOR.1.min(cols - 1));
            (TERM_ROWS, TERM_COLS) = (rows, cols);
            SCROLL_TOP = 0;
            SCROLL_BOT = rows - 1;
            WRAP_PENDING = false;
            DIRTY = true;
        }
    }
    (TERM_ROWS as u16, TERM_COLS as u16)
}

unsafe fn resolve_colors(attr: u16) -> (u32, u32) {
    let fg_index = (attr & 0x1F) as usize;
    let bg_index = ((attr >> 5) & 0x1F) as usize;
    let bold = attr & (1 << 10) != 0;
    let mut fg = if fg_index == 0 {
        if bold { 0x00F2_FFF2 } else { DEFAULT_FG }
    } else {
        let idx = fg_index - 1;
        PALETTE[if bold && idx < 8 { idx + 8 } else { idx }]
    };
    let mut bg = if bg_index == 0 { TERM_BG } else { PALETTE[bg_index - 1] };
    if attr & (1 << 12) != 0 {
        core::mem::swap(&mut fg, &mut bg);
        if fg_index == 0 && bg_index == 0 {
            fg = TERM_BG;
            bg = DEFAULT_FG;
        }
    }
    (fg, bg)
}

unsafe fn draw_terminal(cx: i32, cy: i32, cw: i32, ch: i32, focused: bool) {
    rect(cx, cy, cw, ch, TERM_BG);
    let (rows, cols) = terminal_capacity(cw, ch);
    let (rows, cols) = (rows.min(TERM_ROWS), cols.min(TERM_COLS));
    let mut r = 0;
    while r < rows {
        let y = cy + TERM_PAD + r as i32 * 16;
        let mut c = 0;
        while c < cols {
            let byte = TERM[r][c];
            let attr = ATTR[r][c];
            if byte == b' ' && attr == 0 {
                c += 1;
                continue;
            }
            let x = cx + TERM_PAD + c as i32 * 8;
            let (fg, bg) = resolve_colors(attr);
            if bg != TERM_BG {
                rect(x, y, 8, 16, bg);
            }
            if byte != b' ' {
                glyph(x, y, byte, fg);
            }
            if attr & (1 << 11) != 0 {
                rect(x, y + 14, 8, 1, fg);
            }
            c += 1;
        }
        r += 1;
    }
    if focused && CURSOR_VISIBLE && TERM_ROW < rows && TERM_COL < cols && (uptime_ms() / 500) % 2 == 0 {
        rect(cx + TERM_PAD + TERM_COL as i32 * 8, cy + TERM_PAD + TERM_ROW as i32 * 16 + 12, 8, 3, GREEN);
    }
}

// ---------------------------------------------------------------- files

struct Row {
    name: [u8; 28],
    len: usize,
    dir: bool,
    size: u64,
}

const NO_ROW: Row = Row { name: [0; 28], len: 0, dir: false, size: 0 };
static mut ROWS_LIST: [Row; 48] = [NO_ROW; 48];
static mut ROW_COUNT: usize = 0;

unsafe fn file_dir() -> &'static str {
    core::str::from_utf8_unchecked(core::slice::from_raw_parts((&raw const FILE_DIR) as *const u8, FILE_DIR_LEN))
}

unsafe fn join(name: &[u8], out: &mut [u8; 96]) -> usize {
    let dir = file_dir().as_bytes();
    out[..dir.len()].copy_from_slice(dir);
    let mut n = dir.len();
    if n > 1 {
        out[n] = b'/';
        n += 1;
    }
    out[n..n + name.len()].copy_from_slice(name);
    n + name.len()
}

unsafe fn files_collect() {
    ROW_COUNT = 0;
    let rows = &raw mut ROWS_LIST as *mut Row;
    if FILE_DIR_LEN > 1 {
        let row = &mut *rows;
        row.name[..2].copy_from_slice(b"..");
        row.len = 2;
        row.dir = true;
        row.size = 0;
        ROW_COUNT = 1;
    }
    let dir = file_dir();
    fs::list_dir(dir, |name, is_dir| {
        if ROW_COUNT < 48 {
            let row = &mut *rows.add(ROW_COUNT);
            let n = name.len().min(28);
            row.name[..n].copy_from_slice(&name.as_bytes()[..n]);
            row.len = n;
            row.dir = is_dir;
            let mut path = [0u8; 96];
            let len = join(&name.as_bytes()[..n], &mut path);
            row.size = core::str::from_utf8(&path[..len]).ok().and_then(|p| fs::stat_path(p)).map_or(0, |s| s.1);
            ROW_COUNT += 1;
        }
    });
}

const FILE_LIST_Y: i32 = 34;
const FILE_ROW: i32 = 24;
const FILE_PREVIEW: i32 = 130;

unsafe fn draw_files(cx: i32, cy: i32, cw: i32, ch: i32) {
    rect(cx, cy, cw, ch, PANEL);
    files_collect();
    rect(cx, cy, cw, 28, 0x001B_2332);
    say(cx + 12, cy + 6, ACCENT, format_args!("{}", file_dir()));
    let visible = ((ch - FILE_LIST_Y - FILE_PREVIEW) / FILE_ROW).max(1);
    let mut i = FILE_SCROLL;
    let mut y = cy + FILE_LIST_Y;
    while i < ROW_COUNT as i32 && i < FILE_SCROLL + visible {
        let row = &(*(&raw const ROWS_LIST))[i as usize];
        if i == FILE_SEL {
            rect(cx + 4, y, cw - 8, FILE_ROW - 2, 0x0025_406B);
        } else if hover(cx + 4, y, cw - 8, FILE_ROW - 2) {
            rect(cx + 4, y, cw - 8, FILE_ROW - 2, 0x001C_2940);
        }
        if row.dir {
            rect(cx + 14, y + 6, 18, 12, 0x00F2_B84B);
            rect(cx + 14, y + 4, 8, 3, 0x00F2_B84B);
        } else {
            rect(cx + 17, y + 3, 13, 17, 0x00C9_D3E6);
            rect(cx + 20, y + 8, 7, 1, 0x0066_7085);
            rect(cx + 20, y + 12, 7, 1, 0x0066_7085);
        }
        text(cx + 42, y + 3, &row.name[..row.len], TEXT);
        if !row.dir {
            if row.size >= 1_048_576 {
                say_right(cx + cw - 14, y + 3, MUTED, format_args!("{}.{} MB", row.size / 1_048_576, row.size * 10 / 1_048_576 % 10));
            } else if row.size >= 1024 {
                say_right(cx + cw - 14, y + 3, MUTED, format_args!("{} KB", row.size / 1024));
            } else {
                say_right(cx + cw - 14, y + 3, MUTED, format_args!("{} B", row.size));
            }
        }
        y += FILE_ROW;
        i += 1;
    }
    let py = cy + ch - FILE_PREVIEW;
    rect(cx, py, cw, 1, 0x0030_3A4D);
    if FILE_SEL >= 0 && (FILE_SEL as usize) < ROW_COUNT {
        let row = &(*(&raw const ROWS_LIST))[FILE_SEL as usize];
        if !row.dir {
            let mut path = [0u8; 96];
            let len = join(&row.name[..row.len], &mut path);
            if let Some(data) = core::str::from_utf8(&path[..len]).ok().and_then(|p| fs::file_data(p)) {
                let sample = &data[..data.len().min(300)];
                if sample.iter().all(|b| *b == b'\n' || *b == b'\t' || (32..127).contains(b)) {
                    let mut r = 0;
                    for part in sample.split(|b| *b == b'\n').take(6) {
                        text(cx + 12, py + 8 + r * 16, &part[..part.len().min(((cw - 24) / 8) as usize)], MUTED);
                        r += 1;
                    }
                } else {
                    say(cx + 12, py + 8, MUTED, format_args!("Binary file, {} bytes", data.len()));
                }
            }
        }
    } else {
        say(cx + 12, py + 8, MUTED, format_args!("Double-click a folder to open it."));
    }
}

unsafe fn click_files(cx: i32, cy: i32, cw: i32, ch: i32, double: bool) {
    files_collect();
    let visible = ((ch - FILE_LIST_Y - FILE_PREVIEW) / FILE_ROW).max(1);
    if MY < cy + FILE_LIST_Y || MY >= cy + FILE_LIST_Y + visible * FILE_ROW || MX < cx + 4 || MX >= cx + cw - 4 {
        return;
    }
    let index = FILE_SCROLL + (MY - cy - FILE_LIST_Y) / FILE_ROW;
    if index as usize >= ROW_COUNT {
        return;
    }
    FILE_SEL = index;
    if double {
        let row = &(*(&raw const ROWS_LIST))[index as usize];
        if row.dir {
            if &row.name[..row.len] == b".." {
                let dir = file_dir().as_bytes();
                let cut = dir.iter().rposition(|b| *b == b'/').unwrap_or(0).max(1);
                FILE_DIR_LEN = cut;
            } else {
                let mut path = [0u8; 96];
                let len = join(&row.name[..row.len], &mut path);
                if len < 64 {
                    (&raw mut FILE_DIR as *mut u8).copy_from_nonoverlapping(path.as_ptr(), len);
                    FILE_DIR_LEN = len;
                }
            }
            FILE_SEL = -1;
            FILE_SCROLL = 0;
        } else {
            let mut path = [0u8; 96];
            let len = join(&row.name[..row.len], &mut path);
            if let Ok(path) = core::str::from_utf8(&path[..len]) {
                open_editor(path);
            }
        }
    }
}

// ---------------------------------------------------------------- editor

static mut EDIT_PATH: [u8; 64] = [0; 64];
static mut EDIT_PATH_LEN: usize = 0;
static mut EDIT_BUF: [u8; 8192] = [0; 8192];
static mut EDIT_LEN: usize = 0;
static mut EDIT_CURSOR: usize = 0;
static mut EDIT_DIRTY: bool = false;
static mut EDIT_STATUS: [u8; 48] = [0; 48];
static mut EDIT_STATUS_LEN: usize = 0;
static mut SEL_ACTIVE: bool = false;
static mut SEL_ANCHOR: usize = 0;
static mut CLIPBOARD: [u8; 8192] = [0; 8192];
static mut CLIP_LEN: usize = 0;

unsafe fn sel_range() -> Option<(usize, usize)> {
    if SEL_ACTIVE && SEL_ANCHOR != EDIT_CURSOR {
        Some((SEL_ANCHOR.min(EDIT_CURSOR), SEL_ANCHOR.max(EDIT_CURSOR)))
    } else {
        None
    }
}

/// Copies the guest clipboard onto the Windows clipboard when running under the emulator.
unsafe fn clip_push_host() {
    if crate::pv::present() && CLIP_LEN > 0 {
        crate::pv::call(crate::pv::OP_CLIP_WRITE, (&raw const CLIPBOARD) as u64, CLIP_LEN as u64, 0, 0);
    }
}

/// Pulls the Windows clipboard into the guest clipboard when running under the emulator.
/// CRLF is normalized to LF so pasted text lines up with the editor's newlines.
unsafe fn clip_pull_host() {
    if crate::pv::present() {
        let n = crate::pv::call(crate::pv::OP_CLIP_READ, (&raw mut CLIPBOARD) as u64, CLIPBOARD.len() as u64, 0, 0);
        if n > 0 {
            CLIP_LEN = (n as usize).min(CLIPBOARD.len());
            // strip \r in place
            let buf = &raw mut CLIPBOARD as *mut u8;
            let (mut read, mut write) = (0usize, 0usize);
            while read < CLIP_LEN {
                let byte = buf.add(read).read();
                read += 1;
                if byte != b'\r' {
                    buf.add(write).write(byte);
                    write += 1;
                }
            }
            CLIP_LEN = write;
        }
    }
}

unsafe fn editor_delete_range(lo: usize, hi: usize) {
    let buf = &raw mut EDIT_BUF as *mut u8;
    buf.add(lo).copy_from((&raw const EDIT_BUF as *const u8).add(hi), EDIT_LEN - hi);
    EDIT_LEN -= hi - lo;
    EDIT_CURSOR = lo;
    SEL_ACTIVE = false;
    EDIT_DIRTY = true;
}

unsafe fn editor_copy(cut: bool) {
    let Some((lo, hi)) = sel_range() else {
        editor_status(format_args!("Nothing selected"));
        return;
    };
    let n = (hi - lo).min(CLIPBOARD.len());
    (&raw mut CLIPBOARD as *mut u8).copy_from_nonoverlapping((&raw const EDIT_BUF as *const u8).add(lo), n);
    CLIP_LEN = n;
    clip_push_host();
    if cut {
        editor_delete_range(lo, hi);
        editor_status(format_args!("Cut {} bytes", n));
    } else {
        editor_status(format_args!("Copied {} bytes", n));
    }
}

unsafe fn editor_paste() {
    clip_pull_host();
    if CLIP_LEN == 0 {
        editor_status(format_args!("Clipboard empty"));
        return;
    }
    if let Some((lo, hi)) = sel_range() {
        editor_delete_range(lo, hi);
    }
    let room = EDIT_BUF.len() - EDIT_LEN;
    let n = CLIP_LEN.min(room);
    if n == 0 {
        editor_status(format_args!("Buffer full"));
        return;
    }
    let buf = &raw mut EDIT_BUF as *mut u8;
    buf.add(EDIT_CURSOR + n).copy_from((&raw const EDIT_BUF as *const u8).add(EDIT_CURSOR), EDIT_LEN - EDIT_CURSOR);
    buf.add(EDIT_CURSOR).copy_from_nonoverlapping((&raw const CLIPBOARD) as *const u8, n);
    EDIT_LEN += n;
    EDIT_CURSOR += n;
    EDIT_DIRTY = true;
    editor_status(format_args!("Pasted {} bytes", n));
}

unsafe fn editor_path() -> &'static str {
    core::str::from_utf8_unchecked(core::slice::from_raw_parts((&raw const EDIT_PATH) as *const u8, EDIT_PATH_LEN))
}

unsafe fn editor_status(args: core::fmt::Arguments) {
    let text = line(args);
    let n = text.length.min(48);
    (&raw mut EDIT_STATUS as *mut u8).copy_from_nonoverlapping(text.data.as_ptr(), n);
    EDIT_STATUS_LEN = n;
}

pub unsafe fn open_editor(path: &str) {
    let n = path.len().min(63);
    (&raw mut EDIT_PATH as *mut u8).copy_from_nonoverlapping(path.as_ptr(), n);
    EDIT_PATH_LEN = n;
    EDIT_LEN = 0;
    if let Some(data) = fs::file_data(path) {
        EDIT_LEN = data.len().min(EDIT_BUF.len());
        (&raw mut EDIT_BUF as *mut u8).copy_from_nonoverlapping(data.as_ptr(), EDIT_LEN);
    }
    EDIT_CURSOR = EDIT_LEN;
    EDIT_DIRTY = false;
    editor_status(format_args!("{} bytes", EDIT_LEN));
    open_app(App::Editor);
}

unsafe fn editor_save() {
    let path = editor_path();
    let data = core::slice::from_raw_parts((&raw const EDIT_BUF) as *const u8, EDIT_LEN);
    match fs::write_file(path, data) {
        0 => {
            EDIT_DIRTY = false;
            editor_status(format_args!("Saved {} bytes", EDIT_LEN));
        }
        code => editor_status(format_args!("Save failed ({})", code)),
    }
    DIRTY = true;
}

unsafe fn draw_editor(cx: i32, cy: i32, cw: i32, ch: i32, focused: bool) {
    rect(cx, cy, cw, ch, 0x000D_121B);
    let cols = ((cw - 16) / 8).max(8) as usize;
    let rows = ((ch - 56) / 16).max(1) as usize;
    say(cx + 8, cy + 6, TEXT, format_args!("{}{}", editor_path(), if EDIT_DIRTY { " *" } else { "" }));
    let status = core::slice::from_raw_parts((&raw const EDIT_STATUS) as *const u8, EDIT_STATUS_LEN);
    say_right(cx + cw - 8, cy + 6, GREEN, format_args!("{}", core::str::from_utf8_unchecked(status)));

    let buffer = core::slice::from_raw_parts((&raw const EDIT_BUF) as *const u8, EDIT_LEN);
    let selection = sel_range();
    let mut row = 0usize;
    let mut col = 0usize;
    let mut cursor_row = 0usize;
    let mut cursor_col = 0usize;
    let mut i = 0usize;
    while i <= buffer.len() {
        if i == EDIT_CURSOR {
            cursor_row = row;
            cursor_col = col;
        }
        if i == buffer.len() {
            break;
        }
        let byte = buffer[i];
        if byte == b'\n' {
            row += 1;
            col = 0;
        } else {
            if col >= cols {
                row += 1;
                col = 0;
            }
            if row < rows {
                if let Some((lo, hi)) = selection {
                    if i >= lo && i < hi {
                        rect(cx + 8 + col as i32 * 8, cy + 28 + row as i32 * 16, 8, 16, 0x0026_4A7A);
                    }
                }
                if byte >= 32 && byte < 127 {
                    glyph(cx + 8 + col as i32 * 8, cy + 28 + row as i32 * 16, byte, TEXT);
                }
            }
            col += 1;
        }
        i += 1;
    }
    if focused && (uptime_ms() / 500) % 2 == 0 && cursor_row < rows {
        rect(cx + 8 + cursor_col as i32 * 8, cy + 28 + cursor_row as i32 * 16 + 14, 8, 2, GREEN);
    }
    rect(cx, cy + ch - 22, cw, 1, 0x0030_3A4D);
    say(cx + 8, cy + ch - 18, MUTED, format_args!("Ctrl+S save  Ctrl+Q close  Ctrl+A/C/X/V select/copy/cut/paste  {} chars", EDIT_LEN));
}

unsafe fn key_editor(byte: u8) {
    match byte {
        0x13 => editor_save(), // Ctrl+S
        0x11 => {
            // Ctrl+Q
            if let Some(index) = find_open(App::Editor) {
                close_win(index);
            }
        }
        0x01 => {
            // Ctrl+A: select all
            SEL_ANCHOR = 0;
            EDIT_CURSOR = EDIT_LEN;
            SEL_ACTIVE = true;
            editor_status(format_args!("Selected {} bytes", EDIT_LEN));
        }
        0x03 => editor_copy(false), // Ctrl+C
        0x18 => editor_copy(true),  // Ctrl+X
        0x16 => editor_paste(),     // Ctrl+V
        8 | 0x7F => {
            if let Some((lo, hi)) = sel_range() {
                editor_delete_range(lo, hi);
            } else if EDIT_CURSOR > 0 {
                let at = EDIT_CURSOR - 1;
                (&raw mut EDIT_BUF as *mut u8).add(at).copy_from((&raw const EDIT_BUF as *const u8).add(at + 1), EDIT_LEN - at - 1);
                EDIT_LEN -= 1;
                EDIT_CURSOR -= 1;
                EDIT_DIRTY = true;
            }
        }
        b'\n' | b'\r' => editor_insert(b'\n'),
        0x81 | 0x83 => {
            SEL_ACTIVE = false;
            EDIT_CURSOR = EDIT_CURSOR.saturating_sub(1);
        }
        0x82 | 0x84 => {
            SEL_ACTIVE = false;
            EDIT_CURSOR = (EDIT_CURSOR + 1).min(EDIT_LEN);
        }
        32..=126 => editor_insert(byte),
        _ => return,
    }
    DIRTY = true;
}

unsafe fn editor_insert(byte: u8) {
    if let Some((lo, hi)) = sel_range() {
        editor_delete_range(lo, hi);
    }
    if EDIT_LEN >= EDIT_BUF.len() {
        editor_status(format_args!("Buffer full"));
        return;
    }
    (&raw mut EDIT_BUF as *mut u8).add(EDIT_CURSOR + 1).copy_from((&raw const EDIT_BUF as *const u8).add(EDIT_CURSOR), EDIT_LEN - EDIT_CURSOR);
    (&raw mut EDIT_BUF as *mut u8).add(EDIT_CURSOR).write(byte);
    EDIT_LEN += 1;
    EDIT_CURSOR += 1;
    EDIT_DIRTY = true;
}
// ---------------------------------------------------------------- browser

fn ci_starts(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.len() >= needle.len() && haystack[..needle.len()].eq_ignore_ascii_case(needle)
}

fn find_ci(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if haystack.len() < needle.len() {
        return None;
    }
    (0..=haystack.len() - needle.len()).find(|&i| haystack[i..i + needle.len()].eq_ignore_ascii_case(needle))
}

/// Extracts the href out of an `<a ...>` tag body into LINKS[slot]. Returns the length on
/// success. javascript: and bare fragment links are skipped - they do not navigate.
unsafe fn extract_href(tag: &[u8], slot: usize) -> Option<usize> {
    let mut at = 0usize;
    while at + 4 < tag.len() {
        if tag[at..at + 4].eq_ignore_ascii_case(b"href") {
            at += 4;
            while at < tag.len() && matches!(tag[at], b' ' | b'=' | b'\t' | b'\n' | b'\r') {
                at += 1;
            }
            if at >= tag.len() {
                return None;
            }
            let quote = tag[at];
            let (start, end) = if quote == b'"' || quote == b'\'' {
                let start = at + 1;
                let end = tag[start..].iter().position(|b| *b == quote).map(|p| start + p).unwrap_or(tag.len());
                (start, end)
            } else {
                let start = at;
                let end = tag[start..].iter().position(|b| *b == b' ' || *b == b'\t').map(|p| start + p).unwrap_or(tag.len());
                (start, end)
            };
            let value = &tag[start..end.min(tag.len())];
            if value.is_empty() || ci_starts(value, b"javascript:") || value[0] == b'#' {
                return None;
            }
            let n = value.len().min(95);
            (&raw mut LINKS as *mut u8).add(slot * 96).copy_from_nonoverlapping(value.as_ptr(), n);
            LINK_LENGTHS[slot] = n;
            return Some(n);
        }
        at += 1;
    }
    None
}

const PAGE_SIZE: usize = 65536;
static mut PAGE: [u8; PAGE_SIZE] = [0; PAGE_SIZE];
static mut PAGE_LEN: usize = 0;
static mut URL: [u8; 96] = [0; 96];
static mut URL_LEN: usize = 0;
static mut BROWSE_STATUS: [u8; 72] = [0; 72];
static mut BROWSE_STATUS_LEN: usize = 0;
static mut BROWSE_SCROLL: usize = 0;
static mut BROWSE_LINES: usize = 0;
static mut LINKS: [[u8; 96]; 16] = [[0; 96]; 16];
static mut LINK_LENGTHS: [usize; 16] = [0; 16];
static mut LINK_COUNT: usize = 0;
static mut LINK_SELECTED: usize = 0;
static mut URL_FRESH: bool = true;
static mut PAGE_HISTORY: [[u8; 96]; 8] = [[0; 96]; 8];
static mut PAGE_HISTORY_LENGTHS: [usize; 8] = [0; 8];
static mut PAGE_HISTORY_COUNT: usize = 0;
static mut CURRENT_LINK: usize = 16;

/// Screen-cell to link-index map, rebuilt every frame as the page renders. A cell holds
/// link index + 1, or zero for non-link text. Clicks look up their cell here.
const GRID_COLS: usize = 160;
const GRID_ROWS: usize = 48;
static mut LINK_GRID: [u8; GRID_COLS * GRID_ROWS] = [0; GRID_COLS * GRID_ROWS];

unsafe fn browse_status(args: core::fmt::Arguments) {
    let text = line(args);
    let n = text.length.min(72);
    (&raw mut BROWSE_STATUS as *mut u8).copy_from_nonoverlapping(text.data.as_ptr(), n);
    BROWSE_STATUS_LEN = n;
}

static mut LOAD_PENDING: bool = false;

/// Queues a page load. Fetching blocks the whole system while the page downloads, so it runs
/// after the next frame is drawn: the window and a "Loading" status appear immediately.
unsafe fn browser_load() {
    if web_active() {
        web_navigate_input();
        return;
    }
    LOAD_PENDING = true;
    browse_status(format_args!("Loading..."));
    DIRTY = true;
}

unsafe fn browser_fetch() {
    if URL_LEN > 0 && PAGE_HISTORY_COUNT < 8 {
        let slot = PAGE_HISTORY_COUNT;
        core::ptr::copy_nonoverlapping((&raw const URL) as *const u8, (&raw mut PAGE_HISTORY as *mut u8).add(slot * 96), URL_LEN);
        PAGE_HISTORY_LENGTHS[slot] = URL_LEN;
        PAGE_HISTORY_COUNT += 1;
    }
    let url_bytes = core::slice::from_raw_parts((&raw const URL) as *const u8, URL_LEN);
    let url = match core::str::from_utf8(url_bytes) {
        Ok(url) => url,
        Err(_) => {
            browse_status(format_args!("Invalid URL"));
            return;
        }
    };
    let secure = ci_starts(url_bytes, b"https://");
    let url = if secure { &url[8..] } else if ci_starts(url_bytes, b"http://") { &url[7..] } else { url };
    let url = url.split('#').next().unwrap_or("");
    let mut query_path = [0u8; 96];
    let (host, path) = match url.find(['/', '?']) {
        Some(at) if url.as_bytes()[at] == b'?' => {
            let query = &url.as_bytes()[at..];
            query_path[0] = b'/';
            query_path[1..1 + query.len()].copy_from_slice(query);
            (&url[..at], core::str::from_utf8_unchecked(&query_path[..1 + query.len()]))
        }
        Some(at) => (&url[..at], &url[at..]),
        None => (url, "/"),
    };
    if host.is_empty() {
        PAGE_LEN = 0;
        LINK_COUNT = 0;
        browse_status(format_args!("Invalid URL"));
        URL_FRESH = true;
        DIRTY = true;
        return;
    }
    let page = core::slice::from_raw_parts_mut((&raw mut PAGE) as *mut u8, PAGE_SIZE);
    LINK_COUNT = 0;
    LINK_SELECTED = 0;
    CURRENT_LINK = 16;
    let fetched = if secure { net::get_https(host, path, page) } else { net::get(host, path, page) };
    match fetched {
        Ok((status, length)) => {
            PAGE_LEN = length;
            BROWSE_SCROLL = 0;
            browse_status(format_args!("{} {} - {} bytes", if secure { "HTTPS" } else { "HTTP" }, status, length));
        }
        Err(reason) => {
            PAGE_LEN = 0;
            browse_status(format_args!("Failed: {}", reason));
        }
    }
    URL_FRESH = true;
    DIRTY = true;
}

pub unsafe fn browser_open(url: &str) {
    let n = url.len().min(95);
    (&raw mut URL as *mut u8).copy_from_nonoverlapping(url.as_ptr(), n);
    URL_LEN = n;
    browser_load();
    open_app(App::Browser);
}

// ---------------------------------------------------------------- host web view
// Under the emulator the Browser shows a real picture of the page, rendered by the PC's Chrome or
// Edge (see emu/src/webview.rs): JavaScript, CSS and images all work. Without a host browser, and
// on real hardware, the Browser keeps its own text renderer.

const WEB_MAX_PIXELS: usize = 1280 * 800;
const WEB_TOP: i32 = 40;
static mut WEB_STATE: u8 = 0; // 0 not started, 1 active, 2 unavailable
static mut WEB_PIXELS: u64 = 0;
static mut WEB_SEQ: u64 = 0;
static mut WEB_W: i32 = 0;
static mut WEB_H: i32 = 0;
static mut WEB_LOADING: bool = false;
static mut WEB_FOCUS_PAGE: bool = false;
static mut WEB_LAST_POLL: u64 = 0;
static mut WEB_VIEW: (i32, i32) = (0, 0);
static mut WEB_DOWN: bool = false;
static mut WEB_PREVIOUS: u8 = 0;
static mut WEB_LAST_MOVE: (i32, i32) = (-1, -1);
static mut WEB_URL_FROM_HOST: bool = false;

unsafe fn web_active() -> bool {
    WEB_STATE == 1
}

/// Sets up the picture buffer the first time the Browser opens under the emulator.
unsafe fn web_start() -> bool {
    if WEB_STATE == 0 {
        WEB_STATE = 2;
        if pv::present() {
            if let Some(address) = memory::alloc_contiguous((WEB_MAX_PIXELS * 4).div_ceil(4096)) {
                WEB_PIXELS = address;
                WEB_STATE = 1;
            }
        }
    }
    WEB_STATE == 1
}

fn web_append(target: &mut [u8; 384], length: &mut usize, bytes: &[u8]) {
    for &byte in bytes {
        if *length < target.len() {
            target[*length] = byte;
            *length += 1;
        }
    }
}

/// Turns what was typed in the address bar into a URL: an address stays one, words become a search.
unsafe fn web_navigate_input() {
    let input = core::slice::from_raw_parts((&raw const URL) as *const u8, URL_LEN);
    let mut target = [0u8; 384];
    let mut length = 0usize;
    if ci_starts(input, b"http://") || ci_starts(input, b"https://") {
        web_append(&mut target, &mut length, input);
    } else if input.contains(&b' ') || !input.contains(&b'.') {
        web_append(&mut target, &mut length, b"https://www.google.com/search?q=");
        for &byte in input {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                web_append(&mut target, &mut length, &[byte]);
            } else if byte == b' ' {
                web_append(&mut target, &mut length, b"+");
            } else {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                web_append(&mut target, &mut length, &[b'%', HEX[(byte >> 4) as usize], HEX[(byte & 15) as usize]]);
            }
        }
    } else {
        web_append(&mut target, &mut length, b"https://");
        web_append(&mut target, &mut length, input);
    }
    pv::web_navigate(&target[..length]);
    WEB_LOADING = true;
    DIRTY = true;
}

/// Fetches the newest picture a few times a second and keeps the page viewport the size of the window.
unsafe fn web_poll(now: u64) {
    if !web_active() || now.wrapping_sub(WEB_LAST_POLL) < 16 * CYCLES_PER_MS {
        return;
    }
    WEB_LAST_POLL = now;
    let Some(index) = find_open(App::Browser).filter(|&i| !WINS[i].min) else { return };
    let (_, _, cw, ch) = content(&WINS[index]);
    let view = (cw.clamp(320, 1272), (ch - WEB_TOP).clamp(200, 728));
    if view != WEB_VIEW {
        WEB_VIEW = view;
        pv::web_input(7, view.0, view.1, 0);
    }
    let result = pv::web_frame(WEB_PIXELS as *mut u32, WEB_MAX_PIXELS, WEB_SEQ);
    if result < 0 {
        WEB_STATE = 2;
        browse_status(format_args!("No Chrome or Edge on this PC: text only"));
        browser_load();
    } else if result > 0 {
        WEB_SEQ = (result >> 25) as u64;
        WEB_LOADING = (result >> 24) & 1 != 0;
        WEB_W = ((result >> 12) & 0xFFF) as i32;
        WEB_H = (result & 0xFFF) as i32;
        if WEB_FOCUS_PAGE {
            // The address bar follows the page unless the user is editing it.
            let mut address = [0u8; 200];
            let length = pv::web_url(address.as_mut_ptr(), address.len()).clamp(0, 95) as usize;
            if length > 0 {
                (&raw mut URL as *mut u8).copy_from_nonoverlapping(address.as_ptr(), length);
                URL_LEN = length;
                URL_FRESH = true;
                WEB_URL_FROM_HOST = true;
            }
        }
        DIRTY = true;
    }
}

unsafe fn draw_web(cx: i32, cy: i32, cw: i32, ch: i32) {
    let top = cy + WEB_TOP;
    if WEB_SEQ == 0 {
        say(cx + 16, top + 16, MUTED, format_args!("Starting the browser on this PC..."));
        return;
    }
    if WEB_LOADING {
        say(cx + cw - 270, cy + 14, GREEN, format_args!("Loading..."));
    }
    let width = WEB_W.min(cw);
    let pixels = WEB_PIXELS as *const u32;
    for row in 0..WEB_H.min(ch - WEB_TOP) {
        let y = top + row;
        let x0 = cx.max(0);
        let count = (width - (x0 - cx)).min(SW - x0);
        if y < 0 || y >= SH || count <= 0 {
            continue;
        }
        core::ptr::copy_nonoverlapping(pixels.add((row * WEB_W + (x0 - cx)) as usize), back().add((y * SW + x0) as usize), count as usize);
    }
}

/// Forwards pointer movement, clicks and the wheel over the page to the host browser.
unsafe fn web_pointer(buttons: u8, wheel: i8) {
    let pressed = buttons & !WEB_PREVIOUS & 1;
    WEB_PREVIOUS = buttons & 1;
    let Some(index) = find_open(App::Browser).filter(|_| web_active() && WEB_SEQ > 0) else {
        WEB_DOWN = false;
        return;
    };
    let window = WINS[index];
    let (cx, cy, _, _) = content(&window);
    let (x, y) = (MX - cx, MY - (cy + WEB_TOP));
    let over = !window.min && x >= 0 && y >= 0 && x < WEB_W && y < WEB_H && window_at(MX, MY) == Some(index);
    let (x, y) = (x.clamp(0, WEB_W - 1), y.clamp(0, WEB_H - 1));
    if (over || WEB_DOWN) && (MX, MY) != WEB_LAST_MOVE {
        WEB_LAST_MOVE = (MX, MY);
        pv::web_input(0, x, y, 0);
    }
    if pressed != 0 && over {
        WEB_DOWN = true;
        WEB_FOCUS_PAGE = true;
        pv::web_input(1, x, y, 0);
    } else if buttons & 1 == 0 && WEB_DOWN {
        WEB_DOWN = false;
        pv::web_input(2, x, y, 0);
    }
    if wheel != 0 && over {
        pv::web_input(3, x, y, wheel as i32);
    }
}

unsafe fn draw_browser(cx: i32, cy: i32, cw: i32, ch: i32, focused: bool) {
    rect(cx, cy, cw, ch, 0x000D_121B);
    rect(cx + 8, cy + 8, cw - 16, 24, 0x0018_2233);
    frame(cx + 8, cy + 8, cw - 16, 24, 0x0030_3A4D);
    let url = core::slice::from_raw_parts((&raw const URL) as *const u8, URL_LEN);
    // Only the part of the address that fits left of the buttons: the start of a page's own
    // address, the end of what is being typed.
    let room = ((cw - 172 - 22) / 8).max(8) as usize;
    let url = if url.len() > room && !URL_FRESH { &url[url.len() - room..] } else { &url[..url.len().min(room)] };
    text(cx + 14, cy + 12, url, TEXT);
    if focused && (uptime_ms() / 500) % 2 == 0 {
        rect(cx + 14 + url.len() as i32 * 8, cy + 12, 2, 16, TEXT);
    }
    button(cx + cw - 172, cy + 8, 72, 24, "Back", 0x0040_4D66);
    button(cx + cw - 92, cy + 8, 76, 24, "Reload", ACCENT);
    if web_active() {
        rect(cx, cy + 38, cw, 1, 0x0030_3A4D);
        draw_web(cx, cy, cw, ch);
        return;
    }
    let status = core::slice::from_raw_parts((&raw const BROWSE_STATUS) as *const u8, BROWSE_STATUS_LEN);
    say(cx + cw - 176, cy + ch - 18, GREEN, format_args!("{}", core::str::from_utf8_unchecked(status)));
    rect(cx, cy + 38, cw, 1, 0x0030_3A4D);

    let cols = ((cw - 16) / 8).max(8) as usize;
    let rows = ((ch - 52) / 16).max(1) as usize;
    let page = core::slice::from_raw_parts((&raw const PAGE) as *const u8, PAGE_LEN);
    (&raw mut LINK_GRID as *mut u8).write_bytes(0, GRID_COLS * GRID_ROWS);
    // Link extraction happens during this scan, so rebuild the table every frame - the
    // click path only ever consumes the last completed frame's table.
    LINK_COUNT = 0;
    CURRENT_LINK = 16;
    let mut line_no = 0usize;
    let mut col = 0usize;
    let mut in_tag = false;
    let mut last_space = true;
    let mut index = 0usize;
    'scan: while index < page.len() {
        let mut byte = page[index];
        index += 1;
        if in_tag {
            if byte == b'>' {
                in_tag = false;
            }
            continue;
        }
        if byte == b'<' {
            // script and style elements are skipped whole - their content is not text.
            // Comments too. Everything has random access here, so look ahead directly.
            let rest = &page[index..];
            let close: Option<&[u8]> = if ci_starts(rest, b"script") {
                Some(b"</script")
            } else if ci_starts(rest, b"style") {
                Some(b"</style")
            } else if rest.starts_with(b"!--") {
                Some(b"-->")
            } else {
                None
            };
            if let Some(close) = close {
                match find_ci(rest, close) {
                    Some(pos) => {
                        index += pos + close.len();
                        if close != b"-->" {
                            while index < page.len() && page[index] != b'>' {
                                index += 1;
                            }
                            index = (index + 1).min(page.len());
                        }
                    }
                    None => index = page.len(),
                }
                continue 'scan;
            }
            // Anchors: <a href="..."> opens a link, </a> closes it. The href is recorded so
            // the text can be coloured, hit-tested for clicks and cycled with Tab.
            if rest.len() > 1 && (rest[0] == b'a' || rest[0] == b'A') && matches!(rest[1], b' ' | b'\t' | b'\n' | b'\r' | b'>') {
                if let Some(gt) = rest.iter().position(|b| *b == b'>') {
                    if LINK_COUNT < 16 {
                        if let Some(href_len) = extract_href(&rest[..gt], LINK_COUNT) {
                            let _ = href_len;
                            CURRENT_LINK = LINK_COUNT;
                            LINK_COUNT += 1;
                        }
                    }
                }
            } else if rest.len() > 2 && rest[0] == b'/' && (rest[1] == b'a' || rest[1] == b'A') && (rest[2] == b'>' || rest[2] == b' ') {
                CURRENT_LINK = 16;
            }
            in_tag = true;
            // Only block-level tags force a line break; inline tags like <a> or <b> flow
            // with the text instead of splitting every phrase onto its own line.
            let mut skip = 0usize;
            if skip < rest.len() && rest[skip] == b'/' {
                skip = 1;
            }
            let name_start = skip;
            while skip < rest.len() && rest[skip].is_ascii_alphanumeric() {
                skip += 1;
            }
            let name = &rest[name_start..skip];
            let inline: &[&[u8]] = &[b"a", b"b", b"i", b"em", b"span", b"strong", b"u", b"s", b"small", b"big", b"code", b"font", b"sub", b"sup", b"tt", b"q", b"abbr", b"cite", b"kbd", b"mark", b"time", b"var", b"ins", b"del", b"img", b"input", b"button", b"label"];
            let inline = inline.iter().any(|tag| name.eq_ignore_ascii_case(tag));
            if !inline && line_no >= BROWSE_SCROLL && line_no < BROWSE_SCROLL + rows && col > 0 {
                col = cols;
            }
            continue;
        }
        if byte == b'&' {
            // a small entity set: the common named references plus nbsp
            let rest = &page[index..];
            let (rep, len) = if rest.starts_with(b"amp;") {
                (b'&', 4)
            } else if rest.starts_with(b"lt;") {
                (b'<', 3)
            } else if rest.starts_with(b"gt;") {
                (b'>', 3)
            } else if rest.starts_with(b"quot;") {
                (b'"', 5)
            } else if rest.starts_with(b"#39;") {
                (b'\'', 4)
            } else if rest.starts_with(b"nbsp;") {
                (b' ', 5)
            } else {
                (0, 0)
            };
            if len > 0 {
                byte = rep;
                index += len;
            }
        }
        if byte == b'\n' || byte == b'\r' {
            if col > 0 {
                line_no += 1;
                col = 0;
            }
            last_space = true;
            continue;
        }
        if byte == b' ' || byte == b'\t' {
            if last_space {
                continue;
            }
            last_space = true;
        } else {
            last_space = false;
        }
        if col >= cols {
            line_no += 1;
            col = 0;
        }
        if line_no >= BROWSE_SCROLL && line_no < BROWSE_SCROLL + rows && byte >= 32 && byte < 127 {
            let colour = if CURRENT_LINK < 16 {
                if CURRENT_LINK == LINK_SELECTED { 0x00FF_D166 } else { 0x0058_A6FF }
            } else {
                0x00C8_D8E8
            };
            let (sx, sy) = (col, line_no - BROWSE_SCROLL);
            glyph(cx + 8 + sx as i32 * 8, cy + 44 + sy as i32 * 16, byte, colour);
            if CURRENT_LINK < 16 && sx < GRID_COLS && sy < GRID_ROWS {
                (&raw mut LINK_GRID as *mut u8).add(sy * GRID_COLS + sx).write((CURRENT_LINK + 1) as u8);
            }
        }
        col += 1;
    }
    BROWSE_LINES = line_no + 1;
    if LINK_COUNT > 0 {
        let link_bytes = core::slice::from_raw_parts((&raw const LINKS) as *const u8, 16 * 96);
        let chosen = LINK_SELECTED.min(LINK_COUNT - 1);
        let selected = &link_bytes[chosen * 96..chosen * 96 + LINK_LENGTHS[chosen]];
        let length = LINK_LENGTHS[chosen];
        say(cx + 8, cy + ch - 18, MUTED, format_args!("Tab: next link   Enter: open   "));
        text(cx + 8 + 36 * 8, cy + ch - 18, &selected[..length], ACCENT);
    } else if PAGE_LEN > 0 {
        say(cx + 8, cy + ch - 18, MUTED, format_args!("Text only (no JavaScript)"));
    }
    if PAGE_LEN == 0 {
        say(cx + 16, cy + 60, MUTED, format_args!("Type a URL and press Enter, or click Reload."));
    }
}

/// Resolves a link target against the current URL and loads it: absolute http(s), protocol
/// relative, root relative and plain relative links are all handled.
unsafe fn navigate_link(selected: usize) {
    if selected >= LINK_COUNT {
        return;
    }
    let length = LINK_LENGTHS[selected];
    if length == 0 {
        return;
    }
    let link_bytes = core::slice::from_raw_parts((&raw const LINKS) as *const u8, 16 * 96);
    let target = &link_bytes[selected * 96..selected * 96 + length];
    let url_bytes = core::slice::from_raw_parts((&raw const URL) as *const u8, URL_LEN);
    let scheme_len = if ci_starts(url_bytes, b"https://") {
        8
    } else if ci_starts(url_bytes, b"http://") {
        7
    } else {
        0
    };
    let base = url_bytes.split(|&b| matches!(b, b'?' | b'#')).next().unwrap_or(url_bytes);
    let host_end = base[scheme_len..].iter().position(|&b| b == b'/').map_or(base.len(), |p| p + scheme_len);
    let (prefix, add_slash) = if ci_starts(target, b"http://") || ci_starts(target, b"https://") {
        (&b""[..], false)
    } else if target.starts_with(b"//") {
        (if scheme_len == 8 { &b"https:"[..] } else { &b"http:"[..] }, false)
    } else if target[0] == b'/' {
        (&base[..host_end], false)
    } else if target[0] == b'?' {
        (base, base.len() == host_end)
    } else {
        let dir_end = base[host_end..].iter().rposition(|&b| b == b'/').map_or(host_end, |p| host_end + p + 1);
        (&base[..dir_end], dir_end == host_end)
    };
    let mut resolved = [0u8; 96];
    let start = prefix.len() + usize::from(add_slash);
    let used = start + target.len();
    if used >= resolved.len() {
        browse_status(format_args!("Link URL too long"));
        DIRTY = true;
        return;
    }
    resolved[..prefix.len()].copy_from_slice(prefix);
    if add_slash {
        resolved[prefix.len()] = b'/';
    }
    resolved[start..used].copy_from_slice(target);
    (&raw mut URL as *mut u8).copy_from_nonoverlapping(resolved.as_ptr(), used);
    URL_LEN = used;
    browser_load();
}

unsafe fn key_browser(byte: u8) {
    if web_active() {
        if byte == 0x0C {
            // Ctrl+L: back to the address bar
            WEB_FOCUS_PAGE = false;
            URL_FRESH = true;
            DIRTY = true;
            return;
        }
        if WEB_FOCUS_PAGE {
            pv::web_input(4, byte as i32, 0, 0);
            return;
        }
        if byte == b'\n' || byte == b'\r' {
            if URL_FRESH && WEB_URL_FROM_HOST {
                // The bar still holds the page's own (possibly shortened) address: just reload it.
                pv::web_input(6, 0, 0, 0);
            } else {
                web_navigate_input();
            }
            WEB_FOCUS_PAGE = true;
            return;
        }
        if (32..=126).contains(&byte) || byte == 8 || byte == 0x7F || byte == 0x16 {
            WEB_URL_FROM_HOST = false;
        }
    }
    match byte {
        b'\n' | b'\r' => {
            if LINK_COUNT > 0 && URL_FRESH {
                navigate_link(LINK_SELECTED.min(LINK_COUNT - 1));
            } else {
                browser_load();
            }
        }
        0x09 => {
            if LINK_COUNT > 0 {
                LINK_SELECTED = (LINK_SELECTED + 1) % LINK_COUNT;
            }
        }
        8 | 0x7F => {
            if URL_LEN > 0 {
                URL_LEN -= 1;
            }
        }
        0x82 => BROWSE_SCROLL = (BROWSE_SCROLL + 1).min(BROWSE_LINES.saturating_sub(1)),
        0x81 => BROWSE_SCROLL = BROWSE_SCROLL.saturating_sub(1),
        0x03 => {
            // Ctrl+C: copy the URL
            let n = URL_LEN.min(CLIPBOARD.len());
            (&raw mut CLIPBOARD as *mut u8).copy_from_nonoverlapping((&raw const URL) as *const u8, n);
            CLIP_LEN = n;
            clip_push_host();
            browse_status(format_args!("Copied URL"));
        }
        0x18 => {
            // Ctrl+X: copy the URL and clear the bar
            let n = URL_LEN.min(CLIPBOARD.len());
            (&raw mut CLIPBOARD as *mut u8).copy_from_nonoverlapping((&raw const URL) as *const u8, n);
            CLIP_LEN = n;
            clip_push_host();
            URL_LEN = 0;
            URL_FRESH = false;
        }
        0x16 => {
            // Ctrl+V: paste into the URL bar (printable characters only)
            clip_pull_host();
            if URL_FRESH {
                URL_LEN = 0;
                URL_FRESH = false;
            }
            let clip = core::slice::from_raw_parts((&raw const CLIPBOARD) as *const u8, CLIP_LEN);
            for byte in clip {
                if *byte >= 32 && *byte < 127 && URL_LEN < 95 {
                    core::ptr::write((&raw mut URL as *mut u8).add(URL_LEN), *byte);
                    URL_LEN += 1;
                }
            }
        }
        32..=126 => {
            if URL_FRESH {
                URL_LEN = 0;
                URL_FRESH = false;
            }
            if URL_LEN < 95 {
                core::ptr::write((&raw mut URL as *mut u8).add(URL_LEN), byte);
                URL_LEN += 1;
            }
        }
        _ => return,
    }
    DIRTY = true;
}

unsafe fn click_browser(cx: i32, cy: i32, cw: i32, ch: i32) {
    let _ = (ch,);
    if web_active() {
        if hover(cx + cw - 172, cy + 8, 72, 24) {
            pv::web_input(5, 0, 0, 0);
        } else if hover(cx + cw - 92, cy + 8, 76, 24) {
            pv::web_input(6, 0, 0, 0);
            WEB_LOADING = true;
        } else if hover(cx + 8, cy + 8, cw - 16, 24) {
            WEB_FOCUS_PAGE = false;
        }
        DIRTY = true;
        return;
    }
    if hover(cx + cw - 172, cy + 8, 72, 24) && PAGE_HISTORY_COUNT > 0 {
        PAGE_HISTORY_COUNT -= 1;
        let slot = PAGE_HISTORY_COUNT;
        let length = PAGE_HISTORY_LENGTHS[slot];
        core::ptr::copy_nonoverlapping((&raw const PAGE_HISTORY as *const u8).add(slot * 96), (&raw mut URL) as *mut u8, length);
        URL_LEN = length;
        URL_FRESH = true;
        browser_load();
    }
    if hover(cx + cw - 92, cy + 8, 76, 24) {
        browser_load();
        return;
    }
    // Link hit test: the render pass records which link owns each screen cell.
    let (gx, gy) = ((MX - (cx + 8)) / 8, (MY - (cy + 44)) / 16);
    if gx >= 0 && gy >= 0 && (gx as usize) < GRID_COLS && (gy as usize) < GRID_ROWS {
        let cell = (&raw const LINK_GRID as *const u8).add(gy as usize * GRID_COLS + gx as usize).read();
        if cell > 0 {
            navigate_link((cell - 1) as usize);
        }
    }
    let _ = (cx, cy);
}
// ---------------------------------------------------------------- software

struct Hit {
    name: [u8; 24],
    nl: usize,
    version: [u8; 16],
    vl: usize,
    desc: [u8; 64],
    dl: usize,
}

const NO_HIT: Hit = Hit { name: [0; 24], nl: 0, version: [0; 16], vl: 0, desc: [0; 64], dl: 0 };
static mut HITS: [Hit; 12] = [NO_HIT; 12];
static mut HIT_COUNT: usize = 0;

const SOFT_ROW: i32 = 42;
const SOFT_LIST_Y: i32 = 142;

unsafe fn soft_collect() {
    HIT_COUNT = 0;
    let term = core::slice::from_raw_parts((&raw const SEARCH) as *const u8, SEARCH_LEN);
    if term.len() < 2 {
        return;
    }
    let hits = &raw mut HITS as *mut Hit;
    let mut skip = SOFT_SCROLL;
    apk::for_each_match(term, |name, version, desc| {
        if skip > 0 {
            skip -= 1;
            return;
        }
        if HIT_COUNT < 12 {
            let hit = &mut *hits.add(HIT_COUNT);
            hit.nl = name.len().min(24);
            hit.name[..hit.nl].copy_from_slice(&name[..hit.nl]);
            hit.vl = version.len().min(16);
            hit.version[..hit.vl].copy_from_slice(&version[..hit.vl]);
            hit.dl = desc.len().min(64);
            hit.desc[..hit.dl].copy_from_slice(&desc[..hit.dl]);
            HIT_COUNT += 1;
        }
    });
}

unsafe fn draw_software(cx: i32, cy: i32, cw: i32, ch: i32) {
    rect(cx, cy, cw, ch, PANEL);
    button(cx + 10, cy + 10, 120, 28, "Update index", ACCENT);
    rect(cx + 142, cy + 10, cw - 154, 28, 0x000D_121B);
    frame(cx + 142, cy + 10, cw - 154, 28, if hover(cx + 142, cy + 10, cw - 154, 28) { ACCENT } else { 0x0030_3A4D });
    let term = core::slice::from_raw_parts((&raw const SEARCH) as *const u8, SEARCH_LEN);
    if term.is_empty() {
        say(cx + 152, cy + 16, MUTED, format_args!("Search packages..."));
    } else {
        text(cx + 152, cy + 16, term, TEXT);
        if (uptime_ms() / 500) % 2 == 0 {
            rect(cx + 152 + SEARCH_LEN as i32 * 8, cy + 16, 2, 16, TEXT);
        }
    }
    let status = core::slice::from_raw_parts((&raw const STATUS) as *const u8, STATUS_LEN);
    text(cx + 12, cy + 46, status, GREEN);
    // TinyOS apps: the store can launch GUI software it ships.
    say(cx + 10, cy + 68, ACCENT, format_args!("TINYOS APPS"));
    button(cx + 10, cy + 84, 92, 26, "Terminal", 0x0022_9B5A);
    button(cx + 110, cy + 84, 92, 26, "Files", 0x0022_9B5A);
    button(cx + 210, cy + 84, 92, 26, "Editor", 0x0022_9B5A);
    button(cx + 310, cy + 84, 92, 26, "Browser", 0x0022_9B5A);
    if apk::package_count() == 0 {
        say(cx + 24, cy + 130, MUTED, format_args!("Click 'Update index' to download the Alpine package list."));
        say(cx + 24, cy + 152, MUTED, format_args!("Then type a name above, e.g. busybox, curl, nano."));
        return;
    }
    if term.len() < 2 {
        say(cx + 24, cy + 130, MUTED, format_args!("{} packages available. Type at least 2 letters.", apk::package_count()));
        return;
    }
    soft_collect();
    let mut y = cy + SOFT_LIST_Y;
    let mut i = 0;
    while i < HIT_COUNT && y + SOFT_ROW <= cy + ch {
        let hit = &(*(&raw const HITS))[i];
        rect(cx + 8, y, cw - 16, SOFT_ROW - 4, 0x001B_2332);
        text(cx + 18, y + 4, &hit.name[..hit.nl], TEXT);
        text(cx + 18 + hit.nl as i32 * 8 + 12, y + 4, &hit.version[..hit.vl], MUTED);
        text(cx + 18, y + 22, &hit.desc[..hit.dl.min(((cw - 150) / 8) as usize)], MUTED);
        let name = core::str::from_utf8_unchecked(&hit.name[..hit.nl]);
        if fs::overlay_has_owner(name) {
            button(cx + cw - 162, y + 6, 56, 26, "Run", 0x0022_9B5A);
            button(cx + cw - 100, y + 6, 84, 26, "Remove", RED);
        } else {
            button(cx + cw - 104, y + 6, 88, 26, "Install", 0x0022_9B5A);
        }
        y += SOFT_ROW;
        i += 1;
    }
    if HIT_COUNT == 0 {
        say(cx + 24, cy + 130, MUTED, format_args!("No packages match."));
    }
}

/// Launches an installed package: focuses a terminal and types the package's command
/// into the shell as if the user typed it, so its output and errors are visible there.
unsafe fn run_package(name: &str) {
    open_app(App::Terminal);
    for byte in name.as_bytes().iter().chain(core::iter::once(&b'\n')) {
        crate::keyboard::push_byte(*byte);
    }
}

unsafe fn click_software(cx: i32, cy: i32, cw: i32, ch: i32) {
    for (index, app) in [App::Terminal, App::Files, App::Editor, App::Browser].iter().enumerate() {
        if hover(cx + 10 + index as i32 * 100, cy + 84, 92, 26) {
            open_app(*app);
            return;
        }
    }
    if hover(cx + 10, cy + 10, 120, 28) {
        set_status(format_args!("Downloading the Alpine index..."));
        tick(true);
        match apk::update("dl-cdn.alpinelinux.org", "/alpine/latest-stable/main/x86_64/APKINDEX.tar.gz") {
            Ok(count) => set_status(format_args!("Index loaded: {} packages.", count)),
            Err(reason) => set_status(format_args!("Update failed: {}", reason)),
        }
        return;
    }
    soft_collect();
    let mut y = cy + SOFT_LIST_Y;
    let mut i = 0;
    while i < HIT_COUNT && y + SOFT_ROW <= cy + ch {
        let hit = &(*(&raw const HITS))[i];
        let mut namebuf = [0u8; 24];
        namebuf[..hit.nl].copy_from_slice(&hit.name[..hit.nl]);
        let uname = core::str::from_utf8_unchecked(&namebuf[..hit.nl]);
        if fs::overlay_has_owner(uname) && hover(cx + cw - 162, y + 6, 56, 26) {
            run_package(uname);
            return;
        }
        if hover(cx + cw - 100, y + 6, 84, 26) || (!fs::overlay_has_owner(uname) && hover(cx + cw - 104, y + 6, 88, 26)) {
            let hit = &(*(&raw const HITS))[i];
            let mut name = [0u8; 24];
            name[..hit.nl].copy_from_slice(&hit.name[..hit.nl]);
            let name = core::str::from_utf8_unchecked(&name[..hit.nl]);
            if fs::overlay_has_owner(name) {
                let _ = fs::package_remove(name);
                set_status(format_args!("Removed {}.", name));
            } else {
                set_status(format_args!("Installing {}...", name));
                tick(true);
                let code = fs::package_install(name);
                match code {
                    0 => set_status(format_args!("Installed {}. Click Run to start it.", name)),
                    -74 => set_status(format_args!("{}: checksum mismatch, not installed.", name)),
                    -5 => set_status(format_args!("{}: download failed.", name)),
                    -27 => set_status(format_args!("{}: too large for the 64 MB download buffer.", name)),
                    -28 => set_status(format_args!("{}: package store is full.", name)),
                    _ => set_status(format_args!("{}: install failed ({}).", name, code)),
                }
            }
            return;
        }
        y += SOFT_ROW;
        i += 1;
    }
}

unsafe fn key_software(byte: u8) {
    match byte {
        8 | 0x7F => SEARCH_LEN = SEARCH_LEN.saturating_sub(1),
        32..=126 if SEARCH_LEN < 24 => {
            SEARCH[SEARCH_LEN] = byte;
            SEARCH_LEN += 1;
        }
        _ => return,
    }
    SOFT_SCROLL = 0;
}

// ---------------------------------------------------------------- monitor, tasks, network

unsafe fn memory_numbers() -> (u64, u64, u64) {
    BOOT_FRAMES = BOOT_FRAMES.max(memory::free_frames());
    let image = memory::image_bytes() / 1_048_576;
    let free = memory::free_frames() * 4 / 1024;
    let total = BOOT_FRAMES * 4 / 1024 + image;
    (total, total - free, free)
}

unsafe fn meter(x: i32, y: i32, w: i32, fraction: u32, color: u32) {
    rect(x, y, w, 12, 0x000D_121B);
    rect(x, y, w * fraction.min(100) as i32 / 100, 12, color);
    frame(x, y, w, 12, 0x0030_3A4D);
}

unsafe fn draw_monitor(cx: i32, cy: i32, cw: i32, ch: i32) {
    rect(cx, cy, cw, ch, PANEL);
    let (total, used, free) = memory_numbers();
    let percent = (used * 100 / total.max(1)) as u32;
    say(cx + 16, cy + 14, TEXT, format_args!("Memory"));
    say_right(cx + cw - 16, cy + 14, MUTED, format_args!("{} / {} MB", used, total));
    meter(cx + 16, cy + 38, cw - 32, percent, if percent > 85 { RED } else { ACCENT });
    say(cx + 16, cy + 60, MUTED, format_args!("{} MB free, kernel image {} MB", free, memory::image_bytes() / 1_048_576));

    let store_cap = (fs::arena_capacity() / 1024) as u32;
    let store_used = ((fs::arena_capacity() - fs::arena_free()) / 1024) as u32;
    say(cx + 16, cy + 92, TEXT, format_args!("Package store"));
    say_right(cx + cw - 16, cy + 92, MUTED, format_args!("{} / {} KB", store_used, store_cap));
    meter(cx + 16, cy + 116, cw - 32, store_used * 100 / store_cap.max(1), GREEN);

    let up = uptime_ms() / 1000;
    say(cx + 16, cy + 148, MUTED, format_args!("Uptime {}:{:02}:{:02}   Index {} packages", up / 3600, up / 60 % 60, up % 60, apk::package_count()));
    say(cx + 16, cy + 168, MUTED, format_args!("System calls {}", SYSCALLS));

    let mut devices = 0u32;
    let mut listed = 0u32;
    crate::pci::for_each(|slot, vendor, device| {
        devices += 1;
        if listed < 3 {
            say(cx + 16, cy + 206 + listed as i32 * 14, MUTED, format_args!("PCI {} {:04X}:{:04X}", slot, vendor, device));
            listed += 1;
        }
    });
    say(cx + 16, cy + 190, ACCENT, format_args!("{} PCI DEVICES", devices));
    say(cx + 16, cy + 254, TEXT, format_args!("Memory use, last minute"));
    let base = cy + ch - 20;
    let mut i = 0;
    while i < 60 {
        let height = HISTORY[i] as i32 * 80 / 100;
        rect(cx + 16 + i as i32 * ((cw - 32) / 60), base - height, ((cw - 32) / 60 - 1).max(1), height.max(1), ACCENT);
        i += 1;
    }
}

unsafe fn draw_tasks(cx: i32, cy: i32, cw: i32, ch: i32) {
    rect(cx, cy, cw, ch, PANEL);
    rect(cx, cy, cw, 28, 0x001B_2332);
    say(cx + 14, cy + 6, MUTED, format_args!("PID"));
    say(cx + 70, cy + 6, MUTED, format_args!("Name"));
    say(cx + 250, cy + 6, MUTED, format_args!("State"));
    let mut rows: [(&str, &str); 4] = [("kernel", "running"), ("desktop", "running"), ("sh", "waiting"), ("", "")];
    let mut count = 3;
    let child = exec::name();
    if !child.is_empty() {
        rows[3] = (core::str::from_utf8_unchecked(child), "running");
        rows[2].1 = "blocked";
        count = 4;
    }
    for (i, (name, state)) in rows.iter().take(count).enumerate() {
        let y = cy + 40 + i as i32 * 26;
        say(cx + 14, y, TEXT, format_args!("{}", i));
        say(cx + 70, y, TEXT, format_args!("{}", name));
        say(cx + 250, y, if *state == "running" { GREEN } else { MUTED }, format_args!("{}", state));
    }
    say(cx + 14, cy + ch - 28, MUTED, format_args!("{} tasks, {} system calls", count, SYSCALLS));
}

unsafe fn draw_network(cx: i32, cy: i32, cw: i32, ch: i32) {
    rect(cx, cy, cw, ch, PANEL);
    let up = net::is_host() || net::ip().is_some();
    rect(cx + 18, cy + 22, 14, 14, if up { GREEN } else { RED });
    say(cx + 42, cy + 20, TEXT, format_args!("{}", if up { "Connected" } else { "No link" }));
    if net::is_host() {
        say(cx + 18, cy + 56, MUTED, format_args!("Via the emulator's host sockets"));
    } else if let Some(ip) = net::ip() {
        say(cx + 18, cy + 56, MUTED, format_args!("IP address  {}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]));
        let mac = crate::virtio_net::MAC;
        say(cx + 18, cy + 76, MUTED, format_args!("MAC {:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}", mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]));
    }
    say(cx + 18, cy + 100, MUTED, format_args!("Downloaded {} KB this session", net::received() / 1024));
    say(cx + 18, cy + 120, MUTED, format_args!("Mirror dl-cdn.alpinelinux.org"));
    button(cx + 18, cy + 158, 160, 30, "Test connection", ACCENT);
    let result = core::slice::from_raw_parts((&raw const NET_RESULT) as *const u8, NET_RESULT_LEN);
    text(cx + 18, cy + 202, result, GREEN);
}

unsafe fn click_network(cx: i32, cy: i32) {
    if hover(cx + 18, cy + 158, 160, 30) {
        let text = line(format_args!("Contacting the mirror..."));
        (&raw mut NET_RESULT as *mut u8).copy_from_nonoverlapping(text.data.as_ptr(), text.length);
        NET_RESULT_LEN = text.length;
        tick(true);
        let start = _rdtsc();
        let blob = &mut apk::blob()[..65536];
        let outcome = net::get("dl-cdn.alpinelinux.org", "/alpine/latest-stable/releases/x86_64/latest-releases.yaml", blob);
        let ms = (_rdtsc() - start) / CYCLES_PER_MS;
        apk::release_temp();
        let text = match outcome {
            Ok((status, length)) => line(format_args!("HTTP {} - {} bytes in {} ms", status, length, ms)),
            Err(reason) => line(format_args!("Failed: {}", reason)),
        };
        let n = text.length.min(96);
        (&raw mut NET_RESULT as *mut u8).copy_from_nonoverlapping(text.data.as_ptr(), n);
        NET_RESULT_LEN = n;
    }
}

// ---------------------------------------------------------------- windows

unsafe fn find_open(app: App) -> Option<usize> {
    (0..8).find(|&i| WINS[i].open && WINS[i].app == app)
}

unsafe fn raise(index: usize) {
    let mut at = 0;
    while at < ZN && Z[at] as usize != index {
        at += 1;
    }
    if at < ZN {
        while at + 1 < ZN {
            Z[at] = Z[at + 1];
            at += 1;
        }
        Z[ZN - 1] = index as u8;
    }
}

unsafe fn open_app(app: App) {
    if app == App::Browser && URL_LEN == 0 {
        let url: &[u8] = if web_start() { b"https://www.google.com/" } else { b"info.cern.ch/hypertext/WWW/TheProject.html" };
        (&raw mut URL as *mut u8).copy_from_nonoverlapping(url.as_ptr(), url.len());
        URL_LEN = url.len();
        browser_load();
    }
    if app == App::Editor && EDIT_PATH_LEN == 0 {
        let path = b"/notes.txt";
        (&raw mut EDIT_PATH as *mut u8).copy_from_nonoverlapping(path.as_ptr(), path.len());
        EDIT_PATH_LEN = path.len();
    }
    if let Some(i) = find_open(app) {
        WINS[i].min = false;
        raise(i);
        DIRTY = true;
        return;
    }
    if let Some(slot) = (0..8).find(|&i| !WINS[i].open) {
        let (w, h) = app_size(app);
        let n = ZN as i32;
        WINS[slot] = Win { open: true, min: false, max: false, restore: (0, 0, 0, 0), app, x: 60 + 28 * n, y: 40 + 24 * n, w, h };
        Z[ZN] = slot as u8;
        ZN += 1;
        raise(slot);
        if app == App::Terminal && !exec::active() {
            size();
        }
    }
    DIRTY = true;
}

unsafe fn toggle_max(index: usize) {
    let w = WINS[index];
    if w.max {
        WINS[index].x = w.restore.0;
        WINS[index].y = w.restore.1;
        WINS[index].w = w.restore.2;
        WINS[index].h = w.restore.3;
        WINS[index].max = false;
    } else {
        WINS[index].restore = (w.x, w.y, w.w, w.h);
        WINS[index].x = 0;
        WINS[index].y = 0;
        WINS[index].w = SW;
        WINS[index].h = SH - BAR;
        WINS[index].max = true;
    }
    if w.app == App::Terminal && !exec::active() {
        size();
    }
    DIRTY = true;
}

/// The close button: a program's window is asked to close, the program decides.
unsafe fn close_win(index: usize) {
    if WINS[index].app == App::Gfx {
        gfx::push(gfx::Event { kind: gfx::CLOSE, x: 0, y: 0, value: 0 });
        return;
    }
    remove_win(index);
}

unsafe fn remove_win(index: usize) {
    WINS[index].open = false;
    let mut at = 0;
    while at < ZN && Z[at] as usize != index {
        at += 1;
    }
    while at + 1 < ZN {
        Z[at] = Z[at + 1];
        at += 1;
    }
    ZN -= 1;
    DIRTY = true;
}

fn content(w: &Win) -> (i32, i32, i32, i32) {
    (w.x + 1, w.y + TITLE, w.w - 2, w.h - TITLE - 1)
}

unsafe fn draw_window(index: usize, top: bool) {
    let w = WINS[index];
    rect(w.x + 5, w.y + 6, w.w, w.h, 0x0005_080D);
    rect(w.x, w.y, w.w, w.h, if top { ACCENT } else { 0x003A_4558 });
    rect(w.x + 1, w.y + 1, w.w - 2, TITLE - 1, if top { TITLE_ACTIVE } else { TITLE_IDLE });
    if w.app == App::Gfx {
        text(w.x + 12, w.y + 6, exec::name(), TEXT);
    } else {
        say(w.x + 12, w.y + 6, TEXT, format_args!("{}", app_name(w.app)));
    }
    let over_close = hover(w.x + w.w - 30, w.y + 4, 24, 20);
    let over_min = hover(w.x + w.w - 58, w.y + 4, 24, 20);
    let over_max = hover(w.x + w.w - 86, w.y + 4, 24, 20);
    if over_close {
        rect(w.x + w.w - 30, w.y + 4, 24, 20, RED);
    }
    if over_min {
        rect(w.x + w.w - 58, w.y + 4, 24, 20, 0x0040_4D66);
    }
    if over_max {
        rect(w.x + w.w - 86, w.y + 4, 24, 20, 0x0040_4D66);
    }
    text(w.x + w.w - 24, w.y + 6, b"x", TEXT);
    text(w.x + w.w - 80, w.y + 6, if w.max { b"o" } else { b"[]" }, TEXT);
    text(w.x + w.w - 52, w.y + 4, b"_", TEXT);
    let (cx, cy, cw, ch) = content(&w);
    match w.app {
        App::Terminal => draw_terminal(cx, cy, cw, ch, top),
        App::Files => draw_files(cx, cy, cw, ch),
        App::Software => draw_software(cx, cy, cw, ch),
        App::Monitor => draw_monitor(cx, cy, cw, ch),
        App::Tasks => draw_tasks(cx, cy, cw, ch),
        App::Network => draw_network(cx, cy, cw, ch),
        App::Editor => draw_editor(cx, cy, cw, ch, top),
        App::Browser => draw_browser(cx, cy, cw, ch, top),
        App::Gfx => draw_gfx(cx, cy, cw, ch),
    }
    if !w.max {
        // resize grip: three stair-stepped notches in the bottom-right corner
        let grip = if hover(w.x + w.w - 14, w.y + w.h - 14, 14, 14) { TEXT } else { 0x0050_5C72 };
        rect(w.x + w.w - 4, w.y + w.h - 11, 2, 9, grip);
        rect(w.x + w.w - 8, w.y + w.h - 7, 2, 5, grip);
        rect(w.x + w.w - 12, w.y + w.h - 3, 2, 1, grip);
    }
}

unsafe fn draw_icon(app: App, x: i32, y: i32) {
    let tile = match app {
        App::Terminal => 0x0024_3042,
        App::Files => 0x00B9_7A1E,
        App::Software => 0x0022_9B5A,
        App::Monitor => 0x006B_4FD8,
        App::Tasks => 0x00C2_5B2A,
        App::Network => 0x001F_7AC4,
        App::Editor => 0x008B_5CF6,
        App::Browser => 0x0018_9AD8,
        App::Gfx => 0x0024_3042,
    };
    rect(x, y, 56, 56, tile);
    match app {
        App::Terminal => {
            text(x + 10, y + 20, b">_", GREEN);
        }
        App::Files => {
            rect(x + 10, y + 20, 36, 24, 0x00F2_B84B);
            rect(x + 10, y + 15, 16, 7, 0x00F2_B84B);
        }
        App::Software => {
            rect(x + 12, y + 16, 32, 26, 0x00E8_D6A8);
            rect(x + 26, y + 16, 4, 26, 0x00B8_9A58);
        }
        App::Monitor => {
            rect(x + 12, y + 30, 8, 14, 0x00FF_FFFF);
            rect(x + 24, y + 20, 8, 24, 0x00FF_FFFF);
            rect(x + 36, y + 12, 8, 32, 0x00FF_FFFF);
        }
        App::Tasks => {
            rect(x + 12, y + 14, 32, 5, 0x00FF_FFFF);
            rect(x + 12, y + 26, 32, 5, 0x00FF_FFFF);
            rect(x + 12, y + 38, 32, 5, 0x00FF_FFFF);
        }
        App::Browser => {
            rect(x + 12, y + 16, 32, 24, 0x00FF_FFFF);
            rect(x + 12, y + 16, 32, 5, 0x0018_9AD8);
            rect(x + 16, y + 26, 24, 2, 0x0040_4A5E);
            rect(x + 16, y + 31, 18, 2, 0x0040_4A5E);
        }
        App::Editor => {
            rect(x + 14, y + 14, 28, 28, 0x00FF_FFFF);
            rect(x + 18, y + 20, 20, 2, 0x0040_4A5E);
            rect(x + 18, y + 26, 20, 2, 0x0040_4A5E);
            rect(x + 18, y + 32, 12, 2, 0x0040_4A5E);
        }
        App::Network => {
            rect(x + 12, y + 36, 7, 8, 0x00FF_FFFF);
            rect(x + 24, y + 28, 7, 16, 0x00FF_FFFF);
            rect(x + 36, y + 18, 7, 26, 0x00FF_FFFF);
        }
        _ => {}
    }
}

const ICON_X: i32 = 20;
const ICON_Y: i32 = 18;
const ICON_STEP: i32 = 96;
static mut ICON_POS: [(i32, i32); 8] = [(0, 0); 8];
static mut ICON_POS_SET: bool = false;
static mut ICON_DRAG: Option<(usize, i32, i32)> = None;
static mut RESIZE: Option<usize> = None;

unsafe fn icon_pos(index: usize) -> (i32, i32) {
    if !ICON_POS_SET {
        for i in 0..8 {
            ICON_POS[i] = (ICON_X, ICON_Y + i as i32 * ICON_STEP);
        }
        ICON_POS_SET = true;
    }
    ICON_POS[index]
}

unsafe fn draw_scene() {
    gradient(0, SH, 0x000C_1730, 0x001E_3B6E);
    for (i, app) in APPS.iter().enumerate() {
        let (ix, iy) = icon_pos(i);
        if hover(ix - 8, iy - 4, 72, 84) {
            rect(ix - 8, iy - 4, 72, 84, 0x0018_2A48);
        }
        draw_icon(*app, ix, iy);
        let name = app_name(*app);
        text(ix + 28 - name.len() as i32 * 4, iy + 62, name.as_bytes(), TEXT);
    }
    let mut z = 0;
    while z < ZN {
        let index = Z[z] as usize;
        if !WINS[index].min {
            draw_window(index, z + 1 == ZN);
        }
        z += 1;
    }
    // Taskbar.
    rect(0, SH - BAR, SW, BAR, 0x000F_1522);
    rect(0, SH - BAR, SW, 1, 0x0030_3A4D);
    rect(6, SH - BAR + 5, 96, 30, if MENU || hover(6, SH - BAR + 5, 96, 30) { 0x0034_5FAE } else { ACCENT });
    say(6 + 12, SH - BAR + 12, 0x00FF_FFFF, format_args!("TinyOS"));
    let mut x = 112;
    let mut z = 0;
    while z < ZN {
        let index = Z[z] as usize;
        let active = z + 1 == ZN && !WINS[index].min;
        rect(x, SH - BAR + 5, 140, 30, if active { 0x0026_3A5E } else if hover(x, SH - BAR + 5, 140, 30) { 0x001F_2A40 } else { 0x0017_2033 });
        if active {
            rect(x, SH - BAR + 33, 140, 2, ACCENT);
        }
        say(x + 10, SH - BAR + 12, TEXT, format_args!("{}", app_name(WINS[index].app)));
        x += 146;
        z += 1;
    }
    let (total, used, _) = memory_numbers();
    let up = uptime_ms() / 1000;
    say_right(SW - 14, SH - BAR + 12, MUTED, format_args!("RAM {}%   {}:{:02}:{:02}", used * 100 / total.max(1), up / 3600, up / 60 % 60, up % 60));
    // Start menu.
    if MENU {
        let h = (APPS.len() as i32 + 1) * 34 + 12;
        let y0 = SH - BAR - h;
        rect(6, y0, 210, h, 0x0014_1C2B);
        frame(6, y0, 210, h, 0x003A_4558);
        for (i, app) in APPS.iter().enumerate() {
            let y = y0 + 6 + i as i32 * 34;
            if hover(10, y, 202, 32) {
                rect(10, y, 202, 32, 0x0026_3A5E);
            }
            draw_icon_small(*app, 18, y + 6);
            say(48, y + 8, TEXT, format_args!("{}", app_name(*app)));
        }
        let y = y0 + 6 + APPS.len() as i32 * 34;
        rect(10, y - 2, 202, 1, 0x0030_3A4D);
        if hover(10, y, 202, 32) {
            rect(10, y, 202, 32, RED);
        }
        say(48, y + 8, TEXT, format_args!("Power off"));
    }
}

unsafe fn draw_icon_small(app: App, x: i32, y: i32) {
    let c = match app {
        App::Terminal => 0x0024_3042,
        App::Files => 0x00F2_B84B,
        App::Software => 0x0022_9B5A,
        App::Monitor => 0x006B_4FD8,
        App::Tasks => 0x00C2_5B2A,
        App::Network => 0x001F_7AC4,
        App::Editor => 0x008B_5CF6,
        App::Browser => 0x0018_9AD8,
        App::Gfx => 0x0024_3042,
    };
    rect(x, y, 20, 20, c);
}

// ---------------------------------------------------------------- input

unsafe fn window_at(x: i32, y: i32) -> Option<usize> {
    let mut z = ZN;
    while z > 0 {
        z -= 1;
        let i = Z[z] as usize;
        let w = WINS[i];
        if !w.min && inside(x, y, w.x, w.y, w.w, w.h) {
            return Some(i);
        }
    }
    None
}

unsafe fn on_press(double: bool) {
    let (x, y) = (MX, MY);
    if MENU {
        let h = (APPS.len() as i32 + 1) * 34 + 12;
        let y0 = SH - BAR - h;
        if inside(x, y, 6, y0, 210, h) {
            let item = (y - y0 - 6) / 34;
            if (0..APPS.len() as i32).contains(&item) {
                open_app(APPS[item as usize]);
            } else if item == APPS.len() as i32 && pv::present() {
                pv::call(pv::OP_POWEROFF, 0, 0, 0, 0);
            }
        }
        MENU = false;
        DIRTY = true;
        if inside(x, y, 6, y0, 210, h) {
            return;
        }
    }
    if y >= SH - BAR {
        if inside(x, y, 6, SH - BAR + 5, 96, 30) {
            MENU = !MENU;
        } else {
            let mut bx = 112;
            let mut z = 0;
            while z < ZN {
                let index = Z[z] as usize;
                if inside(x, y, bx, SH - BAR + 5, 140, 30) {
                    if z + 1 == ZN && !WINS[index].min {
                        WINS[index].min = true;
                    } else {
                        WINS[index].min = false;
                        raise(index);
                    }
                    break;
                }
                bx += 146;
                z += 1;
            }
        }
        DIRTY = true;
        return;
    }
    if let Some(index) = window_at(x, y) {
        raise(index);
        let w = WINS[index];
        DIRTY = true;
        if inside(x, y, w.x + w.w - 30, w.y + 4, 24, 20) {
            close_win(index);
        } else if inside(x, y, w.x + w.w - 86, w.y + 4, 24, 20) {
            toggle_max(index);
        } else if inside(x, y, w.x + w.w - 58, w.y + 4, 24, 20) {
            WINS[index].min = true;
        } else if !w.max && w.app != App::Gfx && inside(x, y, w.x + w.w - 14, w.y + w.h - 14, 14, 14) {
            RESIZE = Some(index);
        } else if y < w.y + TITLE {
            DRAG = Some((index, x - w.x, y - w.y));
        } else {
            let (cx, cy, cw, ch) = content(&w);
            match w.app {
                App::Files => {
                    click_files(cx, cy, cw, ch, double)
                }
                App::Software => click_software(cx, cy, cw, ch),
                App::Network => click_network(cx, cy),
                App::Browser => click_browser(cx, cy, cw, ch),
                App::Editor => {
                    if hover(cx + cw - 88, cy + ch - 26, 80, 22) {
                        editor_save();
                    }
                }
                _ => {}
            }
        }
        return;
    }
    for (i, app) in APPS.iter().enumerate() {
        let (ix, iy) = icon_pos(i);
        if inside(x, y, ix - 8, iy - 4, 72, 84) {
            if double {
                open_app(*app);
            } else {
                ICON_DRAG = Some((i, x - ix, y - iy));
            }
        }
    }
    DIRTY = true;
}

unsafe fn poll_mouse() {
    if IN_POLL {
        return;
    }
    IN_POLL = true;
    let state = if pv::present() {
        pv::call(12, 0, 0, 0, 0)
    } else {
        crate::keyboard::poll_ps2();
        let (mx, my, buttons) = crate::keyboard::mouse_state();
        (buttons as i64 & 0xFF) | (mx as i64) << 8 | (my as i64) << 24
    };
    let clock = _rdtsc();
    let (buttons, x, y, wheel) = ((state & 0xFF) as u8, ((state >> 8) & 0xFFFF) as i32, ((state >> 24) & 0xFFFF) as i32, (state >> 40) as u8 as i8);
    if x != MX || y != MY {
        MX = x;
        MY = y;
        if let Some((index, dx, dy)) = DRAG {
            WINS[index].x = (x - dx).clamp(-WINS[index].w + 80, SW - 80);
            WINS[index].y = (y - dy).clamp(0, SH - BAR - TITLE);
            DIRTY = true;
        }
        if let Some((icon, dx, dy)) = ICON_DRAG {
            ICON_POS[icon].0 = (x - dx).clamp(0, SW - 72);
            ICON_POS[icon].1 = (y - dy).clamp(0, SH - BAR - 84);
            DIRTY = true;
        }
        if let Some(index) = RESIZE {
            let w = WINS[index];
            WINS[index].w = (x - w.x).clamp(240, SW);
            WINS[index].h = (y - w.y).clamp(160, SH - BAR);
            DIRTY = true;
        }
        // Moving the pointer only blits the cursor; hover changes are picked up by the
        // periodic refresh in 	ick.
    }
    if buttons & 1 != 0 && BUTTONS & 1 == 0 && clock.wrapping_sub(RELEASED_AT) > 40 * CYCLES_PER_MS {
        let now = _rdtsc();
        let double = now.wrapping_sub(LAST_CLICK) < 500 * CYCLES_PER_MS && (MX - LAST_CLICK_AT.0).abs() < 6 && (MY - LAST_CLICK_AT.1).abs() < 6;
        LAST_CLICK = now;
        LAST_CLICK_AT = (MX, MY);
        BUTTONS = buttons;
        on_press(double);
    }
    if buttons & 1 == 0 && BUTTONS & 1 != 0 {
        if RESIZE.is_some_and(|index| WINS[index].app == App::Terminal) && !exec::active() {
            size();
        }
        DRAG = None;
        ICON_DRAG = None;
        RESIZE = None;
        RELEASED_AT = clock;
    }
    BUTTONS = buttons;
    if wheel != 0 {
        if let Some(index) = window_at(MX, MY) {
            match WINS[index].app {
                App::Files => FILE_SCROLL = (FILE_SCROLL - wheel as i32).clamp(0, (ROW_COUNT as i32 - 4).max(0)),
                App::Software => SOFT_SCROLL = (SOFT_SCROLL - wheel as i32).max(0),
                App::Browser => BROWSE_SCROLL = (BROWSE_SCROLL as i32 - wheel as i32 * 3).clamp(0, BROWSE_LINES.saturating_sub(1) as i32) as usize,
                _ => {}
            }
            DIRTY = true;
        }
    }
    gfx_pointer(buttons, wheel);
    web_pointer(buttons, wheel);
    IN_POLL = false;
}

/// Opens or resizes the window a program draws into (see gfx.rs).
pub unsafe fn gfx_window(width: i32, height: i32) {
    let (window_width, window_height) = (width + 2, height + TITLE + 1);
    if let Some(index) = find_open(App::Gfx) {
        WINS[index].w = window_width;
        WINS[index].h = window_height;
        WINS[index].max = false;
        WINS[index].min = false;
        raise(index);
    } else if let Some(slot) = (0..8).find(|&i| !WINS[i].open) {
        let x = ((SW - window_width) / 2).max(0);
        let y = ((SH - BAR - window_height) / 2).max(0);
        WINS[slot] = Win { open: true, min: false, max: false, restore: (0, 0, 0, 0), app: App::Gfx, x, y, w: window_width, h: window_height };
        Z[ZN] = slot as u8;
        ZN += 1;
        raise(slot);
    }
    DIRTY = true;
}

pub unsafe fn gfx_window_close() {
    if let Some(index) = find_open(App::Gfx) {
        remove_win(index);
    }
}

pub unsafe fn gfx_update() {
    DIRTY = true;
}

/// True while the program's window is the one keystrokes go to.
pub unsafe fn gfx_focused() -> bool {
    ZN > 0 && {
        let top = WINS[Z[ZN - 1] as usize];
        top.app == App::Gfx && top.open && !top.min
    }
}

unsafe fn draw_gfx(cx: i32, cy: i32, cw: i32, ch: i32) {
    rect(cx, cy, cw, ch, 0x0000_0000);
    if !gfx::is_open() {
        return;
    }
    let (width, height) = gfx::size();
    let pixels = gfx::pixels();
    let columns = (width as i32).min(cw);
    for row in 0..(height as i32).min(ch) {
        let y = cy + row;
        let x0 = cx.max(0);
        let count = (columns - (x0 - cx)).min(SW - x0);
        if y < 0 || y >= SH || count <= 0 {
            continue;
        }
        core::ptr::copy_nonoverlapping(pixels.add(row as usize * width + (x0 - cx) as usize), back().add((y * SW + x0) as usize), count as usize);
    }
}

static mut GFX_PREVIOUS: u8 = 0;
static mut GFX_DOWN: u8 = 0;
static mut GFX_LAST: (i32, i32) = (-1, -1);

/// Turns pointer movement, buttons and the wheel over a program's window into events for it.
unsafe fn gfx_pointer(buttons: u8, wheel: i8) {
    let pressed = buttons & !GFX_PREVIOUS & 3;
    GFX_PREVIOUS = buttons & 3;
    let Some(index) = find_open(App::Gfx).filter(|_| gfx::is_open()) else {
        GFX_DOWN = 0;
        return;
    };
    let window = WINS[index];
    let (cx, cy, _, _) = content(&window);
    let (width, height) = gfx::size();
    let (x, y) = (MX - cx, MY - cy);
    let over = !window.min && x >= 0 && y >= 0 && (x as usize) < width && (y as usize) < height && window_at(MX, MY) == Some(index);
    let (x, y) = (x.clamp(0, width as i32 - 1), y.clamp(0, height as i32 - 1));
    if (over || GFX_DOWN != 0) && (MX, MY) != GFX_LAST {
        GFX_LAST = (MX, MY);
        gfx::push(gfx::Event { kind: gfx::MOTION, x, y, value: 0 });
    }
    for (bit, button) in [(1u8, 1u32), (2u8, 3u32)] {
        if pressed & bit != 0 && over {
            GFX_DOWN |= bit;
            gfx::push(gfx::Event { kind: gfx::BUTTON, x, y, value: button | 0x100 });
        } else if buttons & bit == 0 && GFX_DOWN & bit != 0 {
            GFX_DOWN &= !bit;
            gfx::push(gfx::Event { kind: gfx::BUTTON, x, y, value: button });
        }
    }
    if wheel != 0 && over {
        let button = if wheel > 0 { 4 } else { 5 };
        for _ in 0..wheel.unsigned_abs().min(8) {
            gfx::push(gfx::Event { kind: gfx::BUTTON, x, y, value: button | 0x100 });
            gfx::push(gfx::Event { kind: gfx::BUTTON, x, y, value: button });
        }
    }
}

/// Keyboard routing. Returns true when the focused app consumed the key; false hands it to
/// the shell.
static mut PASTE: [u8; 4096] = [0; 4096];
static mut PASTE_LEN: usize = 0;
static mut PASTE_POS: usize = 0;

/// Ctrl+V in the terminal: loads the host clipboard into a queue that the shell's input
/// loop drains as if the text had been typed.
unsafe fn paste_start() {
    clip_pull_host();
    let mut len = 0usize;
    for i in 0..CLIP_LEN {
        let byte = CLIPBOARD[i];
        let byte = match byte {
            b'\n' => b'\n',
            b'\t' => b' ',
            32..=126 => byte,
            _ => continue,
        };
        if len == PASTE.len() {
            break;
        }
        PASTE[len] = byte;
        len += 1;
    }
    PASTE_LEN = len;
    PASTE_POS = 0;
}

/// The next pasted byte, if a paste is still being delivered.
pub unsafe fn paste_next() -> Option<u8> {
    if PASTE_POS < PASTE_LEN {
        PASTE_POS += 1;
        return Some(PASTE[PASTE_POS - 1]);
    }
    None
}

/// True while pasted text is still being delivered to a program.
pub unsafe fn paste_pending() -> bool {
    PASTE_POS < PASTE_LEN
}

pub unsafe fn key(byte: u8) -> bool {
    if !READY || ZN == 0 {
        return false;
    }
    let focused = WINS[Z[ZN - 1] as usize];
    if focused.min {
        return false;
    }
    match focused.app {
        App::Terminal => {
            if byte == 0x16 && !exec::active() {
                paste_start();
                true
            } else {
                false
            }
        }
        App::Software => {
            key_software(byte);
            DIRTY = true;
            true
        }
        App::Editor => {
            key_editor(byte);
            true
        }
        App::Browser => {
            key_browser(byte);
            true
        }
        App::Gfx => false,
        App::Files => {
            if byte == 8 && FILE_DIR_LEN > 1 {
                let dir = file_dir().as_bytes();
                FILE_DIR_LEN = dir.iter().rposition(|b| *b == b'/').unwrap_or(0).max(1);
                FILE_SEL = -1;
                DIRTY = true;
            }
            true
        }
        _ => true,
    }
}

// ---------------------------------------------------------------- frame loop

const ARROW: [&str; 17] = [
    "X", "XX", "XOX", "XOOX", "XOOOX", "XOOOOX", "XOOOOOX", "XOOOOOOX", "XOOOOOOOX", "XOOOOOXXXX", "XOOXOOX", "XOX XOOX",
    "XX  XOOX", "X    XOOX", "     XOOX", "      XOOX", "       XX",
];

unsafe fn blit(x0: i32, y0: i32, w: i32, h: i32) {
    if FB.is_null() {
        return;
    }
    let (xa, ya) = (x0.max(0), y0.max(0));
    let (xb, yb) = ((x0 + w).min(SW), (y0 + h).min(SH));
    let mut y = ya;
    while y < yb {
        core::ptr::copy_nonoverlapping(back().add((y * SW + xa) as usize), FB.add((y * STRIDE + xa) as usize), (xb - xa) as usize);
        y += 1;
    }
}

unsafe fn draw_cursor() {
    if FB.is_null() {
        return;
    }
    for (r, row) in ARROW.iter().enumerate() {
        for (c, ch) in row.bytes().enumerate() {
            let (x, y) = (MX + c as i32, MY + r as i32);
            if x < SW && y < SH && ch != b' ' {
                *FB.add((y * STRIDE + x) as usize) = if ch == b'X' { 0x0000_0000 } else { 0x00FF_FFFF };
            }
        }
    }
}

/// Polls the mouse, redraws the scene if needed, and moves the pointer. Rate limited.
pub unsafe fn tick(force: bool) {
    if !READY {
        return;
    }
    let now = _rdtsc();
    if !force && now.wrapping_sub(LAST_TICK) < 10 * CYCLES_PER_MS {
        return;
    }
    LAST_TICK = now;
    poll_mouse();
    web_poll(now);
    if now.wrapping_sub(LAST_HOVER) > 100 * CYCLES_PER_MS {
        LAST_HOVER = now;
        // Hover feedback only needs a redraw when the pointer actually moved; a stationary
        // scene changing under the pointer sets DIRTY through its own path. Redrawing the
        // whole scene 10x a second regardless wasted most of the frame budget.
        if MX != HOVER_MX || MY != HOVER_MY {
            HOVER_MX = MX;
            HOVER_MY = MY;
            DIRTY = true;
        }
    }
    if now.wrapping_sub(LAST_SECOND) > 1000 * CYCLES_PER_MS {
        LAST_SECOND = now;
        let (total, used, _) = memory_numbers();
        let mut i = 0;
        while i < 59 {
            HISTORY[i] = HISTORY[i + 1];
            i += 1;
        }
        HISTORY[59] = (used * 100 / total.max(1)) as u8;
        if (0..ZN).any(|i| WINS[Z[i] as usize].app == App::Monitor && WINS[Z[i] as usize].open && !WINS[Z[i] as usize].min) {
            DIRTY = true;
        }
    }
    // Text carets blink at 2 Hz; redraw when the phase flips while a caret-owning window is
    // focused. This replaces the redraws the old unconditional hover dirty used to provide.
    if ZN > 0 {
        let focused = WINS[Z[ZN - 1] as usize];
        if matches!(focused.app, App::Terminal | App::Editor | App::Browser) && focused.open && !focused.min {
            let phase = (uptime_ms() / 500) % 2 == 0;
            if phase != BLINK_PHASE {
                BLINK_PHASE = phase;
                DIRTY = true;
            }
        }
    }
    if DIRTY {
        DIRTY = false;
        draw_scene();
        blit(0, 0, SW, SH);
        draw_cursor();
        SHOWN_X = MX;
        SHOWN_Y = MY;
    } else if MX != SHOWN_X || MY != SHOWN_Y {
        blit(SHOWN_X, SHOWN_Y, 12, 18);
        draw_cursor();
        SHOWN_X = MX;
        SHOWN_Y = MY;
    }
    if LOAD_PENDING && !DIRTY {
        LOAD_PENDING = false;
        browser_fetch();
    }
}
