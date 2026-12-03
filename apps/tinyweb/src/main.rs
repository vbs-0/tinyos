//! `tinyweb <url or file>`: the tinyweb engine in a TinyOS window.
//!
//! A normal Linux/musl program. It reaches TinyOS only through the custom syscalls the kernel offers
//! every program: 504/505 fetch a URL (plain HTTP, or HTTPS through the emulator's host TLS), and
//! 520-523 are the program window (see kernel/src/gfx.rs).

use std::arch::asm;
use std::ffi::CString;
use tinyweb::{url, Canvas, Images, Page, Resources};

const W: usize = 960;
const H: usize = 640;
const TOP: i32 = 30;
const SCROLLBAR: i32 = 10;
const START_PAGE: &str = "<title>tinyweb</title><body style='font-family:sans-serif'><h1>tinyweb</h1>\
<p>The browser engine of TinyOS, written from scratch in Rust.</p>\
<p>Press <b>Ctrl+L</b> or click the address bar, type an address and press Enter.</p>\
<ul><li><a href='http://example.com/'>example.com</a></li>\
<li><a href='https://news.ycombinator.com/'>news.ycombinator.com</a></li>\
<li><a href='https://en.wikipedia.org/wiki/Rust_(programming_language)'>Wikipedia: Rust</a></li></ul>\
<p>Space and b page down and up, the wheel and arrows scroll, Backspace goes back.</p></body>";

unsafe fn syscall(number: usize, a: usize, b: usize, c: usize) -> isize {
    let result: isize;
    asm!("syscall", inlateout("rax") number as isize => result, in("rdi") a, in("rsi") b, in("rdx") c,
         lateout("rcx") _, lateout("r11") _, options(nostack));
    result
}

/// Fetches a URL through the kernel; returns the HTTP status and the body.
fn fetch(address: &str) -> Option<(u16, Vec<u8>)> {
    let c = CString::new(address).ok()?;
    let packed = unsafe { syscall(504, c.as_ptr() as usize, 0, 0) };
    if packed < 0 {
        return None;
    }
    let (status, length) = ((packed >> 32) as u16, (packed & 0xffff_ffff) as usize);
    let mut body = vec![0u8; length];
    let mut done = 0;
    while done < length {
        let got = unsafe { syscall(505, done, body.as_mut_ptr() as usize + done, length - done) };
        if got <= 0 {
            break;
        }
        done += got as usize;
    }
    body.truncate(done);
    Some((status, body))
}

struct Net {
    base: String,
    images: Images,
}

/// Images beyond these are skipped, so one page cannot exhaust the machine.
const MAX_IMAGES: usize = 40;
const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_IMAGE_PIXELS: i64 = 8_000_000;

impl Net {
    /// Fetches the bytes of one image: `data:` inline, `file:` from the disk, HTTP through the kernel.
    fn image_bytes(address: &str) -> Option<Vec<u8>> {
        if let Some(path) = address.strip_prefix("file://") {
            return std::fs::read(path).ok().filter(|b| b.len() <= MAX_IMAGE_BYTES);
        }
        if !address.starts_with("http") {
            return None;
        }
        let (status, body) = fetch(address)?;
        (status == 200 && body.len() <= MAX_IMAGE_BYTES).then_some(body)
    }

    fn load_images(&mut self, page: &Page) {
        let mut pixels: i64 = 0;
        for src in page.image_sources().into_iter().take(MAX_IMAGES) {
            if pixels >= MAX_IMAGE_PIXELS {
                break;
            }
            let address = url::resolve(&self.base, &src);
            self.images.load(&src, || Net::image_bytes(&address));
            if let Some((w, h)) = self.images.image_size(&src) {
                pixels += w as i64 * h as i64;
            }
        }
    }
}

