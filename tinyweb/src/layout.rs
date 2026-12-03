//! Layout: block, inline and table formatting. The result is a flat display list in document
//! coordinates plus the clickable link rectangles, so painting and scrolling need no tree.

use crate::dom::{Dom, NodeId, NodeKind};
use crate::style::{Align, Display, Length, LineHeight, ListStyle, Style, Transform, WhiteSpace};
use crate::text::{Face, FontBook};
use crate::Resources;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

pub enum Item {
    Rect { x: i32, y: i32, w: i32, h: i32, color: u32 },
    Text { x: i32, y: i32, text: Rc<str>, size: i32, color: u32, bold: bool, italic: bool, mono: bool, underline: bool, strike: bool },
    Image { x: i32, y: i32, w: i32, h: i32, src: String, alt: String },
}

pub struct LinkRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub href: String,
}

pub struct Layout {
    pub items: Vec<Item>,
    pub links: Vec<LinkRect>,
    pub width: i32,
    pub height: i32,
    /// The page background, which covers the whole canvas (the root's, or else the body's).
    pub background: u32,
}

/// The built-in font is monospaced and half as wide as it is tall.
pub fn cell_width(size: i32) -> i32 {
    ((size + 1) / 2).max(1)
}

fn px(value: f32) -> i32 {
    if value >= 0.0 { (value + 0.5) as i32 } else { (value - 0.5) as i32 }
}

fn len(length: Length, base: i32) -> i32 {
    match length {
        Length::Auto => 0,
        Length::Px(v) => px(v),
        Length::Percent(p) => px(base as f32 * p / 100.0),
    }
}

fn font_px(style: &Style) -> i32 {
    px(style.font_size).max(1)
}

fn line_height(style: &Style) -> i32 {
    let size = font_px(style);
    match style.line_height {
        LineHeight::Normal => size + (size + 3) / 4,
        LineHeight::Factor(f) => px(size as f32 * f).max(1),
        LineHeight::Px(v) => px(v).max(1),
    }
}

enum Kind {
    Word(Rc<str>),
    Space,
    Break,
    Image { src: String, alt: String },
    Control { label: Rc<str>, placeholder: bool, check: Option<bool> },
    /// Empty space from the margin, border and padding at the edge of an inline element.
    Pad,
}

struct Atom {
    kind: Kind,
    w: i32,
    h: i32,
    lh: i32,
    node: NodeId,
    link: Option<usize>,
}

struct Cx<'a> {
    fonts: &'a FontBook,
    dom: &'a Dom,
    st: &'a [Style],
    res: &'a mut dyn Resources,
    items: Vec<Item>,
    links: Vec<LinkRect>,
    /// The element whose background went to the canvas and so is not painted again as a box.
    canvas_owner: Option<NodeId>,
}

pub fn layout(dom: &Dom, styles: &[Style], width: i32, res: &mut dyn Resources, fonts: &FontBook) -> Layout {
    let root = dom.find("html").unwrap_or(0);
    let body = dom.find("body").filter(|&b| styles[b].background >> 24 != 0);
    let (background, canvas_owner) = if styles[root].background >> 24 != 0 {
        (styles[root].background, Some(root))
    } else {
        (body.map_or(0, |b| styles[b].background), body)
    };
    let mut cx = Cx { fonts, dom, st: styles, res, items: Vec::new(), links: Vec::new(), canvas_owner };
    let (mut y, mut pending) = (0, 0);
    cx.layout_box(root, 0, &mut y, width, &mut pending, false, None);
    y += pending;
    Layout { items: cx.items, links: cx.links, width, height: y, background }
}

impl<'a> Cx<'a> {
    /// The width of text in the node's face, using the installed fonts when present and the
    /// bitmap font's fixed cell otherwise.
    fn measure(&self, text: &str, node: NodeId) -> i32 {
        let style = &self.st[node];
        let size = font_px(style);
        if self.fonts.has_fonts() {
            if let Some(w) = self.fonts.measure(text, size, Face::pick(style.bold, style.mono)) {
                return w.max(1);
            }
        }
        (text.chars().count() as i32 * cell_width(size)).max(1)
    }

    /// Line height for the style: explicit line-height always wins, otherwise the font's own
    /// line metrics when installed, else the bitmap heuristic.
    fn line_h(&self, style: &Style) -> i32 {
        match style.line_height {
            LineHeight::Normal => {
                let size = font_px(style);
                if self.fonts.has_fonts() {
                    if let Some((_, _, nl)) = self.fonts.vertical(size, Face::pick(style.bold, style.mono)) {
                        return nl.max(1);
                    }
                }
                size + (size + 3) / 4
            }
            LineHeight::Factor(f) => px(font_px(style) as f32 * f).max(1),
            LineHeight::Px(v) => px(v).max(1),
        }
    }

