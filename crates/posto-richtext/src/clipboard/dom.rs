//! A small owned DOM: what ProseMirror's clipboard code reads from the
//! browser's DOM, built from html5ever's parse (through `dom_query`) or by
//! the serializer, and written back out as `innerHTML`.

use dom_query::{Document, NodeRef};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DomNode {
    Element(Element),
    Text(String),
    /// Comments, doctypes and the like, which the parser skips.
    Other,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Element {
    /// Lowercase tag name (`nodeName.toLowerCase()`).
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<DomNode>,
}

impl Element {
    pub fn new(name: &str) -> Element {
        Element {
            name: name.to_string(),
            attrs: Vec::new(),
            children: Vec::new(),
        }
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub fn has_attr(&self, name: &str) -> bool {
        self.attr(name).is_some()
    }

    /// `setAttribute`: replaces in place, or appends.
    pub fn set_attr(&mut self, name: &str, value: &str) {
        match self.attrs.iter_mut().find(|(key, _)| key == name) {
            Some(entry) => entry.1 = value.to_string(),
            None => self.attrs.push((name.to_string(), value.to_string())),
        }
    }

    pub fn has_class(&self, class: &str) -> bool {
        self.attr("class")
            .is_some_and(|classes| classes.split_ascii_whitespace().any(|c| c == class))
    }

    /// The first element child, `firstElementChild`.
    pub fn first_element_child(&self) -> Option<&Element> {
        self.children.iter().find_map(|child| match child {
            DomNode::Element(element) => Some(element),
            _ => None,
        })
    }

    /// The first descendant element (document order) matching `pred`,
    /// `querySelector`.
    pub fn query(&self, pred: &dyn Fn(&Element) -> bool) -> Option<&Element> {
        for child in &self.children {
            if let DomNode::Element(element) = child {
                if pred(element) {
                    return Some(element);
                }
                if let Some(found) = element.query(pred) {
                    return Some(found);
                }
            }
        }
        None
    }

    /// The declarations of the `style` attribute, later ones winning, as
    /// `element.style` exposes them. Property names are lowercased; values
    /// keep their case but lose `!important`.
    pub fn style(&self) -> Vec<(String, String)> {
        let mut result: Vec<(String, String)> = Vec::new();
        let Some(style) = self.attr("style") else {
            return result;
        };
        for declaration in split_declarations(style) {
            let Some((name, value)) = declaration.split_once(':') else {
                continue;
            };
            let name = name.trim().to_ascii_lowercase();
            let mut value = value.trim().to_string();
            if let Some(stripped) = value.strip_suffix("!important") {
                value = stripped.trim_end().to_string();
            }
            if name.is_empty() || value.is_empty() {
                continue;
            }
            result.retain(|(existing, _)| *existing != name);
            result.push((name, value));
        }
        result
    }

    /// `style.getPropertyValue(name)`, with the one shorthand the editor's
    /// rules care about filled in from its longhand.
    pub fn style_value(&self, name: &str) -> String {
        let style = self.style();
        let get = |key: &str| style.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
        match get(name) {
            Some(value) => value,
            None if name == "text-decoration" => get("text-decoration-line").unwrap_or_default(),
            None => String::new(),
        }
    }

    /// The concatenated text of all descendants, `textContent`.
    pub fn text_content(&self) -> String {
        let mut out = String::new();
        for child in &self.children {
            match child {
                DomNode::Text(text) => out.push_str(text),
                DomNode::Element(element) => out.push_str(&element.text_content()),
                DomNode::Other => {}
            }
        }
        out
    }

    pub fn inner_html(&self) -> String {
        let mut out = String::new();
        for child in &self.children {
            write_node(child, &self.name, &mut out);
        }
        out
    }
}

/// Splits a style attribute at semicolons outside quotes and parentheses.
fn split_declarations(style: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut quote: Option<char> = None;
    let mut depth = 0usize;
    for (index, c) in style.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None => match c {
                '"' | '\'' => quote = Some(c),
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                ';' if depth == 0 => {
                    parts.push(&style[start..index]);
                    start = index + 1;
                }
                _ => {}
            },
        }
    }
    parts.push(&style[start..]);
    parts
}

