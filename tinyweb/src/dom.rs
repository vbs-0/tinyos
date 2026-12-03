//! A flat arena DOM: nodes refer to each other by index, so there is no `Rc`, no `RefCell` and no
//! unsafe code.

use alloc::string::String;
use alloc::vec::Vec;

pub type NodeId = usize;

pub enum NodeKind {
    Document,
    Element { tag: String, attrs: Vec<(String, String)> },
    Text(String),
}

pub struct Node {
    pub kind: NodeKind,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
}

pub struct Dom {
    pub nodes: Vec<Node>,
}

pub const ROOT: NodeId = 0;

impl Dom {
    pub fn new() -> Dom {
        Dom { nodes: alloc::vec![Node { kind: NodeKind::Document, parent: None, children: Vec::new() }] }
    }

    pub fn add(&mut self, parent: NodeId, kind: NodeKind) -> NodeId {
        let id = self.nodes.len();
        self.nodes.push(Node { kind, parent: Some(parent), children: Vec::new() });
        self.nodes[parent].children.push(id);
        id
    }

    pub fn tag(&self, id: NodeId) -> Option<&str> {
        match &self.nodes[id].kind {
            NodeKind::Element { tag, .. } => Some(tag),
            _ => None,
        }
    }

    pub fn attr(&self, id: NodeId, name: &str) -> Option<&str> {
        match &self.nodes[id].kind {
            NodeKind::Element { attrs, .. } => attrs.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str()),
            _ => None,
        }
    }

    pub fn text(&self, id: NodeId) -> Option<&str> {
        match &self.nodes[id].kind {
            NodeKind::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn is_element(&self, id: NodeId) -> bool {
        matches!(self.nodes[id].kind, NodeKind::Element { .. })
    }

    /// All text below a node, concatenated.
    pub fn text_content(&self, id: NodeId) -> String {
        let mut out = String::new();
        self.collect_text(id, &mut out);
        out
    }

    fn collect_text(&self, id: NodeId, out: &mut String) {
        if let Some(text) = self.text(id) {
            out.push_str(text);
        }
        for &child in &self.nodes[id].children {
            self.collect_text(child, out);
        }
    }

    /// The first element with this tag, in document order.
    pub fn find(&self, tag: &str) -> Option<NodeId> {
        (0..self.nodes.len()).find(|&id| self.tag(id) == Some(tag))
    }

    /// Every element with this tag, in document order.
    pub fn find_all(&self, tag: &str) -> Vec<NodeId> {
        (0..self.nodes.len()).filter(|&id| self.tag(id) == Some(tag)).collect()
    }

    pub fn element_children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.nodes[id].children.iter().copied().filter(|&child| self.is_element(child))
    }
}

impl Default for Dom {
    fn default() -> Self {
        Dom::new()
    }
}
