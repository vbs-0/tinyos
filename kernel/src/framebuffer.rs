//! Framebuffer ownership after boot services exit.
//!
//! M1 proves the GOP path: capture the mode before `ExitBootServices`, then write pixels
//! through the linear framebuffer. Text rendering and a scrolling console arrive with the
//! GUI font work (M4).

use crate::serial;
use crate::uefi::GopInfo;

static mut FB: Option<GopInfo> = None;

pub unsafe fn init(info: GopInfo) {
    FB = Some(info);
    serial::write_str("fb: ");
    serial::write_dec(info.width as u64);
    serial::write_str("x");
    serial::write_dec(info.height as u64);
    serial::write_str(" at ");
    serial::write_hex(info.base);
    serial::write_str(", ");
    serial::write_dec(info.size / (1024 * 1024));
    serial::write_str(" MiB\n");
}

pub unsafe fn info() -> Option<GopInfo> {
    FB
}

pub unsafe fn fill_rect(x0: u32, y0: u32, width: u32, height: u32, color: u32) {
    if let Some(fb) = FB {
        let pixels = fb.base as *mut u32;
        let mut y = y0;
        while y < y0 + height && y < fb.height {
            let row = pixels.add((y * fb.stride) as usize);
            let mut x = x0;
            while x < x0 + width && x < fb.width {
                core::ptr::write_volatile(row.add(x as usize), color);
                x += 1;
            }
            y += 1;
        }
    }
}

pub unsafe fn clear(color: u32) {
    if let Some(fb) = FB {
        fill_rect(0, 0, fb.width, fb.height, color);
    }
}

/// Eight vertical color bars; proves pixel writes and the stride.
pub unsafe fn test_pattern() {
    if let Some(fb) = FB {
        let colors = [
            0x00FF_0000u32,
            0x0000_FF00,
            0x0000_00FF,
            0x00FF_FF00,
            0x00FF_00FF,
            0x0000_FFFF,
            0x00FF_FFFF,
            0x0000_0000,
        ];
        let bar_width = fb.width / colors.len() as u32;
        let mut index = 0usize;
        while index < colors.len() {
            let x0 = index as u32 * bar_width;
            let width = if index == colors.len() - 1 {
                fb.width - x0
            } else {
                bar_width
            };
            fill_rect(x0, 0, width, fb.height, colors[index]);
            index += 1;
        }
        serial::write_str("fb: test pattern drawn\n");
    }
}

/// Moves the rows `y0 + dy .. y0 + height` up to `y0` and clears the exposed bottom rows.
pub unsafe fn scroll_up(y0: u32, height: u32, dy: u32, background: u32) {
    if let Some(fb) = FB {
        let pixels = fb.base as *mut u32;
        let row_words = fb.stride as usize;
        let mut y = y0;
        while y + dy < y0 + height && y + dy < fb.height {
            core::ptr::copy(pixels.add((y + dy) as usize * row_words), pixels.add(y as usize * row_words), fb.width as usize);
            y += 1;
        }
        fill_rect(0, y, fb.width, (y0 + height).saturating_sub(y), background);
    }
}