    /// The em-box height (ascent - descent) of the node's text, used to centre text in its line.
    fn em_height(&self, node: NodeId) -> i32 {
        let style = &self.st[node];
        let size = font_px(style);
        if self.fonts.has_fonts() {
            if let Some((asc, desc, _)) = self.fonts.vertical(size, Face::pick(style.bold, style.mono)) {
                return (asc - desc).max(1);
            }
        }
        size
    }

    fn display(&self, id: NodeId) -> Display {
        match &self.dom.nodes[id].kind {
            NodeKind::Element { .. } => {
                let display = self.st[id].display;
                if display == Display::Inline && self.has_block_inside(id) { Display::Block } else { display }
            }
            NodeKind::Text(_) => Display::Inline,
            NodeKind::Document => Display::None,
        }
    }

    fn has_block_inside(&self, id: NodeId) -> bool {
        self.dom.nodes[id].children.iter().any(|&child| {
            self.dom.is_element(child)
                && match self.st[child].display {
                    Display::Block | Display::ListItem | Display::Table => true,
                    Display::Inline => self.has_block_inside(child),
                    _ => false,
                }
        })
    }

    fn padding(&self, s: &Style, avail: i32) -> [i32; 4] {
        [len(s.padding[0], avail), len(s.padding[1], avail), len(s.padding[2], avail), len(s.padding[3], avail)]
    }

    fn border(s: &Style) -> [i32; 4] {
        [px(s.border[0]), px(s.border[1]), px(s.border[2]), px(s.border[3])]
    }

    /// The top margin of a box merged with the top margin of its first child, when nothing separates them.
    fn collapsed_top(&self, id: NodeId, avail: i32) -> i32 {
        let s = &self.st[id];
        let margin = len(s.margin[0], avail);
        if px(s.border[0]) != 0 || len(s.padding[0], avail) != 0 {
            return margin;
        }
        for &child in &self.dom.nodes[id].children {
            match &self.dom.nodes[child].kind {
                NodeKind::Text(t) if t.trim().is_empty() => continue,
                NodeKind::Element { .. } if self.st[child].display == Display::None => continue,
                NodeKind::Element { .. } if matches!(self.display(child), Display::Block | Display::ListItem) => {
                    return margin.max(self.collapsed_top(child, avail));
                }
                _ => break,
            }
        }
        margin
    }

    fn layout_box(&mut self, node: NodeId, x: i32, y: &mut i32, avail: i32, pending: &mut i32, via_parent: bool, href: Option<&str>) {
        let st = self.st;
        let s = &st[node];
        if self.display(node) == Display::Table {
            return self.layout_table(node, x, y, avail, pending, href);
        }
        let mb = len(s.margin[2], avail);
        let [pt, pr, pb, pl] = self.padding(s, avail);
        let [bt, br, bb, bl] = Self::border(s);
        let (ml_auto, mr_auto) = (s.margin[3] == Length::Auto, s.margin[1] == Length::Auto);
        let (mut ml, mut mr) = (len(s.margin[3], avail), len(s.margin[1], avail));
        let mut cw = match s.width {
            Length::Auto => avail - ml - mr - bl - br - pl - pr,
            width => len(width, avail),
        };
        if s.max_width != Length::Auto {
            cw = cw.min(len(s.max_width, avail));
        }
        if s.min_width != Length::Auto {
            cw = cw.max(len(s.min_width, avail));
        }
        cw = cw.max(0);
        let free = avail - (cw + bl + br + pl + pr + ml + mr);
        if free > 0 {
            if ml_auto && mr_auto {
                ml = free / 2;
                mr = free - ml;
            } else if ml_auto {
                ml = free;
            }
        }
        let _ = mr;
        let own_top = if via_parent { 0 } else { self.collapsed_top(node, avail) };
        *y += (*pending).max(own_top);
        *pending = 0;
        let top = *y;
        let background = if s.background >> 24 != 0 && s.visible && self.canvas_owner != Some(node) {
            self.items.push(Item::Rect { x: 0, y: 0, w: 0, h: 0, color: s.background });
            Some(self.items.len() - 1)
        } else {
            None
        };
        let content_x = x + ml + bl + pl;
        let mut cy = top + bt + pt;
        let content_top = cy;
        let mut inner_pending = 0;
        let link = if self.dom.tag(node) == Some("a") { self.dom.attr(node, "href") } else { None };
        let link = link.or(href);
        self.layout_children(node, content_x, &mut cy, cw, &mut inner_pending, bt + pt == 0, link);
        let separated = bb + pb > 0;
        if separated {
            cy += inner_pending;
            inner_pending = 0;
        }
        let mut inner_h = cy - content_top;
        if let Length::Px(_) | Length::Percent(_) = s.height {
            let wanted = len(s.height, 0);
            if wanted > 0 || s.height == Length::Px(0.0) {
                inner_h = wanted;
            }
        }
        let box_h = bt + pt + inner_h + pb + bb;
        let box_w = cw + pl + pr + bl + br;
        if let Some(index) = background {
            self.items[index] = Item::Rect { x: x + ml, y: top, w: box_w, h: box_h, color: s.background };
        }
        if s.visible {
            for (side, width) in [bt, br, bb, bl].into_iter().enumerate() {
                let color = s.border_color[side];
                if width <= 0 || color >> 24 == 0 {
                    continue;
                }
                let (rx, ry, rw, rh) = match side {
                    0 => (x + ml, top, box_w, width),
                    1 => (x + ml + box_w - width, top, width, box_h),
                    2 => (x + ml, top + box_h - width, box_w, width),
                    _ => (x + ml, top, width, box_h),
                };
                self.items.push(Item::Rect { x: rx, y: ry, w: rw, h: rh, color });
            }
        }
        if self.display(node) == Display::ListItem && s.visible {
            self.marker(node, content_x, content_top);
        }
        *y = top + box_h;
        *pending = if separated { mb } else { inner_pending.max(mb) };
    }

