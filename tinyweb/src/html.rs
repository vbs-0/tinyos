//! A forgiving HTML parser: a tokenizer and a small tree builder. It does not implement the whole
//! HTML5 algorithm; it handles what real pages need to render: void elements, raw text elements,
//! entities, implied end tags and a synthesised `html`, `head` and `body`.

use crate::dom::{Dom, NodeId, NodeKind, ROOT};
use alloc::string::{String, ToString};
use alloc::vec::Vec;

const ENTITIES: &[(&str, &str)] = &[
    ("amp", "&"), ("lt", "<"), ("gt", ">"), ("quot", "\""), ("apos", "'"), ("nbsp", "\u{a0}"),
    ("copy", "\u{a9}"), ("reg", "\u{ae}"), ("trade", "\u{2122}"), ("mdash", "\u{2014}"), ("ndash", "\u{2013}"),
    ("hellip", "\u{2026}"), ("laquo", "\u{ab}"), ("raquo", "\u{bb}"), ("lsquo", "\u{2018}"), ("rsquo", "\u{2019}"),
    ("ldquo", "\u{201c}"), ("rdquo", "\u{201d}"), ("bull", "\u{2022}"), ("middot", "\u{b7}"), ("times", "\u{d7}"),
    ("divide", "\u{f7}"), ("deg", "\u{b0}"), ("plusmn", "\u{b1}"), ("frac12", "\u{bd}"), ("frac14", "\u{bc}"),
    ("frac34", "\u{be}"), ("euro", "\u{20ac}"), ("pound", "\u{a3}"), ("yen", "\u{a5}"), ("cent", "\u{a2}"),
    ("sect", "\u{a7}"), ("para", "\u{b6}"), ("larr", "\u{2190}"), ("rarr", "\u{2192}"), ("uarr", "\u{2191}"),
    ("darr", "\u{2193}"), ("hearts", "\u{2665}"), ("eacute", "\u{e9}"), ("egrave", "\u{e8}"), ("aacute", "\u{e1}"),
    ("agrave", "\u{e0}"), ("ouml", "\u{f6}"), ("uuml", "\u{fc}"), ("auml", "\u{e4}"), ("szlig", "\u{df}"),
    ("ntilde", "\u{f1}"), ("ccedil", "\u{e7}"), ("ensp", " "), ("emsp", " "), ("thinsp", " "), ("shy", ""),
];

