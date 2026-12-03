//! tinyweb: a tiny HTML and CSS rendering engine.
//!
//! `no_std` (needs `alloc`), no unsafe code in the engine itself. Parse a page, lay it
//! out for a width, paint it into any `&mut [u32]` framebuffer, and ask which link is under a point:
//!
//! ```
//! use tinyweb::{Canvas, NoResources, Page};
//! let mut page = Page::parse("<h1>Hello</h1><p>A <a href='/x'>link</a>.</p>", &mut NoResources);
//! page.layout(320, &mut NoResources);
//! let mut pixels = vec![0u32; 320 * 200];
//! let mut canvas = Canvas { pixels: &mut pixels, width: 320, height: 200 };
//! canvas.fill(0xffffff);
//! page.paint(&mut canvas, 0, 0, 320, 200, 0, &NoResources);
//! assert!(page.height() > 0);
//! ```

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod css;
pub mod decode;
pub mod dom;
pub mod governor;
pub mod html;
pub mod layout;
pub mod paint;
pub mod style;
pub mod text;
pub mod url;

pub use decode::Raster;
pub use paint::Canvas;

use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// What the page needs from its surroundings. Everything is optional.
pub trait Resources {
    /// The text of an external stylesheet, given the `href` exactly as written in the page.
    fn stylesheet(&mut self, _href: &str) -> Option<String> {
        None
    }
    /// The natural size of an image, so layout can reserve its space.
    fn image_size(&mut self, _src: &str) -> Option<(i32, i32)> {
        None
    }
    /// The decoded pixels (`0xAARRGGBB`, row by row) of an image the embedder has loaded.
    fn image(&self, _src: &str) -> Option<(i32, i32, &[u32])> {
        None
    }
}

/// A `Resources` that provides nothing.
pub struct NoResources;

impl Resources for NoResources {}

/// An image cache: the embedder fetches the bytes (however it likes), the engine decodes them.
/// Keys are the `src` attributes exactly as written in the page. Embedders that also load
/// stylesheets wrap this and delegate the image methods to it.
pub struct Images {
    map: alloc::collections::BTreeMap<String, Option<decode::Raster>>,
    hits: core::cell::Cell<u32>,
    lookups: core::cell::Cell<u32>,
}

impl Images {
    pub fn new() -> Images {
        Images { map: alloc::collections::BTreeMap::new(), hits: core::cell::Cell::new(0), lookups: core::cell::Cell::new(0) }
    }

    /// Decodes `bytes` and stores the image under `src`; a `data:` URL is decoded from itself.
    /// Undecodable images are remembered as missing so they are not fetched twice.
    pub fn add(&mut self, src: &str, bytes: &[u8]) {
        if self.map.contains_key(src) {
            return;
        }
        self.map.insert(src.to_string(), decode::decode(bytes));
    }

    /// Handles one image source the way a browser would: inline `data:` or embedder-fetched bytes.
    /// `fetch` is only called for URLs that are not `data:`.
    pub fn load(&mut self, src: &str, mut fetch: impl FnMut() -> Option<Vec<u8>>) {
        if self.map.contains_key(src) {
            return;
        }
        let bytes = if src.starts_with("data:") { decode::data_url(src) } else { fetch() };
        match bytes {
            Some(bytes) => self.add(src, &bytes),
            None => {
                self.map.insert(src.to_string(), None);
            }
        }
    }

    pub fn len(&self) -> usize {
        self.map.values().filter(|r| r.is_some()).count()
    }
}

impl Default for Images {
    fn default() -> Images {
        Images::new()
    }
}

impl Resources for Images {
    fn image_size(&mut self, src: &str) -> Option<(i32, i32)> {
        self.map.get(src)?.as_ref().map(|r| (r.width, r.height))
    }
    fn image(&self, src: &str) -> Option<(i32, i32, &[u32])> {
        self.lookups.set(self.lookups.get() + 1);
        if self.map.get(src).is_some_and(|r| r.is_some()) {
            self.hits.set(self.hits.get() + 1);
        }
        let raster = self.map.get(src)?.as_ref()?;
        Some((raster.width, raster.height, &raster.pixels))
    }
}