    fn marker(&mut self, node: NodeId, content_x: i32, top: i32) {
        let s = &self.st[node];
        let size = font_px(s);
        let lh = line_height(s);
        let parent = self.dom.nodes[node].parent;
        let ordered = parent.and_then(|p| self.dom.tag(p)) == Some("ol");
        let (x, color) = (content_x - size, s.color);
        match s.list_style {
            ListStyle::None => {}
            _ if ordered || s.list_style == ListStyle::Decimal => {
                let start = parent.and_then(|p| self.dom.attr(p, "start")).and_then(|v| v.trim().parse::<i32>().ok()).unwrap_or(1);
                let index = parent.map_or(0, |p| {
                    self.dom.nodes[p].children.iter().take_while(|&&c| c != node).filter(|&&c| self.dom.tag(c) == Some("li")).count()
                });
                let label = format!("{}.", start + index as i32);
                let w = self.measure(&label, node);
                self.items.push(Item::Text { x: content_x - w - cell_width(size) / 2, y: top + (lh - size) / 2, text: Rc::from(label.as_str()), size, color, bold: false, italic: false, mono: false, underline: false, strike: false });
            }
            style => {
                let dot = (size / 3).max(3);
                let (dx, dy) = (x + size / 2 - dot / 2, top + lh / 2 - dot / 2);
                if style == ListStyle::Circle {
                    for (rx, ry, rw, rh) in [(dx, dy, dot, 1), (dx, dy + dot - 1, dot, 1), (dx, dy, 1, dot), (dx + dot - 1, dy, 1, dot)] {
                        self.items.push(Item::Rect { x: rx, y: ry, w: rw, h: rh, color });
                    }
                } else {
                    self.items.push(Item::Rect { x: dx, y: dy, w: dot, h: dot, color });
                }
            }
        }
    }

    fn layout_children(&mut self, node: NodeId, x: i32, y: &mut i32, w: i32, pending: &mut i32, first_collapses: bool, href: Option<&str>) {
        let dom = self.dom;
        let mut run: Vec<NodeId> = Vec::new();
        let mut first = true;
        for &child in &dom.nodes[node].children {
            match self.display(child) {
                Display::None => {}
                Display::Inline | Display::InlineBlock => run.push(child),
                _ => {
                    if self.flush_run(&mut run, node, x, y, w, pending, href) {
                        first = false;
                    }
                    self.layout_box(child, x, y, w, pending, first_collapses && first, href);
                    first = false;
                }
            }
        }
        self.flush_run(&mut run, node, x, y, w, pending, href);
    }

    fn flush_run(&mut self, run: &mut Vec<NodeId>, container: NodeId, x: i32, y: &mut i32, w: i32, pending: &mut i32, href: Option<&str>) -> bool {
        if run.is_empty() {
            return false;
        }
        let mut atoms = Vec::new();
        let mut links: Vec<String> = Vec::new();
        let base = href.map(|h| {
            links.push(h.to_string());
            0usize
        });
        for &id in run.iter() {
            self.collect(id, base, &mut links, &mut atoms);
        }
        run.clear();
        if !atoms.iter().any(|a| !matches!(a.kind, Kind::Space | Kind::Pad)) {
            return false;
        }
        *y += *pending;
        *pending = 0;
        self.place_lines(atoms, &links, container, x, y, w);
        true
    }

