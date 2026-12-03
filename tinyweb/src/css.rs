//! A CSS parser for the parts of CSS the engine understands, and selector matching.

use crate::dom::{Dom, NodeId};
use alloc::string::{String, ToString};
use alloc::vec::Vec;

#[derive(Clone)]
pub struct Declaration {
    pub name: String,
    pub value: String,
    pub important: bool,
}

pub struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
}

#[derive(Default)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Combinator {
    Descendant,
    Child,
    Adjacent,
    Sibling,
}

pub enum AttrOp {
    Exists,
    Equals,
    Includes,
    DashMatch,
    Prefix,
    Suffix,
    Contains,
}

pub struct AttrSel {
    pub name: String,
    pub op: AttrOp,
    pub value: String,
}

#[derive(PartialEq)]
pub enum Pseudo {
    FirstChild,
    LastChild,
    Link,
    Root,
    Empty,
    /// A state that never holds on a static page (`:hover`, `:focus`, ...).
    Never,
}

#[derive(Default)]
pub struct Compound {
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub attrs: Vec<AttrSel>,
    pub pseudos: Vec<Pseudo>,
}

pub struct Selector {
    /// Each compound with the combinator that joins it to the one before it.
    pub parts: Vec<(Combinator, Compound)>,
    pub specificity: u32,
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = match rest[start + 2..].find("*/") {
            Some(end) => &rest[start + 2 + end + 2..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// Index just past the `}` that closes a block whose `{` is at `open`.
fn block_end(css: &[u8], open: usize) -> usize {
    let (mut depth, mut i, mut quote) = (0usize, open, 0u8);
    while i < css.len() {
        let c = css[i];
        if quote != 0 {
            if c == b'\\' {
                i += 1;
            } else if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b'{' {
            depth += 1;
        } else if c == b'}' {
            depth -= 1;
            if depth == 0 {
                return i + 1;
            }
        }
        i += 1;
    }
    css.len()
}

/// Splits on a separator that is not inside quotes, parentheses or brackets.
fn split_top(text: &str, separator: u8) -> Vec<&str> {
    let (mut parts, mut depth, mut quote, mut start) = (Vec::new(), 0i32, 0u8, 0usize);
    for (i, &c) in text.as_bytes().iter().enumerate() {
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b'(' || c == b'[' {
            depth += 1;
        } else if c == b')' || c == b']' {
            depth -= 1;
        } else if c == separator && depth == 0 {
            parts.push(&text[start..i]);
            start = i + 1;
        }
    }
    parts.push(&text[start..]);
    parts
}

pub fn parse_declarations(text: &str) -> Vec<Declaration> {
    let mut out = Vec::new();
    for part in split_top(text, b';') {
        let Some((name, value)) = part.split_once(':') else { continue };
        let name = name.trim().to_ascii_lowercase();
        let mut value = value.trim();
        let mut important = false;
        if let Some(at) = value.rfind('!') {
            if value[at + 1..].trim().eq_ignore_ascii_case("important") {
                important = true;
                value = value[..at].trim();
            }
        }
        if !name.is_empty() && !value.is_empty() {
            out.push(Declaration { name, value: value.to_string(), important });
        }
    }
    out
}

/// Evaluates the small subset of media queries that matter for a screen of `width` pixels.
fn media_matches(query: &str, width: i32) -> bool {
    let query = query.trim().to_ascii_lowercase();
    if query.is_empty() {
        return true;
    }
    split_top(&query, b',').iter().any(|alternative| {
        let alternative = alternative.trim();
        if alternative.starts_with("not ") || alternative.contains("print") && !alternative.contains("screen") {
            return false;
        }
        alternative.split("and").all(|condition| {
            let condition = condition.trim().trim_start_matches("only ").trim();
            if let Some(inner) = condition.strip_prefix('(').and_then(|c| c.strip_suffix(')')) {
                let Some((feature, value)) = inner.split_once(':') else { return false };
                let pixels = parse_px(value.trim());
                match (feature.trim(), pixels) {
                    ("max-width", Some(limit)) => width <= limit,
                    ("min-width", Some(limit)) => width >= limit,
                    _ => false,
                }
            } else {
                matches!(condition, "" | "screen" | "all")
            }
        })
    })
}

fn parse_px(value: &str) -> Option<i32> {
    let value = value.trim();
    if let Some(px) = value.strip_suffix("px") {
        return px.trim().parse::<f32>().ok().map(|v| v as i32);
    }
    if let Some(em) = value.strip_suffix("em") {
        return em.trim().parse::<f32>().ok().map(|v| (v * 16.0) as i32);
    }
    None
}

pub fn parse_stylesheet(css: &str, width: i32) -> Stylesheet {
    let mut sheet = Stylesheet::default();
    parse_into(&strip_comments(css), width, &mut sheet);
    sheet
}

fn parse_into(css: &str, width: i32, sheet: &mut Stylesheet) {
    let bytes = css.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if css[i..].starts_with("<!--") {
            i += 4;
            continue;
        }
        if css[i..].starts_with("-->") {
            i += 3;
            continue;
        }
        let open = bytes[i..].iter().position(|&b| b == b'{').map(|p| i + p);
        let semi = bytes[i..].iter().position(|&b| b == b';').map(|p| i + p);
        if bytes[i] == b'@' {
            match (open, semi) {
                (Some(open), semi) if semi.is_none_or(|semi| open < semi) => {
                    let end = block_end(bytes, open);
                    let prelude = css[i..open].trim();
                    if let Some(query) = prelude.strip_prefix("@media") {
                        if media_matches(query, width) {
                            parse_into(&css[open + 1..end.saturating_sub(1).max(open + 1)], width, sheet);
                        }
                    }
                    i = end;
                }
                (_, Some(semi)) => i = semi + 1,
                _ => break,
            }
            continue;
        }
        let Some(open) = open else { break };
        let end = block_end(bytes, open);
        let selectors = parse_selector_list(&css[i..open]);
        let declarations = parse_declarations(&css[open + 1..end.saturating_sub(1).max(open + 1)]);
        if !selectors.is_empty() && !declarations.is_empty() {
            sheet.rules.push(Rule { selectors, declarations });
        }
        i = end;
    }
}

pub fn parse_selector_list(text: &str) -> Vec<Selector> {
    split_top(text, b',').into_iter().filter_map(|part| parse_selector(part.trim())).collect()
}

fn is_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' || byte >= 0x80
}

fn parse_selector(text: &str) -> Option<Selector> {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut parts: Vec<(Combinator, Compound)> = Vec::new();
    let mut combinator = Combinator::Descendant;
    let mut i = 0;
    let mut specificity = 0u32;
    while i < bytes.len() {
        let mut spaced = false;
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || matches!(bytes[i], b'>' | b'+' | b'~')) {
            match bytes[i] {
                b'>' => combinator = Combinator::Child,
                b'+' => combinator = Combinator::Adjacent,
                b'~' => combinator = Combinator::Sibling,
                _ => spaced = true,
            }
            i += 1;
        }
        if spaced && !parts.is_empty() && combinator == Combinator::Descendant {
            combinator = Combinator::Descendant;
        }
        if i >= bytes.len() {
            break;
        }
        let mut compound = Compound::default();
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b'>' | b'+' | b'~') {
            match bytes[i] {
                b'*' => i += 1,
                b'.' | b'#' => {
                    let kind = bytes[i];
                    let from = i + 1;
                    i = from;
                    while i < bytes.len() && is_ident(bytes[i]) {
                        i += 1;
                    }
                    let name = text[from..i].to_string();
                    if name.is_empty() {
                        return None;
                    }
                    if kind == b'.' {
                        compound.classes.push(name);
                        specificity += 100;
                    } else {
                        compound.id = Some(name);
                        specificity += 10_000;
                    }
                }
                b'[' => {
                    let end = bytes[i..].iter().position(|&b| b == b']')? + i;
                    let inner = &text[i + 1..end];
                    let (name, op, value) = if let Some(at) = inner.find(['=']) {
                        let (op, name_end) = match inner.as_bytes().get(at.wrapping_sub(1)) {
                            Some(b'~') => (AttrOp::Includes, at - 1),
                            Some(b'|') => (AttrOp::DashMatch, at - 1),
                            Some(b'^') => (AttrOp::Prefix, at - 1),
                            Some(b'$') => (AttrOp::Suffix, at - 1),
                            Some(b'*') => (AttrOp::Contains, at - 1),
                            _ => (AttrOp::Equals, at),
                        };
                        let value = inner[at + 1..].trim().trim_matches(|c| c == '"' || c == '\'').to_string();
                        (inner[..name_end].trim().to_ascii_lowercase(), op, value)
                    } else {
                        (inner.trim().to_ascii_lowercase(), AttrOp::Exists, String::new())
                    };
                    compound.attrs.push(AttrSel { name, op, value });
                    specificity += 100;
                    i = end + 1;
                }
                b':' => {
                    if bytes.get(i + 1) == Some(&b':') {
                        return None;
                    }
                    let from = i + 1;
                    i = from;
                    while i < bytes.len() && is_ident(bytes[i]) {
                        i += 1;
                    }
                    let name = text[from..i].to_ascii_lowercase();
                    if bytes.get(i) == Some(&b'(') {
                        return None;
                    }
                    let pseudo = match name.as_str() {
                        "first-child" => Pseudo::FirstChild,
                        "last-child" => Pseudo::LastChild,
                        "link" | "any-link" => Pseudo::Link,
                        "root" => Pseudo::Root,
                        "empty" => Pseudo::Empty,
                        "before" | "after" | "first-line" | "first-letter" => return None,
                        _ => Pseudo::Never,
                    };
                    compound.pseudos.push(pseudo);
                    specificity += 100;
                }
                byte if is_ident(byte) => {
                    let from = i;
                    while i < bytes.len() && is_ident(bytes[i]) {
                        i += 1;
                    }
                    compound.tag = Some(text[from..i].to_ascii_lowercase());
                    specificity += 1;
                }
                _ => return None,
            }
        }
        if i == start {
            return None;
        }
        parts.push((combinator, compound));
        combinator = Combinator::Descendant;
    }
    if parts.is_empty() {
        None
    } else {
        Some(Selector { parts, specificity })
    }
}