impl governor::Cache for Images {
    /// Decoded rasters dominate: width x height x 4 bytes each.
    fn size(&self) -> usize {
        self.map.values().flatten().map(|r| r.pixels.len() * 4).sum()
    }
    fn hit_rate(&self) -> u32 {
        let lookups = self.lookups.get();
        if lookups == 0 { 0 } else { self.hits.get() * 1000 / lookups }
    }
    /// A decode plus, usually, a network fetch: the costliest cache in the engine.
    fn rebuild_cost(&self) -> u32 {
        100
    }
    /// Evicts whole images, largest first, until the budget is met. Decoding again is
    /// expensive but correct; nothing references the pixels between frames.
    fn shrink_to(&mut self, bytes: usize) {
        let mut sizes: Vec<(usize, alloc::string::String)> = self
            .map
            .iter()
            .filter_map(|(src, r)| r.as_ref().map(|r| (r.pixels.len() * 4, src.clone())))
            .collect();
        sizes.sort();
        let mut total = self.size();
        for (size, src) in sizes.into_iter().rev() {
            if total <= bytes {
                break;
            }
            self.map.remove(&src);
            total -= size;
        }
    }
}

pub struct Page {
    dom: dom::Dom,
    css: Vec<String>,
    styles: Vec<style::Style>,
    layout: layout::Layout,
    title: String,
    viewport_height: i32,
    fonts: text::FontBook,
}

impl Page {
    /// Parses HTML and fetches the external stylesheets it links to.
    pub fn parse(source: &str, res: &mut dyn Resources) -> Page {
        let dom = html::parse(source);
        let mut css = Vec::new();
        for id in 0..dom.nodes.len() {
            match dom.tag(id) {
                Some("style") => css.push(dom.text_content(id)),
                Some("link") if dom.attr(id, "rel").is_some_and(|r| r.eq_ignore_ascii_case("stylesheet")) => {
                    if let Some(sheet) = dom.attr(id, "href").and_then(|href| res.stylesheet(href)) {
                        css.push(sheet);
                    }
                }
                _ => {}
            }
        }
        let title = dom.find("title").map(|t| dom.text_content(t).split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default();
        Page { dom, css, styles: Vec::new(), layout: layout::Layout { items: Vec::new(), links: Vec::new(), width: 0, height: 0, background: 0 }, title, viewport_height: 600, fonts: text::FontBook::new() }
    }

    /// Styles and lays the page out for a viewport `width` pixels wide.
    pub fn layout(&mut self, width: i32, res: &mut dyn Resources) {
        let sheets: Vec<css::Stylesheet> = self.css.iter().map(|text| css::parse_stylesheet(text, width)).collect();
        self.styles = style::compute(&self.dom, &sheets, width, self.viewport_height);
        self.layout = layout::layout(&self.dom, &self.styles, width, res, &self.fonts);
    }

    /// The height of the window the page is shown in, for `vh` units. Set it before `layout`.
    pub fn set_viewport_height(&mut self, height: i32) {
        self.viewport_height = height;
    }

    /// Mutable access to the fonts, so the embedder can install typefaces before `layout`.
    pub fn fonts_mut(&mut self) -> &mut text::FontBook {
        &mut self.fonts
    }

    /// Takes the fonts out of the page (leaving none), so one set of typefaces can move from
    /// page to page as the user navigates instead of being loaded again for every page.
    pub fn take_fonts(&mut self) -> text::FontBook {
        core::mem::take(&mut self.fonts)
    }

    /// Installs a fontbook moved over from another page or freshly loaded.
    pub fn install_fonts(&mut self, fonts: text::FontBook) {
        self.fonts = fonts;
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn dom(&self) -> &dom::Dom {
        &self.dom
    }

    /// The height of the whole page after `layout`.
    pub fn height(&self) -> i32 {
        self.layout.height
    }

    pub fn display_list(&self) -> &layout::Layout {
        &self.layout
    }

    /// Paints into the rectangle `(x, y, w, h)` of the canvas, starting `scroll` pixels down the page.
    #[allow(clippy::too_many_arguments)]
    pub fn paint(&self, canvas: &mut Canvas, x: i32, y: i32, w: i32, h: i32, scroll: i32, res: &dyn Resources) {
        paint::paint(&self.layout, canvas, x, y, w, h, scroll, res, &self.fonts);
    }

    /// The `href` of the link under a point given in page coordinates.
    pub fn link_at(&self, x: i32, y: i32) -> Option<&str> {
        self.layout.links.iter().rev().find(|l| x >= l.x && x < l.x + l.w && y >= l.y && y < l.y + l.h).map(|l| l.href.as_str())
    }

    /// The images the page asks for, so the embedder can fetch and decode them.
    pub fn image_sources(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for id in self.dom.find_all("img") {
            if let Some(src) = self.dom.attr(id, "src") {
                if !src.is_empty() && !out.iter().any(|s| s == src) {
                    out.push(src.to_string());
                }
            }
        }
        out
    }
}