    fn collect(&mut self, id: NodeId, link: Option<usize>, links: &mut Vec<String>, atoms: &mut Vec<Atom>) {
        let (dom, st) = (self.dom, self.st);
        let style = &st[id];
        match &dom.nodes[id].kind {
            NodeKind::Text(text) => self.text_atoms(text, dom.nodes[id].parent.unwrap_or(id), link, atoms),
            NodeKind::Element { tag, .. } => {
                if style.display == Display::None {
                    return;
                }
                let size = font_px(style);
                match tag.as_str() {
                    "br" => atoms.push(Atom { kind: Kind::Break, w: 0, h: size, lh: line_height(style), node: id, link }),
                    "img" => {
                        let src = dom.attr(id, "src").unwrap_or("").to_string();
                        let alt = dom.attr(id, "alt").unwrap_or("").to_string();
                        let attr = |name: &str| dom.attr(id, name).and_then(|v| v.trim().trim_end_matches("px").parse::<i32>().ok());
                        let known = if src.is_empty() { None } else { self.res.image_size(&src) };
                        let mut w = match style.width { Length::Px(v) => Some(px(v)), _ => attr("width") };
                        let mut h = match style.height { Length::Px(v) => Some(px(v)), _ => attr("height") };
                        if let Some((kw, kh)) = known {
                            match (w, h) {
                                (None, None) => (w, h) = (Some(kw), Some(kh)),
                                (Some(ww), None) => h = Some((kh * ww / kw.max(1)).max(1)),
                                (None, Some(hh)) => w = Some((kw * hh / kh.max(1)).max(1)),
                                _ => {}
                            }
                        }
                        let w = w.unwrap_or_else(|| (alt.len() as i32 * cell_width(size) + 8).max(24));
                        let h = h.unwrap_or(size + 8);
                        atoms.push(Atom { kind: Kind::Image { src, alt }, w, h, lh: h, node: id, link });
                    }
                    "input" | "button" | "select" | "textarea" => self.control(id, tag, link, atoms),
                    _ => {
                        let href = if tag == "a" { dom.attr(id, "href") } else { None };
                        let link = match href {
                            Some(h) => {
                                links.push(h.to_string());
                                Some(links.len() - 1)
                            }
                            None => link,
                        };
                        let pad = |side: usize| len(style.margin[side], 0) + len(style.padding[side], 0) + px(style.border[side]);
                        let (before, after) = if style.display == Display::Inline { (pad(3).max(0), pad(1).max(0)) } else { (0, 0) };
                        if before > 0 {
                            atoms.push(Atom { kind: Kind::Pad, w: before, h: size, lh: 0, node: id, link });
                        }
                        for &child in &dom.nodes[id].children {
                            self.collect(child, link, links, atoms);
                        }
                        if after > 0 {
                            atoms.push(Atom { kind: Kind::Pad, w: after, h: size, lh: 0, node: id, link });
                        }
                    }
                }
            }
            NodeKind::Document => {}
        }
    }

    fn control(&mut self, id: NodeId, tag: &str, link: Option<usize>, atoms: &mut Vec<Atom>) {
        let (dom, st) = (self.dom, self.st);
        let style = &st[id];
        let size = font_px(style);
        let cw = cell_width(size);
        let pad = self.padding(style, 0);
        let border = Self::border(style);
        let kind = dom.attr(id, "type").unwrap_or("text").to_ascii_lowercase();
        let value = dom.attr(id, "value").unwrap_or("");
        let (label, placeholder, chars, rows, check) = match tag {
            "button" => (dom.text_content(id).trim().to_string(), false, 0, 1, None),
            "select" => {
                let option = dom.find_all("option").into_iter().find(|&o| dom.nodes[o].parent == Some(id) || dom.nodes[o].parent.is_some_and(|p| dom.nodes[p].parent == Some(id)));
                (option.map(|o| dom.text_content(o).trim().to_string()).unwrap_or_default(), false, 12, 1, None)
            }
            "textarea" => {
                let cols = dom.attr(id, "cols").and_then(|c| c.parse::<i32>().ok()).unwrap_or(20);
                let rows = dom.attr(id, "rows").and_then(|c| c.parse::<i32>().ok()).unwrap_or(2);
                (dom.text_content(id).trim().to_string(), false, cols, rows, None)
            }
            _ => match kind.as_str() {
                "checkbox" | "radio" => (String::new(), false, 0, 1, Some(dom.attr(id, "checked").is_some())),
                "submit" => (if value.is_empty() { "Submit".to_string() } else { value.to_string() }, false, 0, 1, None),
                "button" | "reset" => (value.to_string(), false, 0, 1, None),
                "password" => ("*".repeat(value.len()), false, dom.attr(id, "size").and_then(|c| c.parse().ok()).unwrap_or(20), 1, None),
                _ => {
                    let chars = dom.attr(id, "size").and_then(|c| c.parse().ok()).unwrap_or(20);
                    match (value.is_empty(), dom.attr(id, "placeholder")) {
                        (true, Some(p)) => (p.to_string(), true, chars, 1, None),
                        _ => (value.to_string(), false, chars, 1, None),
                    }
                }
            },
        };
        let (w, h) = if check.is_some() {
            (size.max(13), size.max(13))
        } else {
            let inner = if chars > 0 { chars * cell_width(size) } else { self.measure(&label, id) };
            (inner + pad[1] + pad[3] + border[1] + border[3], rows * line_height(style) + pad[0] + pad[2] + border[0] + border[2])
        };
        atoms.push(Atom { kind: Kind::Control { label: Rc::from(label.as_str()), placeholder, check }, w, h, lh: h, node: id, link });
    }