impl Resources for Net {
    fn stylesheet(&mut self, href: &str) -> Option<String> {
        let address = url::resolve(&self.base, href);
        if !address.starts_with("http") {
            return std::fs::read_to_string(address.trim_start_matches("file://")).ok();
        }
        let (status, body) = fetch(&address)?;
        (status == 200 && body.len() < 600_000).then(|| String::from_utf8_lossy(&body).into_owned())
    }
    fn image_size(&mut self, src: &str) -> Option<(i32, i32)> {
        self.images.image_size(src)
    }
    fn image(&self, src: &str) -> Option<(i32, i32, &[u32])> {
        self.images.image(src)
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

struct Browser {
    address: String,
    input: String,
    editing: bool,
    page: Page,
    net: Net,
    scroll: i32,
    history: Vec<String>,
    status: String,
}


/// The DejaVu typefaces baked into the program: regular, bold and monospace, 192 KB together.
/// The engine falls back to its bitmap font if they are absent, but they are always present here.
fn install_fonts(page: &mut Page) {
    use tinyweb::text::Face;
    page.fonts_mut().install(include_bytes!("../fonts/DejaVuSans.ttf") as &'static [u8], Face::Regular);
    page.fonts_mut().install(include_bytes!("../fonts/DejaVuSans-Bold.ttf") as &'static [u8], Face::Bold);
    page.fonts_mut().install(include_bytes!("../fonts/DejaVuSansMono.ttf") as &'static [u8], Face::Mono);
}

impl Browser {
    fn viewport(&self) -> i32 {
        H as i32 - TOP
    }

    fn max_scroll(&self) -> i32 {
        (self.page.height() - self.viewport()).max(0)
    }

    fn scroll_by(&mut self, delta: i32) {
        self.scroll = (self.scroll + delta).clamp(0, self.max_scroll());
    }

    fn open(&mut self, target: &str, record: bool, canvas: &mut Canvas, window: bool) {
        self.status = "Loading...".to_string();
        self.draw(canvas);
        if window {
            unsafe { syscall(521, 0, 0, 0) };
        }
        let address = if target.contains("://") { target.to_string() } else if target.starts_with('/') { format!("file://{target}") } else { format!("http://{target}") };
        let html = if let Some(path) = address.strip_prefix("file://") {
            std::fs::read_to_string(path).unwrap_or_else(|_| format!("<h2>Cannot read {}</h2>", escape(path)))
        } else {
            match fetch(&address) {
                Some((status, body)) if status < 400 => String::from_utf8_lossy(&body).into_owned(),
                Some((status, _)) => format!("<h2>HTTP {status}</h2><p>{}</p>", escape(&address)),
                None => format!("<h2>Could not load the page</h2><p>{}</p><p>Is the network up?</p>", escape(&address)),
            }
        };
        if record {
            self.history.push(self.address.clone());
        }
        self.net = Net { base: address.clone(), images: Images::new() };
        self.page = Page::parse(&html, &mut self.net);
        install_fonts(&mut self.page);
        self.page.set_viewport_height(H as i32 - TOP);
        self.page.layout(W as i32 - SCROLLBAR, &mut self.net);
        self.address = address;
        self.input = self.address.clone();
        self.editing = false;
        self.scroll = 0;
        if self.page.image_sources().is_empty() {
            self.status.clear();
            return;
        }
        // Text first, images second: show the page now, then fetch the images and re-layout.
        self.status = "images...".to_string();
        self.draw(canvas);
        if window {
            unsafe { syscall(521, 0, 0, 0) };
        }
        self.net.load_images(&self.page);
        self.page.layout(W as i32 - SCROLLBAR, &mut self.net);
        self.status.clear();
        println!("tinyweb: {} images decoded", self.net.images.len());
    }

    fn back(&mut self, canvas: &mut Canvas, window: bool) {
        if let Some(previous) = self.history.pop() {
            self.open(&previous, false, canvas, window);
        }
    }

    fn draw(&self, canvas: &mut Canvas) {
        canvas.fill(0xffffff);
        self.page.paint(canvas, 0, TOP, W as i32 - SCROLLBAR, self.viewport(), self.scroll, &self.net);
        canvas.fill_rect(0, 0, W as i32, TOP, 0xff1b_2230);
        canvas.fill_rect(6, 4, 56, 22, 0xff40_4d66);
        canvas.draw_text(14, 7, "Back", 16, 0xffff_ffff);
        canvas.fill_rect(70, 4, W as i32 - 78, 22, 0xff0d_121b);
        let shown = if self.editing { &self.input } else { &self.address };
        let room = (W as i32 - 78 - 12) / 8;
        let chars: Vec<char> = shown.chars().collect();
        let visible: String = if chars.len() as i32 > room { chars[chars.len() - room as usize..].iter().collect() } else { shown.clone() };
        let width = canvas.draw_text(76, 7, &visible, 16, 0xffe6_edf7);
        if self.editing {
            canvas.fill_rect(76 + width, 7, 2, 16, 0xffe6_edf7);
        }
        if !self.status.is_empty() {
            canvas.fill_rect(W as i32 - 140, 4, 134, 22, 0xff0d_121b);
            canvas.draw_text(W as i32 - 132, 7, &self.status, 16, 0xff4a_d68b);
        }
        let track = self.viewport();
        canvas.fill_rect(W as i32 - SCROLLBAR, TOP, SCROLLBAR, track, 0xffee_eeee);
        let total = self.page.height().max(1);
        if total > track {
            let thumb = (track * track / total).max(16);
            let at = TOP + (track - thumb) * self.scroll / self.max_scroll().max(1);
            canvas.fill_rect(W as i32 - SCROLLBAR + 1, at, SCROLLBAR - 2, thumb, 0xff80_8a99);
        }
    }
}

fn main() {
    let pixels = unsafe { syscall(520, W, H, 0) };
    if pixels < 0 {
        eprintln!("tinyweb: cannot open a window ({pixels}); is the TinyOS desktop running?");
        std::process::exit(1);
    }
    let pixels = unsafe { std::slice::from_raw_parts_mut(pixels as *mut u32, W * H) };
    let mut canvas = Canvas { pixels, width: W, height: H };
    let mut net = Net { base: String::new(), images: Images::new() };
    let mut page = Page::parse(START_PAGE, &mut net);
    install_fonts(&mut page);
    page.set_viewport_height(H as i32 - TOP);
    page.layout(W as i32 - SCROLLBAR, &mut net);
    let mut browser = Browser { address: String::new(), input: String::new(), editing: false, page, net, scroll: 0, history: Vec::new(), status: String::new() };
    if let Some(target) = std::env::args().nth(1) {
        browser.open(&target, false, &mut canvas, true);
    }
    browser.draw(&mut canvas);
    unsafe { syscall(521, 0, 0, 0) };
    let mut event = [0u32; 4];
    loop {
        let got = unsafe { syscall(522, event.as_mut_ptr() as usize, 500, 0) };
        if got <= 0 {
            continue;
        }
        let (kind, x, y, value) = (event[0], event[1] as i32, event[2] as i32, event[3]);
        match kind {
            4 => break,
            1 => {
                let key = x as u8;
                if browser.editing {
                    match key {
                        b'\n' | b'\r' => {
                            let target = browser.input.trim().to_string();
                            browser.open(&target, true, &mut canvas, true);
                        }
                        8 | 127 => {
                            browser.input.pop();
                        }
                        27 => browser.editing = false,
                        32..=126 => browser.input.push(key as char),
                        _ => {}
                    }
                } else {
                    match key {
                        0x0c => {
                            browser.editing = true;
                            browser.input.clear();
                        }
                        0x81 => browser.scroll_by(-48),
                        0x82 => browser.scroll_by(48),
                        b' ' | b'f' => browser.scroll_by(browser.viewport() - 32),
                        b'b' => browser.scroll_by(-(browser.viewport() - 32)),
                        b'g' => browser.scroll = 0,
                        b'G' => browser.scroll = browser.max_scroll(),
                        8 | 127 => browser.back(&mut canvas, true),
                        b'q' => break,
                        _ => {}
                    }
                }
            }
            3 => match value {
                0x104 => browser.scroll_by(-72),
                0x105 => browser.scroll_by(72),
                0x101 => {
                    if y < TOP {
                        if x < 66 {
                            browser.back(&mut canvas, true);
                        } else {
                            browser.editing = true;
                            browser.input = browser.address.clone();
                        }
                    } else {
                        browser.editing = false;
                        let target = browser.page.link_at(x, y - TOP + browser.scroll).map(str::to_string);
                        if let Some(href) = target {
                            let resolved = url::resolve(&browser.address, &href);
                            if resolved.starts_with("http") || resolved.starts_with("file") {
                                browser.open(&resolved, true, &mut canvas, true);
                            }
                        }
                    }
                }
                _ => {}
            },
            _ => continue,
        }
        browser.draw(&mut canvas);
        unsafe { syscall(521, 0, 0, 0) };
    }
    unsafe { syscall(523, 0, 0, 0) };
}
