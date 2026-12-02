//! Framebuffer desktop: top bar, four panels and a live console.
//!
//! Display-only for now; input devices arrive with the GUI milestone's second step.

use crate::font;
use crate::framebuffer;
use crate::memory;
use crate::uefi::GopInfo;

const BACKGROUND: u32 = 0x0010_1820;
const PANEL: u32 = 0x0018_2434;
const BORDER: u32 = 0x0030_5068;
const TEXT: u32 = 0x00E0_E8F0;
const ACCENT: u32 = 0x0040_C080;
const CONSOLE_BG: u32 = 0x0008_1018;

static mut WIDTH: u32 = 0;
static mut HEIGHT: u32 = 0;
static mut CONSOLE_X: u32 = 0;
static mut CONSOLE_Y: u32 = 0;
static mut CONSOLE_TOP: u32 = 0;

pub unsafe fn draw_text(x: u32, y: u32, text: &[u8], scale: u32, color: u32) {
    let mut cursor = x;
    for &byte in text {
        if let Some(rows) = font::glyph(byte) {
            let mut row = 0usize;
            while row < 7 {
                let line = rows[row].as_bytes();
                let mut column = 0usize;
                while column < 5 {
                    if line[column] == b'#' {
                        framebuffer::fill_rect(
                            cursor + column as u32 * scale,
                            y + row as u32 * scale,
                            scale,
                            scale,
                            color,
                        );
                    }
                    column += 1;
                }
                row += 1;
            }
        }
        cursor += 6 * scale;
    }
}

unsafe fn draw_dec(x: u32, y: u32, mut value: u64, scale: u32, color: u32) {
    let mut digits = [b'0'; 20];
    let mut index = digits.len();
    if value == 0 {
        index -= 1;
    }
    while value > 0 {
        index -= 1;
        digits[index] = b'0' + (value % 10) as u8;
        value /= 10;
    }
    draw_text(x, y, &digits[index..], scale, color);
}

unsafe fn panel(x: u32, y: u32, width: u32, height: u32, title: &[u8]) {
    framebuffer::fill_rect(x, y, width, height, PANEL);
    framebuffer::fill_rect(x, y, width, 2, BORDER);
    framebuffer::fill_rect(x, y + height - 2, width, 2, BORDER);
    framebuffer::fill_rect(x, y, 2, height, BORDER);
    framebuffer::fill_rect(x + width - 2, y, 2, height, BORDER);
    draw_text(x + 14, y + 12, title, 2, ACCENT);
}

pub unsafe fn init(info: GopInfo) {
    WIDTH = info.width;
    HEIGHT = info.height;

    framebuffer::clear(BACKGROUND);
    framebuffer::fill_rect(0, 0, WIDTH, 30, 0x0020_3040);
    draw_text(16, 8, b"TINYOS", 2, TEXT);
    draw_text(WIDTH - 150, 8, b"1280X800", 2, ACCENT);

    let margin = 32u32;
    let gap = 16u32;
    let panel_width = (WIDTH - 2 * margin - gap) / 2;
    let panel_height = (HEIGHT - 30 - 220 - 2 * gap) / 2;

    let titles: [&[u8]; 4] = [b"FILE MANAGER", b"TASK MANAGER", b"MONITOR", b"NETWORK"];
    let mut index = 0usize;
    while index < 4 {
        let column = index % 2;
        let row = index / 2;
        let x = margin + column as u32 * (panel_width + gap);
        let y = 30 + gap + row as u32 * (panel_height + gap);
        panel(x, y, panel_width, panel_height, titles[index]);
        index += 1;
    }

    // File manager contents.
    let file_x = margin + 14;
    let file_y = 30 + gap + 48;
    draw_text(file_x, file_y, b"/README", 2, TEXT);
    draw_text(file_x, file_y + 22, b"/ETC/MOTD", 2, TEXT);
    draw_text(file_x, file_y + 44, b"/BIN", 2, TEXT);

    // Task manager.
    let task_x = margin + panel_width + gap + 14;
    draw_text(task_x, file_y, b"PID 1  SH  RUN", 2, TEXT);

    // Monitor: live free memory.
    let monitor_x = margin + 14;
    let monitor_y = 30 + gap + panel_height + gap + 48;
    draw_text(monitor_x, monitor_y, b"RAM FREE", 2, TEXT);
    draw_dec(monitor_x + 120, monitor_y, memory::free_frames() * 4 / 1024, 2, ACCENT);
    draw_text(monitor_x + 120 + 60, monitor_y, b"M", 2, ACCENT);
    draw_text(monitor_x, monitor_y + 22, b"FRAMES", 2, TEXT);
    draw_dec(monitor_x + 120, monitor_y + 22, memory::free_frames(), 2, ACCENT);

    // Network.
    let network_x = margin + panel_width + gap + 14;
    draw_text(network_x, monitor_y, b"NO LINK", 2, TEXT);

    // Console area.
    CONSOLE_TOP = HEIGHT - 200;
    framebuffer::fill_rect(0, CONSOLE_TOP, WIDTH, 200, CONSOLE_BG);
    framebuffer::fill_rect(0, CONSOLE_TOP, WIDTH, 2, BORDER);
    draw_text(16, CONSOLE_TOP + 8, b"CONSOLE", 2, ACCENT);
    CONSOLE_X = 16;
    CONSOLE_Y = CONSOLE_TOP + 34;
}

pub unsafe fn console_write(bytes: &[u8]) {
    if WIDTH == 0 {
        return;
    }
    for &byte in bytes {
        if byte == b'\n' {
            CONSOLE_X = 16;
            CONSOLE_Y += 18;
        } else if byte == b'\r' {
            CONSOLE_X = 16;
        } else {
            if CONSOLE_X + 12 > WIDTH - 16 {
                CONSOLE_X = 16;
                CONSOLE_Y += 18;
            }
            draw_text(CONSOLE_X, CONSOLE_Y, &[byte], 2, 0x00C0_E0C0);
            CONSOLE_X += 12;
        }
        if CONSOLE_Y > HEIGHT - 24 {
            framebuffer::fill_rect(
                0,
                CONSOLE_TOP + 30,
                WIDTH,
                HEIGHT - CONSOLE_TOP - 30,
                CONSOLE_BG,
            );
            CONSOLE_Y = CONSOLE_TOP + 34;
        }
    }
}