    fn text_atoms(&self, text: &str, node: NodeId, link: Option<usize>, atoms: &mut Vec<Atom>) {
        let s = &self.st[node];
        let size = font_px(s);
        let lh = self.line_h(s);
        let measure = |text: &str| self.measure(text, node);
        let mut push = |kind: Kind, w: i32| atoms.push(Atom { kind, w, h: size, lh, node, link });
        let transform = |word: &str| -> String {
            match s.transform {
                Transform::Upper => word.to_uppercase(),
                Transform::Lower => word.to_lowercase(),
                Transform::Capitalize => {
                    let mut chars = word.chars();
                    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
                }
                Transform::None => word.to_string(),
            }
        };
        if s.white_space == WhiteSpace::Pre {
            let mut first = true;
            for line in text.split('\n') {
                if !first {
                    atoms.push(Atom { kind: Kind::Break, w: 0, h: size, lh, node, link });
                }
                first = false;
                let line = line.replace('\t', "    ").replace('\r', "");
                if !line.is_empty() {
                    let t: Rc<str> = Rc::from(transform(&line));
                    let w = measure(&t);
                    atoms.push(Atom { kind: Kind::Word(t), w, h: size, lh, node, link });
                }
            }
            return;
        }
        let spaced = |c: char| c.is_whitespace() && c != '\u{a0}';
        let mut word = String::new();
        let mut pending_space = false;
        for c in text.chars() {
            if spaced(c) {
                if !word.is_empty() {
                    let t: Rc<str> = Rc::from(transform(&word));
                    let w = measure(&t);
                    push(Kind::Word(t), w);
                    word.clear();
                }
                pending_space = true;
            } else {
                if pending_space {
                    let w = measure(" ");
                    push(Kind::Space, w);
                    pending_space = false;
                }
                word.push(if c == '\u{a0}' { ' ' } else { c });
            }
        }
        if !word.is_empty() {
            let t: Rc<str> = Rc::from(transform(&word));
            let w = measure(&t);
            push(Kind::Word(t), w);
        }
        if pending_space {
            let w = measure(" ");
            push(Kind::Space, w);
        }
        // A space that came before the first word of this text node.
        if text.starts_with(spaced) && !matches!(atoms.last().map(|a| &a.kind), None) {
            let at = atoms.len() - atoms.iter().rev().take_while(|a| a.node == node).count();
            if !matches!(atoms[at].kind, Kind::Space) {
                atoms.insert(at, Atom { kind: Kind::Space, w: measure(" "), h: size, lh, node, link });
            }
        }
    }

    fn place_lines(&mut self, atoms: Vec<Atom>, links: &[String], container: NodeId, x: i32, y: &mut i32, w: i32) {
        let cs = &self.st[container];
        let nowrap = cs.white_space != WhiteSpace::Normal;
        let strut = line_height(cs);
        let mut line: Vec<usize> = Vec::new();
        let mut used = 0;
        for index in 0..atoms.len() {
            let atom = &atoms[index];
            match atom.kind {
                Kind::Break => {
                    self.flush_line(&atoms, &line, links, container, x, y, w, strut, true);
                    line.clear();
                    used = 0;
                }
                Kind::Space => {
                    if line.is_empty() || matches!(atoms[*line.last().unwrap()].kind, Kind::Space) {
                        continue;
                    }
                    line.push(index);
                    used += atom.w;
                }
                _ => {
                    if !nowrap && !line.is_empty() && used + atom.w > w {
                        self.flush_line(&atoms, &line, links, container, x, y, w, strut, false);
                        line.clear();
                        used = 0;
                    }
                    line.push(index);
                    used += atom.w;
                }
            }
        }
        self.flush_line(&atoms, &line, links, container, x, y, w, strut, false);
    }