fn element_parent(dom: &Dom, node: NodeId) -> Option<NodeId> {
    dom.nodes[node].parent.filter(|&parent| dom.is_element(parent))
}

fn previous_sibling(dom: &Dom, node: NodeId) -> Option<NodeId> {
    let parent = dom.nodes[node].parent?;
    let siblings = &dom.nodes[parent].children;
    let at = siblings.iter().position(|&s| s == node)?;
    siblings[..at].iter().rev().copied().find(|&s| dom.is_element(s))
}

fn compound_matches(dom: &Dom, node: NodeId, compound: &Compound) -> bool {
    if let Some(tag) = &compound.tag {
        if dom.tag(node) != Some(tag.as_str()) {
            return false;
        }
    }
    if let Some(id) = &compound.id {
        if dom.attr(node, "id") != Some(id.as_str()) {
            return false;
        }
    }
    if !compound.classes.is_empty() {
        let Some(classes) = dom.attr(node, "class") else { return false };
        if !compound.classes.iter().all(|wanted| classes.split_ascii_whitespace().any(|have| have == wanted)) {
            return false;
        }
    }
    for attr in &compound.attrs {
        let Some(value) = dom.attr(node, &attr.name) else { return false };
        let ok = match attr.op {
            AttrOp::Exists => true,
            AttrOp::Equals => value == attr.value,
            AttrOp::Includes => value.split_ascii_whitespace().any(|v| v == attr.value),
            AttrOp::DashMatch => value == attr.value || value.starts_with(&alloc::format!("{}-", attr.value)),
            AttrOp::Prefix => !attr.value.is_empty() && value.starts_with(attr.value.as_str()),
            AttrOp::Suffix => !attr.value.is_empty() && value.ends_with(attr.value.as_str()),
            AttrOp::Contains => !attr.value.is_empty() && value.contains(attr.value.as_str()),
        };
        if !ok {
            return false;
        }
    }
    for pseudo in &compound.pseudos {
        let ok = match pseudo {
            Pseudo::FirstChild => dom.nodes[node].parent.is_some_and(|p| dom.element_children(p).next() == Some(node)),
            Pseudo::LastChild => dom.nodes[node].parent.is_some_and(|p| dom.element_children(p).last() == Some(node)),
            Pseudo::Link => dom.tag(node) == Some("a") && dom.attr(node, "href").is_some(),
            Pseudo::Root => dom.tag(node) == Some("html"),
            Pseudo::Empty => dom.nodes[node].children.is_empty(),
            Pseudo::Never => false,
        };
        if !ok {
            return false;
        }
    }
    true
}