/// Replaces `&name;`, `&#123;` and `&#x1F;` with the characters they stand for.
pub fn decode_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let decoded = rest[1..].find(';').filter(|&end| end <= 10).and_then(|end| {
            let name = &rest[1..1 + end];
            let text = if let Some(number) = name.strip_prefix('#') {
                let code = match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => number.parse::<u32>().ok(),
                };
                code.and_then(char::from_u32).map(|c| c.to_string())
            } else {
                ENTITIES.iter().find(|(key, _)| *key == name).map(|(_, value)| value.to_string())
            };
            text.map(|text| (text, end + 2))
        });
        match decoded {
            Some((text, used)) => {
                out.push_str(&text);
                rest = &rest[used..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

enum Token {
    Start { name: String, attrs: Vec<(String, String)>, self_closing: bool },
    End(String),
    Text(String),
}

fn find_ci(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    (from..=hay.len() - needle.len()).find(|&at| hay[at..at + needle.len()].eq_ignore_ascii_case(needle))
}

fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b':')
}

fn tokenize(src: &str) -> Vec<Token> {
    let bytes = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut text_start = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' || i + 1 >= bytes.len() {
            i += 1;
            continue;
        }
        let next = bytes[i + 1];
        if !(next == b'!' || next == b'?' || next == b'/' || next.is_ascii_alphabetic()) {
            i += 1;
            continue;
        }
        if text_start < i {
            out.push(Token::Text(decode_entities(&src[text_start..i])));
        }
        if src[i..].starts_with("<!--") {
            i = match src[i + 4..].find("-->") {
                Some(end) => i + 4 + end + 3,
                None => bytes.len(),
            };
        } else if next == b'!' || next == b'?' {
            i = bytes[i..].iter().position(|&b| b == b'>').map_or(bytes.len(), |end| i + end + 1);
        } else if next == b'/' {
            let mut j = i + 2;
            while j < bytes.len() && is_name_byte(bytes[j]) {
                j += 1;
            }
            let name = src[i + 2..j].to_ascii_lowercase();
            i = bytes[j..].iter().position(|&b| b == b'>').map_or(bytes.len(), |end| j + end + 1);
            if !name.is_empty() {
                out.push(Token::End(name));
            }
        } else {
            let mut j = i + 1;
            while j < bytes.len() && is_name_byte(bytes[j]) {
                j += 1;
            }
            let name = src[i + 1..j].to_ascii_lowercase();
            let mut attrs = Vec::new();
            let mut self_closing = false;
            loop {
                while j < bytes.len() && (bytes[j].is_ascii_whitespace() || bytes[j] == b'/') {
                    self_closing = bytes[j] == b'/';
                    j += 1;
                }
                if j >= bytes.len() {
                    break;
                }
                if bytes[j] == b'>' {
                    j += 1;
                    break;
                }
                self_closing = false;
                let start = j;
                while j < bytes.len() && !bytes[j].is_ascii_whitespace() && !matches!(bytes[j], b'=' | b'>' | b'/') {
                    j += 1;
                }
                let key = src[start..j].to_ascii_lowercase();
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                let mut value = String::new();
                if j < bytes.len() && bytes[j] == b'=' {
                    j += 1;
                    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j < bytes.len() && (bytes[j] == b'"' || bytes[j] == b'\'') {
                        let quote = bytes[j];
                        let from = j + 1;
                        let end = bytes[from..].iter().position(|&b| b == quote).map_or(bytes.len(), |end| from + end);
                        value = decode_entities(&src[from..end]);
                        j = (end + 1).min(bytes.len());
                    } else {
                        let from = j;
                        while j < bytes.len() && !bytes[j].is_ascii_whitespace() && bytes[j] != b'>' {
                            j += 1;
                        }
                        value = decode_entities(&src[from..j]);
                    }
                }
                if !key.is_empty() && !attrs.iter().any(|(existing, _)| *existing == key) {
                    attrs.push((key, value));
                }
            }
            i = j;
            let raw = matches!(name.as_str(), "script" | "style" | "textarea" | "title");
            out.push(Token::Start { name: name.clone(), attrs, self_closing });
            if raw && !self_closing {
                let needle = alloc::format!("</{name}");
                let end = find_ci(bytes, needle.as_bytes(), i).unwrap_or(bytes.len());
                if i < end {
                    let body = &src[i..end];
                    out.push(Token::Text(if name == "script" || name == "style" { body.to_string() } else { decode_entities(body) }));
                }
                i = bytes[end..].iter().position(|&b| b == b'>').map_or(bytes.len(), |gt| end + gt + 1);
                out.push(Token::End(name));
            }
        }
        text_start = i;
    }
    if text_start < bytes.len() {
        out.push(Token::Text(decode_entities(&src[text_start..])));
    }
    out
}

fn is_void(tag: &str) -> bool {
    matches!(tag, "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta" | "param" | "source" | "track" | "wbr")
}

fn closes_p(tag: &str) -> bool {
    matches!(
        tag,
        "address" | "article" | "aside" | "blockquote" | "center" | "details" | "dir" | "div" | "dl" | "fieldset" | "figcaption"
            | "figure" | "footer" | "form" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "header" | "hr" | "main" | "menu" | "nav"
            | "ol" | "p" | "pre" | "section" | "table" | "ul" | "li" | "dd" | "dt"
    )
}

fn is_head_tag(tag: &str) -> bool {
    matches!(tag, "title" | "meta" | "link" | "style" | "script" | "base")
}

fn is_boundary(tag: &str) -> bool {
    matches!(tag, "table" | "td" | "th" | "caption" | "button" | "object" | "body" | "html")
}

struct Builder {
    dom: Dom,
    stack: Vec<NodeId>,
    html: NodeId,
    head: Option<NodeId>,
    body: Option<NodeId>,
}

impl Builder {
    fn new() -> Builder {
        let mut dom = Dom::new();
        let html = dom.add(ROOT, NodeKind::Element { tag: "html".to_string(), attrs: Vec::new() });
        Builder { dom, stack: alloc::vec![html], html, head: None, body: None }
    }

    fn element(tag: &str, attrs: Vec<(String, String)>) -> NodeKind {
        NodeKind::Element { tag: tag.to_string(), attrs }
    }

    fn tag_at(&self, depth: usize) -> &str {
        self.dom.tag(self.stack[depth]).unwrap_or("")
    }

    fn open_head(&mut self) -> NodeId {
        let head = match self.head {
            Some(head) => head,
            None => {
                let head = self.dom.add(self.html, Self::element("head", Vec::new()));
                self.head = Some(head);
                head
            }
        };
        self.stack.truncate(1);
        self.stack.push(head);
        head
    }