    #[allow(clippy::too_many_arguments)]
    fn flush_line(&mut self, atoms: &[Atom], line: &[usize], links: &[String], container: NodeId, x: i32, y: &mut i32, w: i32, strut: i32, forced: bool) {
        let mut line = line;
        while let Some(&last) = line.last() {
            if matches!(atoms[last].kind, Kind::Space) {
                line = &line[..line.len() - 1];
            } else {
                break;
            }
        }
        if line.is_empty() {
            if forced {
                *y += strut;
            }
            return;
        }
        let line_h = line.iter().map(|&i| atoms[i].lh).max().unwrap_or(0).max(strut);
        let total: i32 = line.iter().map(|&i| atoms[i].w).sum();
        let shift = match self.st[container].align {
            Align::Left => 0,
            Align::Center => ((w - total) / 2).max(0),
            Align::Right => (w - total).max(0),
        };
        let mut cursor = x + shift;
        let top = *y;
        for &i in line {
            let atom = &atoms[i];
            let style = &self.st[atom.node];
            if let Some(link) = atom.link {
                self.links.push(LinkRect { x: cursor, y: top, w: atom.w, h: line_h, href: links[link].clone() });
            }
            let size = font_px(style);
            let em = self.em_height(atom.node);
            let ty = top + (line_h - em) / 2;
            if style.visible {
                match &atom.kind {
                    Kind::Word(text) => {
                        if style.background >> 24 != 0 && style.display == Display::Inline {
                            self.items.push(Item::Rect { x: cursor, y: ty, w: atom.w, h: size, color: style.background });
                        }
                        self.items.push(Item::Text { x: cursor, y: ty, text: Rc::clone(text), size, color: style.color, bold: style.bold, italic: style.italic, mono: style.mono, underline: style.underline, strike: style.strike });
                    }
                    Kind::Space => {
                        if style.background >> 24 != 0 && style.display == Display::Inline {
                            self.items.push(Item::Rect { x: cursor, y: ty, w: atom.w, h: size, color: style.background });
                        }
                    }
                    Kind::Image { src, alt } => {
                        self.items.push(Item::Image { x: cursor, y: top + line_h - atom.h, w: atom.w, h: atom.h, src: src.clone(), alt: alt.clone() });
                    }
                    Kind::Control { label, placeholder, check } => {
                        let (cy, border, pad) = (top + (line_h - atom.h) / 2, Self::border(style), self.padding(style, 0));
                        if style.background >> 24 != 0 {
                            self.items.push(Item::Rect { x: cursor, y: cy, w: atom.w, h: atom.h, color: style.background });
                        }
                        for (rx, ry, rw, rh) in [(cursor, cy, atom.w, border[0]), (cursor, cy + atom.h - border[2], atom.w, border[2]), (cursor, cy, border[3], atom.h), (cursor + atom.w - border[1], cy, border[1], atom.h)] {
                            if rw > 0 && rh > 0 {
                                self.items.push(Item::Rect { x: rx, y: ry, w: rw, h: rh, color: style.border_color[0] });
                            }
                        }
                        if let Some(checked) = check {
                            if *checked {
                                self.items.push(Item::Rect { x: cursor + 3, y: cy + 3, w: atom.w - 6, h: atom.h - 6, color: style.color });
                            }
                        } else if !label.is_empty() {
                            let color = if *placeholder { 0xff75_7575 } else { style.color };
                            self.items.push(Item::Text { x: cursor + border[3] + pad[3], y: cy + border[0] + pad[0] + (line_height(style) - size) / 2, text: Rc::clone(label), size, color, bold: style.bold, italic: false, mono: style.mono, underline: false, strike: false });
                        }
                    }
                    _ => {}
                }
            }
            cursor += atom.w;
        }
        *y += line_h;
    }

    // ---- tables --------------------------------------------------------------------------

    /// The narrowest and widest a node's content can be, in pixels.
    fn intrinsic(&self, id: NodeId) -> (i32, i32) {
        let (dom, st) = (self.dom, self.st);
        let s = &st[id];
        match &dom.nodes[id].kind {
            NodeKind::Text(text) => {
                let cw = cell_width(font_px(s));
                if s.white_space == WhiteSpace::Pre {
                    let widest = text.lines().map(|l| l.chars().count() as i32).max().unwrap_or(0) * cw;
                    return (widest, widest);
                }
                let longest = text.split_whitespace().map(|w| w.chars().count() as i32).max().unwrap_or(0);
                let total: i32 = text.split_whitespace().map(|w| w.chars().count() as i32 + 1).sum::<i32>() - 1;
                let edge = (text.starts_with(char::is_whitespace) as i32) + (text.ends_with(char::is_whitespace) as i32);
                (longest * cw, ((total.max(0) + edge) * cw).max(0))
            }
            NodeKind::Element { tag, .. } => {
                if s.display == Display::None {
                    return (0, 0);
                }
                if tag == "img" {
                    let w = dom.attr(id, "width").and_then(|v| v.trim().parse::<i32>().ok()).unwrap_or(24);
                    return (w, w);
                }
                if matches!(tag.as_str(), "input" | "button" | "select" | "textarea") {
                    let mut atoms = Vec::new();
                    // Controls know their own width.
                    let empty_fonts = FontBook::new();
                    let probe = Cx { fonts: &empty_fonts, dom, st, res: &mut NoResources, items: Vec::new(), links: Vec::new(), canvas_owner: None };
                    let mut probe = probe;
                    probe.control(id, tag, None, &mut atoms);
                    let w = atoms.first().map_or(0, |a| a.w);
                    return (w, w);
                }
                let [_, pr, _, pl] = self.padding(s, 0);
                let [_, br, _, bl] = Self::border(s);
                let extra = pl + pr + bl + br + len(s.margin[1], 0) + len(s.margin[3], 0);
                let block = matches!(self.display(id), Display::Block | Display::ListItem | Display::Table | Display::TableCell);
                let (mut min, mut max) = (0, 0);
                let (mut run_min, mut run_max) = (0, 0);
                if self.display(id) == Display::Table {
                    for row in self.table_rows(id) {
                        let (rmin, rmax) = row.iter().fold((0, 0), |(a, b), &cell| {
                            let (cmin, cmax) = self.intrinsic(cell);
                            (a + cmin, b + cmax)
                        });
                        min = min.max(rmin);
                        max = max.max(rmax);
                    }
                    return (min + extra, max + extra);
                }
                for &child in &dom.nodes[id].children {
                    let (cmin, cmax) = self.intrinsic(child);
                    if matches!(self.display(child), Display::Block | Display::ListItem | Display::Table) {
                        min = min.max(run_min).max(cmin);
                        max = max.max(run_max).max(cmax);
                        run_min = 0;
                        run_max = 0;
                    } else {
                        run_min = run_min.max(cmin);
                        run_max += cmax;
                    }
                }
                min = min.max(run_min);
                max = max.max(run_max);
                let _ = block;
                if let Length::Px(v) = s.width {
                    if matches!(self.display(id), Display::TableCell) {
                        return (min + extra, (px(v) + extra).max(min + extra));
                    }
                }
                (min + extra, max + extra)
            }
            NodeKind::Document => (0, 0),
        }
    }