fn match_from(dom: &Dom, node: NodeId, parts: &[(Combinator, Compound)], index: usize) -> bool {
    if !compound_matches(dom, node, &parts[index].1) {
        return false;
    }
    if index == 0 {
        return true;
    }
    match parts[index].0 {
        Combinator::Child => element_parent(dom, node).is_some_and(|parent| match_from(dom, parent, parts, index - 1)),
        Combinator::Descendant => {
            let mut up = element_parent(dom, node);
            while let Some(ancestor) = up {
                if match_from(dom, ancestor, parts, index - 1) {
                    return true;
                }
                up = element_parent(dom, ancestor);
            }
            false
        }
        Combinator::Adjacent => previous_sibling(dom, node).is_some_and(|prev| match_from(dom, prev, parts, index - 1)),
        Combinator::Sibling => {
            let mut prev = previous_sibling(dom, node);
            while let Some(sibling) = prev {
                if match_from(dom, sibling, parts, index - 1) {
                    return true;
                }
                prev = previous_sibling(dom, sibling);
            }
            false
        }
    }
}

pub fn matches(dom: &Dom, node: NodeId, selector: &Selector) -> bool {
    match_from(dom, node, &selector.parts, selector.parts.len() - 1)
}

const NAMED_COLORS: &[(&str, u32)] = &[
    ("black", 0x000000), ("silver", 0xc0c0c0), ("gray", 0x808080), ("grey", 0x808080), ("white", 0xffffff),
    ("maroon", 0x800000), ("red", 0xff0000), ("purple", 0x800080), ("fuchsia", 0xff00ff), ("magenta", 0xff00ff),
    ("green", 0x008000), ("lime", 0x00ff00), ("olive", 0x808000), ("yellow", 0xffff00), ("navy", 0x000080),
    ("blue", 0x0000ff), ("teal", 0x008080), ("aqua", 0x00ffff), ("cyan", 0x00ffff), ("orange", 0xffa500),
    ("pink", 0xffc0cb), ("brown", 0xa52a2a), ("gold", 0xffd700), ("lightgray", 0xd3d3d3), ("lightgrey", 0xd3d3d3),
    ("darkgray", 0xa9a9a9), ("darkgrey", 0xa9a9a9), ("lightblue", 0xadd8e6), ("darkblue", 0x00008b),
    ("darkgreen", 0x006400), ("darkred", 0x8b0000), ("whitesmoke", 0xf5f5f5), ("gainsboro", 0xdcdcdc),
    ("crimson", 0xdc143c), ("indigo", 0x4b0082), ("violet", 0xee82ee), ("coral", 0xff7f50), ("salmon", 0xfa8072),
    ("tomato", 0xff6347), ("skyblue", 0x87ceeb), ("steelblue", 0x4682b4), ("royalblue", 0x4169e1),
    ("dodgerblue", 0x1e90ff), ("slategray", 0x708090), ("slategrey", 0x708090), ("orangered", 0xff4500),
    ("khaki", 0xf0e68c), ("beige", 0xf5f5dc), ("ivory", 0xfffff0), ("lavender", 0xe6e6fa), ("tan", 0xd2b48c),
    ("chocolate", 0xd2691e), ("rebeccapurple", 0x663399), ("deepskyblue", 0x00bfff), ("cornflowerblue", 0x6495ed),
    ("midnightblue", 0x191970), ("seagreen", 0x2e8b57), ("forestgreen", 0x228b22), ("limegreen", 0x32cd32),
    ("firebrick", 0xb22222), ("dimgray", 0x696969), ("dimgrey", 0x696969), ("lightyellow", 0xffffe0),
    ("aliceblue", 0xf0f8ff), ("ghostwhite", 0xf8f8ff), ("mintcream", 0xf5fffa), ("snow", 0xfffafa),
    ("honeydew", 0xf0fff0), ("lightgreen", 0x90ee90), ("darkorange", 0xff8c00), ("hotpink", 0xff69b4),
];

