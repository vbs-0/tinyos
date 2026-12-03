//! A software rasteriser for the display list: rectangles, bitmap-font text and images, clipped to
//! a rectangle on a canvas of `0x00RRGGBB` pixels.

use crate::layout::{cell_width, Item, Layout};
use crate::Resources;
use font8x8::legacy::BASIC_LEGACY;

pub struct Canvas<'a> {
    pub pixels: &'a mut [u32],
    pub width: usize,
    pub height: usize,
}

struct Clip {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

impl Canvas<'_> {
    pub fn fill(&mut self, color: u32) {
        self.pixels.fill(color & 0x00ff_ffff);
    }

    fn whole(&self) -> Clip {
        Clip { x0: 0, y0: 0, x1: self.width as i32, y1: (self.pixels.len() / self.width.max(1)) as i32 }
    }

    /// Fills a rectangle, clipped to the canvas. `color` is `0xAARRGGBB`.
    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        let clip = self.whole();
        self.rect(&clip, x, y, w, h, color);
    }

    /// Draws a line of text with the built-in font and returns its width in pixels.
    pub fn draw_text(&mut self, x: i32, y: i32, string: &str, size: i32, color: u32) -> i32 {
        let clip = self.whole();
        text(self, &clip, x, y, string, size, color, false, false, false, false);
        string.chars().count() as i32 * cell_width(size)
    }

    fn put(&mut self, clip: &Clip, x: i32, y: i32, color: u32) {
        if x < clip.x0 || y < clip.y0 || x >= clip.x1 || y >= clip.y1 {
            return;
        }
        let at = y as usize * self.width + x as usize;
        let alpha = color >> 24;
        if alpha == 0xff {
            self.pixels[at] = color & 0x00ff_ffff;
        } else if alpha != 0 {
            let old = self.pixels[at];
            let mix = |shift: u32| {
                let (new, old) = ((color >> shift) & 0xff, (old >> shift) & 0xff);
                ((new * alpha + old * (255 - alpha)) / 255) << shift
            };
            self.pixels[at] = mix(16) | mix(8) | mix(0);
        }
    }

    fn rect(&mut self, clip: &Clip, x: i32, y: i32, w: i32, h: i32, color: u32) {
        if color >> 24 == 0 {
            return;
        }
        let (x0, y0, x1, y1) = (x.max(clip.x0), y.max(clip.y0), (x + w).min(clip.x1), (y + h).min(clip.y1));
        for row in y0..y1 {
            for col in x0..x1 {
                self.put(clip, col, row, color);
            }
        }
    }
}

/// Maps a character to one the built-in ASCII font has.
fn fold(c: char) -> char {
    match c {
        ' '..='~' => c,
        '\u{a0}' | '\u{2002}' | '\u{2003}' | '\u{2009}' => ' ',
        '\u{2018}' | '\u{2019}' | '\u{b4}' => '\'',
        '\u{201c}' | '\u{201d}' => '"',
        '\u{2013}' | '\u{2014}' | '\u{2212}' => '-',
        '\u{2026}' => '.',
        '\u{2022}' | '\u{b7}' | '\u{25cf}' => '*',
        '\u{ab}' | '\u{2039}' => '<',
        '\u{bb}' | '\u{203a}' => '>',
        '\u{d7}' => 'x',
        '\u{a9}' => 'c',
        '\u{e0}'..='\u{e5}' => 'a',
        '\u{e8}'..='\u{eb}' => 'e',
        '\u{ec}'..='\u{ef}' => 'i',
        '\u{f2}'..='\u{f6}' => 'o',
        '\u{f9}'..='\u{fc}' => 'u',
        '\u{e7}' => 'c',
        '\u{f1}' => 'n',
        '\u{c0}'..='\u{c5}' => 'A',
        '\u{c8}'..='\u{cb}' => 'E',
        '\u{d6}' => 'O',
        '\u{dc}' => 'U',
        _ => '?',
    }
}

#[allow(clippy::too_many_arguments)]
fn text(canvas: &mut Canvas, clip: &Clip, x: i32, y: i32, text: &str, size: i32, color: u32, bold: bool, italic: bool, underline: bool, strike: bool) {
    let cw = cell_width(size);
    let mut cell_x = x;
    for c in text.chars() {
        let glyph = &BASIC_LEGACY[fold(c) as usize & 0x7f];
        if cell_x + cw + size / 4 >= clip.x0 && cell_x < clip.x1 {
            for row in 0..size {
                let bits = glyph[(row * 8 / size) as usize];
                if bits == 0 {
                    continue;
                }
                let shift = if italic { (size - 1 - row) / 4 } else { 0 };
                for col in 0..cw {
                    if bits >> (col * 8 / cw) & 1 != 0 {
                        canvas.put(clip, cell_x + col + shift, y + row, color);
                        if bold {
                            canvas.put(clip, cell_x + col + shift + 1, y + row, color);
                        }
                    }
                }
            }
        }
        cell_x += cw;
    }
    let width = cell_x - x;
    let thickness = (size / 14).max(1);
    if underline {
        canvas.rect(clip, x, y + size - thickness - 1, width, thickness, color);
    }
    if strike {
        canvas.rect(clip, x, y + size / 2, width, thickness, color);
    }
}