    fn open_body(&mut self, attrs: Vec<(String, String)>) {
        if self.body.is_none() {
            let body = self.dom.add(self.html, Self::element("body", attrs));
            self.body = Some(body);
            self.stack.truncate(1);
            self.stack.push(body);
        }
    }

    fn insert(&mut self, tag: &str, attrs: Vec<(String, String)>, void: bool) {
        let parent = *self.stack.last().unwrap();
        let id = self.dom.add(parent, Self::element(tag, attrs));
        if !void {
            self.stack.push(id);
        }
    }

    /// Pops open elements down to (and including) the nearest one named in `tags`, giving up at a `stops` element.
    fn pop_to(&mut self, tags: &[&str], stops: &[&str]) {
        for depth in (1..self.stack.len()).rev() {
            let name = self.tag_at(depth);
            if tags.contains(&name) {
                self.stack.truncate(depth);
                return;
            }
            if stops.contains(&name) {
                return;
            }
        }
    }

    fn start(&mut self, name: &str, attrs: Vec<(String, String)>, self_closing: bool) {
        match name {
            "html" => return,
            "head" => {
                if self.body.is_none() {
                    self.open_head();
                }
                return;
            }
            "body" => {
                if self.body.is_none() {
                    self.open_body(attrs);
                }
                return;
            }
            _ => {}
        }
        if self.body.is_none() {
            if is_head_tag(name) {
                self.open_head();
                self.insert(name, attrs, is_void(name));
                return;
            }
            self.open_body(Vec::new());
        }
        if closes_p(name) {
            self.pop_to(&["p"], &["table", "td", "th", "caption", "button", "object", "body", "html"]);
        }
        match name {
            "li" => self.pop_to(&["li"], &["ul", "ol", "menu", "dir", "table", "td", "th", "body", "html"]),
            "dt" | "dd" => self.pop_to(&["dt", "dd"], &["dl", "table", "td", "th", "body", "html"]),
            "tr" => {
                self.pop_to(&["tr"], &["table", "tbody", "thead", "tfoot", "body", "html"]);
                if self.tag_at(self.stack.len() - 1) == "table" {
                    self.insert("tbody", Vec::new(), false);
                }
            }
            "td" | "th" => self.pop_to(&["td", "th"], &["tr", "table", "body", "html"]),
            "thead" | "tbody" | "tfoot" => self.pop_to(&["thead", "tbody", "tfoot"], &["table", "body", "html"]),
            "option" => self.pop_to(&["option"], &["select", "body", "html"]),
            "a" => self.pop_to(&["a"], &["table", "td", "th", "button", "body", "html"]),
            _ => {}
        }
        let void = is_void(name) || (self_closing && matches!(name, "path" | "circle" | "rect" | "line" | "use" | "source"));
        self.insert(name, attrs, void);
    }

    fn end(&mut self, name: &str) {
        match name {
            "html" | "body" => return,
            "head" => {
                if self.body.is_none() {
                    self.stack.truncate(1);
                }
                return;
            }
            "br" => {
                self.start("br", Vec::new(), true);
                return;
            }
            _ => {}
        }
        let Some(depth) = (1..self.stack.len()).rev().find(|&depth| self.tag_at(depth) == name) else {
            if name == "p" && self.body.is_some() {
                self.insert("p", Vec::new(), false);
                self.stack.pop();
            }
            return;
        };
        if !is_boundary(name) && (depth + 1..self.stack.len()).any(|inner| is_boundary(self.tag_at(inner))) {
            return;
        }
        self.stack.truncate(depth);
    }

    fn text(&mut self, text: String) {
        if self.body.is_none() {
            if text.trim().is_empty() {
                return;
            }
            let in_head = self.stack.len() > 1 && self.tag_at(self.stack.len() - 1) != "html";
            if !in_head {
                self.open_body(Vec::new());
            }
        }
        let parent = *self.stack.last().unwrap();
        if let Some(&last) = self.dom.nodes[parent].children.last() {
            if let NodeKind::Text(existing) = &mut self.dom.nodes[last].kind {
                existing.push_str(&text);
                return;
            }
        }
        self.dom.add(parent, NodeKind::Text(text));
    }
}

/// Parses a document. Never fails: broken markup becomes the tree a browser would roughly build.
pub fn parse(source: &str) -> Dom {
    let mut builder = Builder::new();
    for token in tokenize(source) {
        match token {
            Token::Start { name, attrs, self_closing } => builder.start(&name, attrs, self_closing),
            Token::End(name) => builder.end(&name),
            Token::Text(text) => builder.text(text),
        }
    }
    builder.open_body(Vec::new());
    builder.dom
}
