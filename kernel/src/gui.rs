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

static mut PANELS: [(u32, u32, u32, u32); 4] = [(0, 0, 0, 0); 4];
static mut BOOT_FRAMES: u64 = 0;
static mut LAST_REFRESH: u64 = 0;
static mut BOOT_TSC: u64 = 0;

struct Line {
    data: [u8; 64],
    length: usize,
}

impl core::fmt::Write for Line {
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

unsafe fn row(panel: usize, line: usize, color: u32, args: core::fmt::Arguments) {
    use core::fmt::Write;
    let mut text = Line { data: [0; 64], length: 0 };
    let _ = text.write_fmt(args);
    let (x, y, _, _) = PANELS[panel];
    draw_text(x + 14, y + 40 + line as u32 * 22, &text.data[..text.length], 2, color);
}

unsafe fn clear_body(panel: usize) {
    let (x, y, width, height) = PANELS[panel];
    framebuffer::fill_rect(x + 4, y + 36, width - 8, height - 40, PANEL);
}

pub unsafe fn init(info: GopInfo) {
    WIDTH = info.width;
    HEIGHT = info.height;
    BOOT_FRAMES = memory::free_frames();
    BOOT_TSC = core::arch::x86_64::_rdtsc();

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
        PANELS[index] = (x, y, panel_width, panel_height);
        index += 1;
    }

    CONSOLE_TOP = HEIGHT - 200;
    framebuffer::fill_rect(0, CONSOLE_TOP, WIDTH, 200, CONSOLE_BG);
    framebuffer::fill_rect(0, CONSOLE_TOP, WIDTH, 2, BORDER);
    draw_text(16, CONSOLE_TOP + 8, b"CONSOLE", 2, ACCENT);
    CONSOLE_X = 16;
    CONSOLE_Y = CONSOLE_TOP + 34;
    refresh();
}

/// Redraws the live contents of the four panels.
pub unsafe fn refresh() {
    if WIDTH == 0 {
        return;
    }
    for panel in 0..4 {
        clear_body(panel);
    }

    // File manager: root, then /bin.
    let mut line = 0usize;
    row(0, line, ACCENT, format_args!("/"));
    line += 1;
    crate::fs::list_dir("/", |name, is_dir| {
        if line < 6 {
            row(0, line, TEXT, format_args!("  {}{}", name, if is_dir { "/" } else { "" }));
            line += 1;
        }
    });
    row(0, line, ACCENT, format_args!("/BIN"));
    line += 1;
    let mut shown = 0usize;
    let mut total = 0usize;
    crate::fs::list_dir("/bin", |name, _| {
        total += 1;
        if line < 10 {
            row(0, line, TEXT, format_args!("  {}", name));
            line += 1;
            shown += 1;
        }
    });
    if total > shown {
        row(0, 9, ACCENT, format_args!("  +{} MORE", total - shown));
    }

    // Task manager.
    row(1, 0, ACCENT, format_args!("PID NAME           STATE"));
    row(1, 1, TEXT, format_args!("1   SH             RUN"));
    let child = crate::exec::name();
    if !child.is_empty() {
        row(1, 2, TEXT, format_args!("2   {:<14} RUN", core::str::from_utf8(child).unwrap_or("?")));
    }
    row(1, 4, TEXT, format_args!("TASKS {}", if child.is_empty() { 1 } else { 2 }));

    // Monitor.
    BOOT_FRAMES = BOOT_FRAMES.max(memory::free_frames());
    let free_mb = memory::free_frames() * 4 / 1024;
    let boot_mb = BOOT_FRAMES * 4 / 1024;
    let uptime = core::arch::x86_64::_rdtsc().wrapping_sub(BOOT_TSC) / 2_000_000_000;
    row(2, 0, TEXT, format_args!("RAM FREE   {} M", free_mb));
    row(2, 1, TEXT, format_args!("KERNEL     {} M  PAGES {} M", crate::memory::image_bytes() / 1048576, boot_mb.saturating_sub(free_mb)));
    row(2, 2, TEXT, format_args!("STORE FREE {} K", crate::fs::arena_free() / 1024));
    row(2, 3, TEXT, format_args!("UPTIME     {}:{:02}:{:02}", uptime / 3600, uptime / 60 % 60, uptime % 60));
    row(2, 4, TEXT, format_args!("PACKAGES   {}", crate::apk::package_count()));

    // Network.
    if crate::net::is_host() {
        row(3, 0, ACCENT, format_args!("LINK UP (HOST SOCKETS)"));
        row(3, 1, TEXT, format_args!("EMULATOR NAT, NO NIC"));
        row(3, 3, TEXT, format_args!("MIRROR DL-CDN.ALPINELINUX.ORG"));
        return;
    }
    match crate::net::ip() {
        Some(ip) => {
            row(3, 0, ACCENT, format_args!("LINK UP"));
            row(3, 1, TEXT, format_args!("IP  {}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]));
        }
        None => row(3, 0, TEXT, format_args!("NO LINK")),
    }
    let mac = crate::virtio_net::MAC;
    row(3, 2, TEXT, format_args!("MAC {:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}", mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]));
    row(3, 3, TEXT, format_args!("MIRROR DL-CDN.ALPINELINUX.ORG"));
}

/// Refreshes at most about once per second (TSC based; syscalls run with timers masked).
pub unsafe fn refresh_if_due(force: bool) {
    let now = core::arch::x86_64::_rdtsc();
    if force || now.wrapping_sub(LAST_REFRESH) > 2_000_000_000 {
        LAST_REFRESH = now;
        refresh();
    }
}
pub unsafe fn console_write(bytes: &[u8]) {
    if WIDTH == 0 {
        return;
    }
    for &byte in bytes {
        if byte == b'\n' {
            CONSOLE_X = 16;
            CONSOLE_Y += 18;
        } else if byte == 8 {
            if CONSOLE_X >= 28 {
                CONSOLE_X -= 12;
                framebuffer::fill_rect(CONSOLE_X, CONSOLE_Y, 12, 14, CONSOLE_BG);
            }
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