    fn table_rows(&self, table: NodeId) -> Vec<Vec<NodeId>> {
        let dom = self.dom;
        let mut rows = Vec::new();
        let cells = |row: NodeId| -> Vec<NodeId> { dom.nodes[row].children.iter().copied().filter(|&c| self.st[c].display == Display::TableCell && dom.is_element(c)).collect() };
        for &child in &dom.nodes[table].children {
            match self.st[child].display {
                Display::TableRow => rows.push(cells(child)),
                Display::TableRowGroup => {
                    for &row in &dom.nodes[child].children {
                        if self.st[row].display == Display::TableRow {
                            rows.push(cells(row));
                        }
                    }
                }
                _ => {}
            }
        }
        rows
    }

    fn table_row_nodes(&self, table: NodeId) -> Vec<NodeId> {
        let dom = self.dom;
        let mut rows = Vec::new();
        for &child in &dom.nodes[table].children {
            match self.st[child].display {
                Display::TableRow => rows.push(child),
                Display::TableRowGroup => rows.extend(dom.nodes[child].children.iter().copied().filter(|&r| self.st[r].display == Display::TableRow)),
                _ => {}
            }
        }
        rows
    }

    fn span(&self, cell: NodeId) -> usize {
        self.dom.attr(cell, "colspan").and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(1).clamp(1, 32)
    }

