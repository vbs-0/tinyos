//! The cascade: turns stylesheets, presentational attributes and `style=""` into one computed
//! `Style` per DOM node.

use crate::css::{self, parse_color, parse_declarations, Declaration, Stylesheet};
use crate::dom::{Dom, NodeId, NodeKind};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Display {
    None,
    Block,
    Inline,
    InlineBlock,
    ListItem,
    Table,
    TableRowGroup,
    TableRow,
    TableCell,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum WhiteSpace {
    Normal,
    Pre,
    NoWrap,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ListStyle {
    Disc,
    Circle,
    Square,
    Decimal,
    None,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Transform {
    None,
    Upper,
    Lower,
    Capitalize,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Length {
    Auto,
    Px(f32),
    Percent(f32),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum LineHeight {
    Normal,
    Factor(f32),
    Px(f32),
}

/// `0xAARRGGBB`, with alpha 0 meaning "paint nothing".
pub type Color = u32;

#[derive(Clone, Debug)]
pub struct Style {
    pub display: Display,
    pub color: Color,
    pub background: Color,
    pub font_size: f32,
    pub bold: bool,
    pub italic: bool,
    /// `font-family` resolved to the only distinction the engine draws yet.
    pub mono: bool,
    pub underline: bool,
    pub strike: bool,
    pub align: Align,
    pub line_height: LineHeight,
    /// Top, right, bottom, left.
    pub margin: [Length; 4],
    pub padding: [Length; 4],
    pub border: [f32; 4],
    /// `CURRENT` until resolved against `color`.
    pub border_color: [Color; 4],
    pub width: Length,
    pub height: Length,
    pub max_width: Length,
    pub min_width: Length,
    pub white_space: WhiteSpace,
    pub list_style: ListStyle,
    pub transform: Transform,
    pub visible: bool,
}

const CURRENT: Color = 1;

impl Style {
    pub fn root() -> Style {
        Style {
            display: Display::Block,
            color: 0xff00_0000,
            background: 0,
            font_size: 16.0,
            bold: false,
            italic: false,
            mono: false,
            underline: false,
            strike: false,
            align: Align::Left,
            line_height: LineHeight::Normal,
            margin: [Length::Px(0.0); 4],
            padding: [Length::Px(0.0); 4],
            border: [0.0; 4],
            border_color: [CURRENT; 4],
            width: Length::Auto,
            height: Length::Auto,
            max_width: Length::Auto,
            min_width: Length::Auto,
            white_space: WhiteSpace::Normal,
            list_style: ListStyle::Disc,
            transform: Transform::None,
            visible: true,
        }
    }

    /// What a child starts from: inherited properties kept, the rest reset.
    fn inherit(&self) -> Style {
        Style {
            display: Display::Inline,
            background: 0,
            margin: [Length::Px(0.0); 4],
            padding: [Length::Px(0.0); 4],
            border: [0.0; 4],
            border_color: [CURRENT; 4],
            width: Length::Auto,
            height: Length::Auto,
            max_width: Length::Auto,
            min_width: Length::Auto,
            ..self.clone()
        }
    }
}

pub const UA_CSS: &str = "
html, body { display: block }
body { margin: 8px }
head, script, style, title, meta, link, base, template, noscript, area, datalist, [hidden], input[type=hidden] { display: none }
p, div, section, article, aside, nav, header, footer, main, address, figure, figcaption, form, fieldset, details, summary, center, hgroup, dl, dd, dt, menu, dir, blockquote, pre, hr, ul, ol, h1, h2, h3, h4, h5, h6, legend, optgroup, caption { display: block }
p { margin: 1em 0 }
h1 { font-size: 2em; margin: .67em 0; font-weight: bold }
h2 { font-size: 1.5em; margin: .83em 0; font-weight: bold }
h3 { font-size: 1.17em; margin: 1em 0; font-weight: bold }
h4 { margin: 1.33em 0; font-weight: bold }
h5 { font-size: .83em; margin: 1.67em 0; font-weight: bold }
h6 { font-size: .67em; margin: 2.33em 0; font-weight: bold }
center { text-align: center }
ul, ol, dir, menu { margin: 1em 0; padding-left: 40px }
ul { list-style-type: disc }
ol { list-style-type: decimal }
ul ul, ol ul, ul ol, ol ol { margin: 0 }
ul ul, ol ul { list-style-type: circle }
li { display: list-item }
dl { margin: 1em 0 }
dd { margin-left: 40px }
blockquote { margin: 1em 40px }
pre { white-space: pre; margin: 1em 0 }
hr { margin: 8px 0; border-top: 1px solid #9a9a9a; height: 0 }
b, strong, th { font-weight: bold }
pre, code, kbd, samp, tt { font-family: monospace }
i, em, cite, var, dfn, address { font-style: italic }
u, ins { text-decoration: underline }
s, strike, del { text-decoration: line-through }
a[href] { color: #0000ee; text-decoration: underline }
small { font-size: .83em }
big { font-size: 1.17em }
sub, sup { font-size: .83em }
mark { background: #ffff00 }
table { display: table; text-align: left }
caption { text-align: center }
thead, tbody, tfoot { display: table-row-group }
tr { display: table-row }
td, th { display: table-cell; padding: 1px }
th { text-align: center }
button, input, select, textarea { display: inline-block; border: 1px solid #767676; padding: 2px 6px; background: #efefef; color: #000 }
";

/// Attributes that old HTML uses instead of CSS, expressed as the CSS they stand for.
fn presentational(dom: &Dom, node: NodeId) -> Vec<Declaration> {
    let mut out = Vec::new();
    let mut add = |name: &str, value: String| out.push(Declaration { name: name.to_string(), value, important: false });
    let tag = dom.tag(node).unwrap_or("");
    let size = |value: &str| -> String {
        let value = value.trim();
        if value.ends_with('%') || value.ends_with("px") { value.to_string() } else { format!("{value}px") }
    };
    if let Some(color) = dom.attr(node, "bgcolor") {
        add("background-color", color.to_string());
    }
    if tag == "body" {
        if let Some(color) = dom.attr(node, "text") {
            add("color", color.to_string());
        }
    }
    if tag == "font" {
        if let Some(color) = dom.attr(node, "color") {
            add("color", color.to_string());
        }
        if let Some(sz) = dom.attr(node, "size") {
            let value = match sz.trim() {
                "1" => "x-small", "2" => "small", "3" => "medium", "4" => "large", "5" => "x-large", "6" => "xx-large", "7" => "xxx-large",
                other if other.starts_with('+') => "larger",
                other if other.starts_with('-') => "smaller",
                _ => "medium",
            };
            add("font-size", value.to_string());
        }
    }
    if matches!(tag, "table" | "td" | "th" | "img" | "col" | "hr") {
        if let Some(width) = dom.attr(node, "width") {
            add("width", size(width));
        }
    }
    if matches!(tag, "table" | "td" | "th" | "img" | "tr") {
        if let Some(height) = dom.attr(node, "height") {
            add("height", size(height));
        }
    }
    if let Some(align) = dom.attr(node, "align") {
        match (tag, align.to_ascii_lowercase().as_str()) {
            ("table" | "img", "center") => { add("margin-left", "auto".into()); add("margin-right", "auto".into()); }
            (_, a @ ("left" | "right" | "center")) if tag != "img" => add("text-align", a.to_string()),
            _ => {}
        }
    }
    if tag == "td" || tag == "th" {
        if let Some(table) = ancestor(dom, node, "table") {
            if let Some(pad) = dom.attr(table, "cellpadding") {
                add("padding", size(pad));
            }
            if dom.attr(table, "border").is_some_and(|b| b.trim() != "0" && !b.trim().is_empty()) {
                add("border", "1px solid #808080".into());
            }
        }
    }
    if tag == "table" && dom.attr(node, "border").is_some_and(|b| b.trim() != "0" && !b.trim().is_empty()) {
        add("border", "1px solid #808080".into());
    }
    out
}

fn ancestor(dom: &Dom, node: NodeId, tag: &str) -> Option<NodeId> {
    let mut up = dom.nodes[node].parent;
    while let Some(id) = up {
        if dom.tag(id) == Some(tag) {
            return Some(id);
        }
        up = dom.nodes[id].parent;
    }
    None
}

fn parse_length(value: &str, font_size: f32, parent_font: f32) -> Option<Length> {
    let value = value.trim().to_ascii_lowercase();
    if value == "auto" || value == "none" || value == "normal" {
        return Some(Length::Auto);
    }
    if value == "0" {
        return Some(Length::Px(0.0));
    }
    let unit = |suffix: &str| value.strip_suffix(suffix).and_then(|n| n.trim().parse::<f32>().ok());
    if let Some(n) = unit("px") { return Some(Length::Px(n)); }
    if let Some(n) = unit("rem") { return Some(Length::Px(n * 16.0)); }
    if let Some(n) = unit("em") { return Some(Length::Px(n * font_size)); }
    if let Some(n) = unit("ex") { return Some(Length::Px(n * font_size / 2.0)); }
    if let Some(n) = unit("pt") { return Some(Length::Px(n * 4.0 / 3.0)); }
    if let Some(n) = unit("pc") { return Some(Length::Px(n * 16.0)); }
    if let Some(n) = unit("cm") { return Some(Length::Px(n * 37.8)); }
    if let Some(n) = unit("mm") { return Some(Length::Px(n * 3.78)); }
    if let Some(n) = unit("in") { return Some(Length::Px(n * 96.0)); }
    if let Some(n) = unit("vw") { return Some(Length::Px(n * 10.0)); }
    if let Some(n) = unit("vh") { return Some(Length::Px(n * 6.0)); }
    if let Some(n) = unit("%") { let _ = parent_font; return Some(Length::Percent(n)); }
    value.parse::<f32>().ok().map(Length::Px)
}

fn font_keyword(value: &str, parent: f32) -> Option<f32> {
    Some(match value {
        "xx-small" => 9.0, "x-small" => 10.0, "small" => 13.0, "medium" => 16.0, "large" => 18.0,
        "x-large" => 24.0, "xx-large" => 32.0, "xxx-large" => 48.0,
        "smaller" => parent / 1.2, "larger" => parent * 1.2,
        _ => return None,
    })
}

fn parse_font_size(value: &str, parent: f32) -> Option<f32> {
    let value = value.trim().to_ascii_lowercase();
    if let Some(size) = font_keyword(&value, parent) {
        return Some(size);
    }
    match parse_length(&value, parent, parent)? {
        Length::Px(px) => Some(px),
        Length::Percent(p) => Some(parent * p / 100.0),
        Length::Auto => None,
    }
}

/// Splits on whitespace that is not inside parentheses.
fn tokens(value: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0i32, None);
    for (i, c) in value.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if c.is_whitespace() && depth == 0 {
            if let Some(s) = start.take() {
                out.push(&value[s..i]);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        out.push(&value[s..]);
    }
    out
}

/// The first colour found anywhere in a value such as `#fff url(x) no-repeat` or `linear-gradient(red, blue)`.
fn first_color(value: &str) -> Option<Color> {
    for token in tokens(value) {
        if let Some(color) = parse_color(token) {
            return Some(color);
        }
        if let Some(open) = token.find('(') {
            if !token.starts_with("rgb") && !token.starts_with("url") {
                let inner = &token[open + 1..token.len().saturating_sub(1).max(open + 1)];
                for part in inner.split(',') {
                    if let Some(color) = first_color(part) {
                        return Some(color);
                    }
                }
            }
        }
    }
    None
}

fn box_values(value: &str, font: f32, parent_font: f32) -> Option<[Length; 4]> {
    let list: Vec<Length> = tokens(value).iter().map(|t| parse_length(t, font, parent_font)).collect::<Option<Vec<_>>>()?;
    Some(match list.len() {
        1 => [list[0]; 4],
        2 => [list[0], list[1], list[0], list[1]],
        3 => [list[0], list[1], list[2], list[1]],
        4 => [list[0], list[1], list[2], list[3]],
        _ => return None,
    })
}

fn border_width(token: &str) -> Option<f32> {
    match token {
        "thin" => Some(1.0),
        "medium" => Some(3.0),
        "thick" => Some(5.0),
        _ => match parse_length(token, 16.0, 16.0)? {
            Length::Px(px) => Some(px),
            _ => None,
        },
    }
}

/// Rewrites `vw`, `vh`, `vmin` and `vmax` lengths into pixels for a viewport of `(width, height)`.
fn expand_viewport_units(value: &str, viewport: (f32, f32)) -> String {
    if !(value.contains("vw") || value.contains("vh") || value.contains("vmin") || value.contains("vmax")) {
        return value.to_string();
    }
    let mut out = String::new();
    let bytes = value.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.' || (i == start && bytes[i] == b'-')) {
            i += 1;
        }
        if i > start {
            let number = value[start..i].parse::<f32>().ok();
            let rest = &value[i..];
            let unit = ["vmin", "vmax", "vw", "vh"].into_iter().find(|u| rest.starts_with(u));
            if let (Some(n), Some(unit)) = (number, unit) {
                let base = match unit {
                    "vw" => viewport.0,
                    "vh" => viewport.1,
                    "vmin" => viewport.0.min(viewport.1),
                    _ => viewport.0.max(viewport.1),
                };
                out.push_str(&format!("{}px", n * base / 100.0));
                i += unit.len();
                continue;
            }
            out.push_str(&value[start..i]);
        } else {
            let ch = value[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn apply(style: &mut Style, parent: &Style, decl: &Declaration, viewport: (f32, f32)) {
    let expanded = expand_viewport_units(&decl.value, viewport);
    let value = expanded.trim();
    let lower = value.to_ascii_lowercase();
    let font = style.font_size;
    let name = decl.name.as_str();
    if lower == "inherit" {
        match name {
            "color" => style.color = parent.color,
            "font-size" => style.font_size = parent.font_size,
            "font-weight" => style.bold = parent.bold,
            "font-style" => style.italic = parent.italic,
            "background-color" | "background" => style.background = parent.background,
            "text-align" => style.align = parent.align,
            "display" => style.display = parent.display,
            _ => {}
        }
        return;
    }
    match name {
        "display" => {
            style.display = match lower.as_str() {
                "none" => Display::None,
                "block" | "flex" | "grid" | "flow-root" | "contents" => Display::Block,
                "inline" => Display::Inline,
                "inline-block" | "inline-flex" | "inline-grid" => Display::InlineBlock,
                "list-item" => Display::ListItem,
                "table" | "inline-table" => Display::Table,
                "table-row-group" | "table-header-group" | "table-footer-group" => Display::TableRowGroup,
                "table-row" => Display::TableRow,
                "table-cell" => Display::TableCell,
                "table-column" | "table-column-group" | "table-caption" => Display::Block,
                _ => style.display,
            }
        }
        "color" => {
            if let Some(color) = parse_color(value) {
                style.color = color;
            }
        }
        "background-color" => {
            if let Some(color) = parse_color(value) {
                style.background = color;
            }
        }
        "background" => {
            if lower == "none" {
                style.background = 0;
            } else if let Some(color) = first_color(value) {
                style.background = color;
            }
        }
        "font-size" => {
            if let Some(size) = parse_font_size(value, parent.font_size) {
                style.font_size = size.max(1.0);
            }
        }
        "font-family" => {
            let lower = value.to_ascii_lowercase();
            if lower.contains("mono") {
                style.mono = true;
            } else if lower.contains("serif") || lower.contains("sans") || lower.contains("cursive") || lower.contains("system") {
                style.mono = false;
            }
        }
        "font-weight" => {
            style.bold = match lower.as_str() {
                "bold" | "bolder" => true,
                "normal" | "lighter" => false,
                number => number.parse::<u32>().map(|n| n >= 600).unwrap_or(style.bold),
            }
        }
        "font-style" => style.italic = matches!(lower.as_str(), "italic" | "oblique"),
        "font" => {
            for token in tokens(&lower) {
                let size_part = token.split('/').next().unwrap_or(token);
                match token {
                    "italic" | "oblique" => style.italic = true,
                    "bold" | "bolder" => style.bold = true,
                    "normal" => {}
                    _ => {
                        if let Ok(n) = token.parse::<u32>() {
                            style.bold = n >= 600;
                        } else if let Some(size) = parse_font_size(size_part, parent.font_size) {
                            style.font_size = size.max(1.0);
                            break;
                        }
                    }
                }
            }
        }
        "text-decoration" | "text-decoration-line" => {
            style.underline = lower.contains("underline");
            style.strike = lower.contains("line-through");
        }
        "text-align" => {
            style.align = match lower.as_str() {
                "center" => Align::Center,
                "right" | "end" => Align::Right,
                _ => Align::Left,
            }
        }
        "text-transform" => {
            style.transform = match lower.as_str() {
                "uppercase" => Transform::Upper,
                "lowercase" => Transform::Lower,
                "capitalize" => Transform::Capitalize,
                _ => Transform::None,
            }
        }
        "line-height" => {
            style.line_height = if lower == "normal" {
                LineHeight::Normal
            } else if let Ok(factor) = lower.parse::<f32>() {
                LineHeight::Factor(factor)
            } else {
                match parse_length(&lower, font, parent.font_size) {
                    Some(Length::Px(px)) => LineHeight::Px(px),
                    Some(Length::Percent(p)) => LineHeight::Factor(p / 100.0),
                    _ => style.line_height,
                }
            }
        }
        "margin" => {
            if let Some(v) = box_values(&lower, font, parent.font_size) {
                style.margin = v;
            }
        }
        "padding" => {
            if let Some(v) = box_values(&lower, font, parent.font_size) {
                style.padding = v;
            }
        }
        "margin-top" | "margin-right" | "margin-bottom" | "margin-left" | "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => {
            let side = match name.rsplit('-').next().unwrap_or("") {
                "top" => 0,
                "right" => 1,
                "bottom" => 2,
                _ => 3,
            };
            if let Some(length) = parse_length(&lower, font, parent.font_size) {
                if name.starts_with("margin") {
                    style.margin[side] = length;
                } else {
                    style.padding[side] = length;
                }
            }
        }
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let sides: &[usize] = match name {
                "border-top" => &[0],
                "border-right" => &[1],
                "border-bottom" => &[2],
                "border-left" => &[3],
                _ => &[0, 1, 2, 3],
            };
            let (mut width, mut color, mut none) = (None, None, false);
            for token in tokens(&lower) {
                if matches!(token, "none" | "hidden") {
                    none = true;
                } else if let Some(w) = border_width(token) {
                    width = Some(w);
                } else if let Some(c) = parse_color(token) {
                    color = Some(c);
                }
            }
            for &side in sides {
                style.border[side] = if none { 0.0 } else { width.unwrap_or(3.0) };
                style.border_color[side] = color.unwrap_or(CURRENT);
            }
        }
        "border-width" => {
            if let Some(v) = tokens(&lower).iter().map(|t| border_width(t)).collect::<Option<Vec<f32>>>() {
                let v = match v.len() {
                    1 => [v[0]; 4],
                    2 => [v[0], v[1], v[0], v[1]],
                    3 => [v[0], v[1], v[2], v[1]],
                    4 => [v[0], v[1], v[2], v[3]],
                    _ => return,
                };
                style.border = v;
            }
        }
        "border-color" => {
            if let Some(color) = first_color(&lower) {
                style.border_color = [color; 4];
            }
        }
        "border-style" => {
            if matches!(lower.as_str(), "none" | "hidden") {
                style.border = [0.0; 4];
            }
        }
        "border-top-width" | "border-right-width" | "border-bottom-width" | "border-left-width" => {
            let side = match name.split('-').nth(1).unwrap_or("") { "top" => 0, "right" => 1, "bottom" => 2, _ => 3 };
            if let Some(w) = border_width(&lower) {
                style.border[side] = w;
            }
        }
        "border-top-color" | "border-right-color" | "border-bottom-color" | "border-left-color" => {
            let side = match name.split('-').nth(1).unwrap_or("") { "top" => 0, "right" => 1, "bottom" => 2, _ => 3 };
            if let Some(c) = parse_color(&lower) {
                style.border_color[side] = c;
            }
        }
        "width" => style.width = parse_length(&lower, font, parent.font_size).unwrap_or(style.width),
        "height" => style.height = parse_length(&lower, font, parent.font_size).unwrap_or(style.height),
        "max-width" => style.max_width = parse_length(&lower, font, parent.font_size).unwrap_or(style.max_width),
        "min-width" => style.min_width = parse_length(&lower, font, parent.font_size).unwrap_or(style.min_width),
        "white-space" => {
            style.white_space = match lower.as_str() {
                "pre" | "pre-wrap" | "pre-line" => WhiteSpace::Pre,
                "nowrap" => WhiteSpace::NoWrap,
                _ => WhiteSpace::Normal,
            }
        }
        "list-style" | "list-style-type" => {
            for token in tokens(&lower) {
                match token {
                    "none" => style.list_style = ListStyle::None,
                    "disc" => style.list_style = ListStyle::Disc,
                    "circle" => style.list_style = ListStyle::Circle,
                    "square" => style.list_style = ListStyle::Square,
                    t if t.starts_with("decimal") || t.starts_with("lower-") || t.starts_with("upper-") => style.list_style = ListStyle::Decimal,
                    _ => {}
                }
            }
        }
        "visibility" => style.visible = !matches!(lower.as_str(), "hidden" | "collapse"),
        "opacity" => {
            if lower.parse::<f32>().is_ok_and(|o| o == 0.0) {
                style.visible = false;
            }
        }
        _ => {}
    }
}

/// Computes the style of every node. `author` are the page's stylesheets in source order.
pub fn compute(dom: &Dom, author: &[Stylesheet], width: i32, height: i32) -> Vec<Style> {
    let viewport = (width as f32, height as f32);
    let ua = css::parse_stylesheet(UA_CSS, width);
    let mut styles: Vec<Style> = Vec::with_capacity(dom.nodes.len());
    for id in 0..dom.nodes.len() {
        let parent = dom.nodes[id].parent.map(|p| &styles[p]);
        let base = parent.map_or_else(Style::root, Style::inherit);
        let style = match &dom.nodes[id].kind {
            NodeKind::Element { .. } => {
                let parent_style = parent.cloned().unwrap_or_else(Style::root);
                let mut style = base;
                let hints = presentational(dom, id);
                let inline = dom.attr(id, "style").map(parse_declarations).unwrap_or_default();
                let mut found: Vec<((u8, u8, u32, u32), &Declaration)> = Vec::new();
                let mut order = 0u32;
                for hint in &hints {
                    found.push(((0, 0, 0, order), hint));
                    order += 1;
                }
                for (origin, sheet) in core::iter::once(&ua).chain(author.iter()).enumerate() {
                    let origin = if origin == 0 { 1u8 } else { 2u8 };
                    for rule in &sheet.rules {
                        let best = rule.selectors.iter().filter(|s| css::matches(dom, id, s)).map(|s| s.specificity).max();
                        if let Some(specificity) = best {
                            for declaration in &rule.declarations {
                                found.push(((declaration.important as u8, origin, specificity, order), declaration));
                                order += 1;
                            }
                        }
                    }
                }
                for declaration in &inline {
                    found.push(((declaration.important as u8, 3, 0, order), declaration));
                    order += 1;
                }
                found.sort_by_key(|(key, _)| *key);
                // Font size first, so em units in the other properties see the final size.
                for (_, declaration) in found.iter().filter(|(_, d)| d.name == "font-size" || d.name == "font") {
                    apply(&mut style, &parent_style, declaration, viewport);
                }
                for (_, declaration) in found.iter().filter(|(_, d)| d.name != "font-size") {
                    apply(&mut style, &parent_style, declaration, viewport);
                }
                for side in 0..4 {
                    if style.border_color[side] == CURRENT {
                        style.border_color[side] = style.color;
                    }
                }
                style
            }
            _ => Style { display: Display::Inline, ..base },
        };
        styles.push(style);
    }
    styles
}