/// Paints the page into the rectangle `(ox, oy, w, h)` of the canvas, `scroll` pixels down the document.
pub fn paint(layout: &Layout, canvas: &mut Canvas, ox: i32, oy: i32, w: i32, h: i32, scroll: i32, res: &dyn Resources, fonts: &crate::text::FontBook) {
    let clip = Clip { x0: ox.max(0), y0: oy.max(0), x1: (ox + w).min(canvas.width as i32), y1: (oy + h).min(canvas.height as i32) };
    canvas.rect(&clip, ox, oy, w, h, layout.background);
    let shift = oy - scroll;
    let visible = |y: i32, height: i32| y + shift + height >= clip.y0 && y + shift < clip.y1;
    for item in &layout.items {
        match item {
            Item::Rect { x, y, w, h, color } => {
                if visible(*y, *h) {
                    canvas.rect(&clip, ox + x, y + shift, *w, *h, *color);
                }
            }
            Item::Text { x, y, text: t, size, color, bold, italic, mono, underline, strike } => {
                if visible(*y, *size) {
                    if fonts.has_fonts() {
                        text_tt(canvas, &clip, ox + x, y + shift, t, *size, *color, *bold, *italic, *mono, *underline, *strike, fonts);
                    } else {
                        text(canvas, &clip, ox + x, y + shift, t, *size, *color, *bold, *italic, *underline, *strike);
                    }
                }
            }
            Item::Image { x, y, w, h, src, alt } => {
                if !visible(*y, *h) {
                    continue;
                }
                let (left, top) = (ox + x, y + shift);
                if let Some((iw, ih, pixels)) = res.image(src) {
                    // Nearest-neighbour scaling by Bresenham stepping: the source position
                    // advances with adds and compares instead of two divisions per pixel, and
                    // the sequence is exactly floor(pos * src / dst) — proven equivalent to the
                    // division form — so the output pixels are unchanged.
                    let (dw, dh) = ((*w).max(1), (*h).max(1));
                    let (xstep, xrem) = (iw / dw, iw % dw);
                    let (ystep, yrem) = (ih / dh, ih % dh);
                    let (mut sy, mut yerr) = (0, 0);
                    for row in 0..*h {
                        let (mut sx, mut xerr) = (0, 0);
                        let row_base = sy.min(ih - 1) * iw;
                        for col in 0..*w {
                            canvas.put(&clip, left + col, top + row, pixels[(row_base + sx.min(iw - 1)) as usize]);
                            sx += xstep;
                            xerr += xrem;
                            if xerr >= dw {
                                sx += 1;
                                xerr -= dw;
                            }
                        }
                        sy += ystep;
                        yerr += yrem;
                        if yerr >= dh {
                            sy += 1;
                            yerr -= dh;
                        }
                    }
                } else {
                    canvas.rect(&clip, left, top, *w, *h, 0xffec_ecec);
                    for (rx, ry, rw, rh) in [(left, top, *w, 1), (left, top + h - 1, *w, 1), (left, top, 1, *h), (left + w - 1, top, 1, *h)] {
                        canvas.rect(&clip, rx, ry, rw, rh, 0xffb4_b4b4);
                    }
                    if !alt.is_empty() && *h >= 12 {
                        text(canvas, &clip, left + 3, top + 3, alt, 12.min(*h - 6).max(8), 0xff70_7070, false, false, false, false);
                    }
                }
            }
        }
    }
}


/// Text drawn with the installed TrueType fonts: per-glyph coverage bitmaps alpha-blended onto
/// the canvas. `y` is the top of the em box, matching how layout positions text, so the baseline
/// sits `ascent` below it. Italic is a shear; underline and strike are plain bars.
#[allow(clippy::too_many_arguments)]
fn text_tt(canvas: &mut Canvas, clip: &Clip, x: i32, y: i32, t: &str, size: i32, color: u32, bold: bool, italic: bool, mono: bool, underline: bool, strike: bool, fonts: &crate::text::FontBook) {
    let face = crate::text::Face::pick(bold, mono);
    let Some((ascent, descent, _)) = fonts.vertical(size, face) else {
        return;
    };
    let baseline = y + ascent;
    let em = ascent - descent;
    let mut pen = x;
    for c in t.chars() {
        if let Some((xmin, ymin, gw, gh, bitmap, advance)) = fonts.rasterize_glyph(c, size, face) {
            let top = baseline - ymin - gh as i32;
            let left = pen + xmin;
            for row in 0..gh as i32 {
                let shear = if italic { (em / 2 - row) / 4 } else { 0 };
                for col in 0..gw as i32 {
                    let cov = bitmap[(row * gw as i32 + col) as usize] as u32;
                    if cov == 0 {
                        continue;
                    }
                    let (px_, py_) = (left + col + shear, top + row);
                    if px_ < clip.x0 || px_ >= clip.x1 || py_ < clip.y0 || py_ >= clip.y1 {
                        continue;
                    }
                    let idx = py_ as usize * canvas.width + px_ as usize;
                    if idx < canvas.pixels.len() {
                        canvas.pixels[idx] = blend(canvas.pixels[idx], color, cov);
                    }
                }
            }
            pen += (advance + 0.5) as i32;
        } else {
            pen += (size + 1) / 2;
        }
    }
    if underline {
        canvas.rect(clip, x, baseline + 1, pen - x, (size / 10).max(1), color);
    }
    if strike {
        canvas.rect(clip, x, y + em / 2, pen - x, (size / 12).max(1), color);
    }
}

/// `src` at `cov`/255 coverage over the pixel already there, both 0xAARRGGBB.
fn blend(dst: u32, src: u32, cov: u32) -> u32 {
    if cov >= 255 {
        return 0xff00_0000 | (src & 0x00ff_ffff);
    }
    let inv = 255 - cov;
    let ch = |shift: u32| {
        let s = (src >> shift) & 0xff;
        let d = (dst >> shift) & 0xff;
        (s * cov + d * inv + 127) / 255
    };
    0xff00_0000 | (ch(16) << 16) | (ch(8) << 8) | ch(0)
}