    fn layout_table(&mut self, node: NodeId, x: i32, y: &mut i32, avail: i32, pending: &mut i32, href: Option<&str>) {
        let (dom, st) = (self.dom, self.st);
        let s = &st[node];
        let (mt, mb) = (len(s.margin[0], avail), len(s.margin[2], avail));
        let spacing = dom.attr(node, "cellspacing").and_then(|v| v.trim().parse::<i32>().ok()).unwrap_or(2).clamp(0, 30);
        let [bt, br, bb, bl] = Self::border(s);
        let in_center = dom.nodes[node].parent.is_some_and(|p| dom.tag(p) == Some("center"));
        let (ml_auto, mr_auto) = (s.margin[3] == Length::Auto || in_center, s.margin[1] == Length::Auto || in_center);
        let (mut ml, mr) = (len(s.margin[3], avail), len(s.margin[1], avail));
        *y += (*pending).max(mt);
        *pending = 0;
        let top = *y;
        let rows = self.table_rows(node);
        let row_nodes = self.table_row_nodes(node);
        let ncols = rows.iter().map(|r| r.iter().map(|&c| self.span(c)).sum::<usize>()).max().unwrap_or(0);
        if ncols == 0 {
            *pending = mb;
            return;
        }
        let mut min = alloc::vec![0i32; ncols];
        let mut max = alloc::vec![0i32; ncols];
        for row in &rows {
            let mut col = 0;
            for &cell in row {
                let span = self.span(cell);
                let cs = &st[cell];
                let pad = self.padding(cs, avail);
                let bd = Self::border(cs);
                let extra = pad[1] + pad[3] + bd[1] + bd[3];
                let (cmin, mut cmax) = self.intrinsic(cell);
                let fixed = match cs.width {
                    Length::Px(v) => Some(px(v) + extra),
                    Length::Percent(p) => Some(px((avail - bl - br) as f32 * p / 100.0)),
                    Length::Auto => None,
                };
                if let Some(f) = fixed {
                    cmax = f.max(cmin);
                }
                for c in col..(col + span).min(ncols) {
                    min[c] = min[c].max(cmin / span as i32 + extra / span as i32);
                    max[c] = max[c].max(cmax / span as i32);
                }
                col += span;
            }
        }
        let overhead = spacing * (ncols as i32 + 1) + bl + br;
        let natural: i32 = max.iter().sum::<i32>() + overhead;
        let table_w = match s.width {
            Length::Auto => natural.min(avail),
            width => len(width, avail).max(0).min(avail.max(0)),
        };
        let room = (table_w - overhead).max(0);
        let sum_max: i32 = max.iter().sum();
        let mut widths = max.clone();
        if sum_max > room {
            for c in 0..ncols {
                widths[c] = (max[c] * room / sum_max.max(1)).max(min[c].min(max[c]));
            }
        } else if sum_max < room && (s.width != Length::Auto) {
            let extra = room - sum_max;
            for c in 0..ncols {
                widths[c] += if sum_max > 0 { extra * max[c] / sum_max } else { extra / ncols as i32 };
            }
        }
        let used_w = widths.iter().sum::<i32>() + overhead;
        let free = avail - used_w - ml - mr;
        if free > 0 && ml_auto {
            ml = if mr_auto { free / 2 } else { free };
        }
        let tx = x + ml;
        let table_bg = if s.background >> 24 != 0 {
            self.items.push(Item::Rect { x: 0, y: 0, w: 0, h: 0, color: s.background });
            Some(self.items.len() - 1)
        } else {
            None
        };
        let mut cy = top + bt + spacing;
        let mut row_index = 0;
        for row in &rows {
            let row_style = row_nodes.get(row_index).map(|&r| &st[r]);
            row_index += 1;
            let row_bg = row_style.filter(|r| r.background >> 24 != 0).map(|r| {
                self.items.push(Item::Rect { x: 0, y: 0, w: 0, h: 0, color: r.background });
                (self.items.len() - 1, r.background)
            });
            let mut cx_ = tx + bl + spacing;
            let mut col = 0;
            let mut row_h = 0;
            let mut placed: Vec<(usize, i32, i32, i32, NodeId)> = Vec::new();
            for &cell in row {
                let span = self.span(cell);
                let cell_w = widths[col..(col + span).min(ncols)].iter().sum::<i32>() + spacing * (span as i32 - 1);
                let cs = &st[cell];
                let pad = self.padding(cs, avail);
                let bd = Self::border(cs);
                let bg = if cs.background >> 24 != 0 {
                    self.items.push(Item::Rect { x: 0, y: 0, w: 0, h: 0, color: cs.background });
                    self.items.len()
                } else {
                    0
                };
                let (content_x, content_w) = (cx_ + bd[3] + pad[3], (cell_w - bd[1] - bd[3] - pad[1] - pad[3]).max(0));
                let mut ccy = cy + bd[0] + pad[0];
                let start = ccy;
                let mut p = 0;
                let link = if dom.tag(cell) == Some("a") { dom.attr(cell, "href") } else { None };
                self.layout_children(cell, content_x, &mut ccy, content_w, &mut p, false, link.or(href));
                ccy += p;
                let mut h = ccy - start + bd[0] + pad[0] + bd[2] + pad[2];
                if let Length::Px(v) = cs.height {
                    h = h.max(px(v));
                }
                row_h = row_h.max(h);
                placed.push((bg, cx_, cell_w, h, cell));
                cx_ += cell_w + spacing;
                col += span;
            }
            for (bg, cell_x, cell_w, _, cell) in placed {
                let cs = &st[cell];
                let bd = Self::border(cs);
                if bg != 0 {
                    self.items[bg - 1] = Item::Rect { x: cell_x, y: cy, w: cell_w, h: row_h, color: cs.background };
                }
                for (side, width) in bd.into_iter().enumerate() {
                    let color = cs.border_color[side];
                    if width <= 0 || color >> 24 == 0 {
                        continue;
                    }
                    let (rx, ry, rw, rh) = match side {
                        0 => (cell_x, cy, cell_w, width),
                        1 => (cell_x + cell_w - width, cy, width, row_h),
                        2 => (cell_x, cy + row_h - width, cell_w, width),
                        _ => (cell_x, cy, width, row_h),
                    };
                    self.items.push(Item::Rect { x: rx, y: ry, w: rw, h: rh, color });
                }
            }
            if let Some((index, color)) = row_bg {
                self.items[index] = Item::Rect { x: tx + bl + spacing, y: cy, w: used_w - bl - br - 2 * spacing, h: row_h, color };
            }
            cy += row_h + spacing;
        }
        let table_h = cy - top + bb;
        if let Some(index) = table_bg {
            self.items[index] = Item::Rect { x: tx, y: top, w: used_w, h: table_h, color: s.background };
        }
        for (side, width) in [bt, br, bb, bl].into_iter().enumerate() {
            let color = s.border_color[side];
            if width <= 0 || color >> 24 == 0 {
                continue;
            }
            let (rx, ry, rw, rh) = match side {
                0 => (tx, top, used_w, width),
                1 => (tx + used_w - width, top, width, table_h),
                2 => (tx, top + table_h - width, used_w, width),
                _ => (tx, top, width, table_h),
            };
            self.items.push(Item::Rect { x: rx, y: ry, w: rw, h: rh, color });
        }
        *y = top + table_h;
        *pending = mb;
    }
}

struct NoResources;
impl Resources for NoResources {}