/// Parses a colour into `0xAARRGGBB`. `currentcolor` and unknown words give `None`.
pub fn parse_color(value: &str) -> Option<u32> {
    let value = value.trim().to_ascii_lowercase();
    if value == "transparent" {
        return Some(0);
    }
    if let Some(hex) = value.strip_prefix('#') {
        let digit = |c: char| c.to_digit(16);
        let digits: Vec<u32> = hex.chars().map(digit).collect::<Option<Vec<_>>>()?;
        return match digits.len() {
            3 => Some(0xff00_0000 | (digits[0] * 17) << 16 | (digits[1] * 17) << 8 | digits[2] * 17),
            4 => Some((digits[3] * 17) << 24 | (digits[0] * 17) << 16 | (digits[1] * 17) << 8 | digits[2] * 17),
            6 => Some(0xff00_0000 | digits.iter().fold(0, |acc, d| acc << 4 | d)),
            8 => {
                let rgb = digits[..6].iter().fold(0, |acc, d| acc << 4 | d);
                let alpha = digits[6] << 4 | digits[7];
                Some(alpha << 24 | rgb)
            }
            _ => None,
        };
    }
    if let Some(args) = value.strip_prefix("rgb").and_then(|rest| rest.trim_start_matches('a').strip_prefix('(')).and_then(|rest| rest.strip_suffix(')')) {
        let numbers: Vec<f32> = args
            .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
            .filter(|part| !part.is_empty())
            .map(|part| match part.strip_suffix('%') {
                Some(percent) => percent.parse::<f32>().map(|p| p * 2.55),
                None => part.parse::<f32>(),
            })
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        if numbers.len() < 3 {
            return None;
        }
        let channel = |v: f32| v.clamp(0.0, 255.0) as u32;
        let alpha = numbers.get(3).map_or(255, |a| {
            let a = if args.contains('%') && *a > 1.0 { *a / 2.55 / 100.0 } else { *a };
            (a.clamp(0.0, 1.0) * 255.0) as u32
        });
        return Some(alpha << 24 | channel(numbers[0]) << 16 | channel(numbers[1]) << 8 | channel(numbers[2]));
    }
    NAMED_COLORS.iter().find(|(name, _)| *name == value).map(|(_, rgb)| 0xff00_0000 | rgb)
}