const VOID_ELEMENTS: [&str; 13] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

const RAW_TEXT_ELEMENTS: [&str; 7] = [
    "style",
    "script",
    "xmp",
    "iframe",
    "noembed",
    "noframes",
    "plaintext",
];

fn write_node(node: &DomNode, parent: &str, out: &mut String) {
    match node {
        DomNode::Text(text) => {
            if RAW_TEXT_ELEMENTS.contains(&parent) {
                out.push_str(text);
            } else {
                escape_into(text, false, out);
            }
        }
        DomNode::Element(element) => {
            out.push('<');
            out.push_str(&element.name);
            for (name, value) in &element.attrs {
                out.push(' ');
                out.push_str(name);
                out.push_str("=\"");
                escape_into(value, true, out);
                out.push('"');
            }
            out.push('>');
            if VOID_ELEMENTS.contains(&element.name.as_str()) {
                return;
            }
            for child in &element.children {
                write_node(child, &element.name, out);
            }
            out.push_str("</");
            out.push_str(&element.name);
            out.push('>');
        }
        DomNode::Other => {}
    }
}

/// The HTML serialization algorithm's escaping.
fn escape_into(text: &str, attribute: bool, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '\u{A0}' => out.push_str("&nbsp;"),
            '"' if attribute => out.push_str("&quot;"),
            '<' if !attribute => out.push_str("&lt;"),
            '>' if !attribute => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
}

fn convert(node: &NodeRef) -> DomNode {
    if node.is_text() {
        return DomNode::Text(node.text().to_string());
    }
    if !node.is_element() {
        return DomNode::Other;
    }
    let name = node
        .node_name()
        .map(|n| n.to_ascii_lowercase())
        .unwrap_or_default();
    let attrs = node
        .attrs()
        .iter()
        .map(|attr| (attr.name.local.to_string(), attr.value.to_string()))
        .collect();
    let children = node.children().iter().map(convert).collect();
    DomNode::Element(Element {
        name,
        attrs,
        children,
    })
}

fn find_element<'a>(element: &'a Element, name: &str) -> Option<&'a Element> {
    if element.name == name {
        return Some(element);
    }
    element.query(&|e| e.name == name)
}

/// `body.innerHTML = html`: a fragment parsed in a `<body>` context,
/// returned as a `body` element holding it.
pub(crate) fn parse_body_fragment(html: &str) -> Element {
    let document = Document::fragment(html);
    let mut body = Element::new("body");
    // The fragment's root holds an `html` element with the parsed nodes.
    for child in document.root().children() {
        match convert(&child) {
            DomNode::Element(element) if element.name == "html" => {
                body.children.extend(element.children)
            }
            other => body.children.push(other),
        }
    }
    body
}

/// `new DOMParser().parseFromString(html, "text/html").body`.
pub(crate) fn parse_document_body(html: &str) -> Element {
    let document = Document::from(html);
    let mut root = Element::new("#document");
    root.children = document.root().children().iter().map(convert).collect();
    find_element(&root, "body")
        .cloned()
        .unwrap_or_else(|| Element::new("body"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_serializes_round_trip() {
        let body = parse_body_fragment("<p class=\"a\">x &amp; <b>y</b><br></p>");
        assert_eq!(body.inner_html(), "<p class=\"a\">x &amp; <b>y</b><br></p>");
    }

    #[test]
    fn reads_style_declarations() {
        let mut element = Element::new("span");
        element.set_attr("style", "font-weight:700; FONT-STYLE: italic !important;");
        assert_eq!(element.style_value("font-weight"), "700");
        assert_eq!(element.style_value("font-style"), "italic");
        assert_eq!(element.style_value("color"), "");
    }

    #[test]
    fn document_body_keeps_leading_whitespace() {
        let body = parse_document_body("<body> <p>a</p></body>");
        assert_eq!(body.inner_html(), " <p>a</p>");
    }
}
