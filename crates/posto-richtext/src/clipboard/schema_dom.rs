//! The schema's HTML side: each node and mark's `renderHTML` (ProseMirror's
//! `toDOM`) and `parseHTML` rules (`parseDOM`), as TipTap builds them from
//! the extensions in `BodyEditor.tsx`, including TipTap's habit of reading
//! every declared attribute from the element's attribute of the same name.

use super::dom::{DomNode, Element};
use crate::commands::links::is_allowed_uri;
use crate::model::{Attrs, Mark, MarkKind, Node, NodeKind};
use posto_core::{BodySyntax, ComponentSyntax};
use serde_json::{json, Value};

/// `String(value)` as `setAttribute` would coerce it; `None` for null,
/// which ProseMirror's `renderSpec` skips.
fn attr_string(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::Array(items) => Some(
            items
                .iter()
                .map(|item| attr_string(item).unwrap_or_default())
                .collect::<Vec<_>>()
                .join(","),
        ),
        Value::Object(_) => Some("[object Object]".to_string()),
    }
}

fn element(name: &str, attrs: &[(&str, &Value)]) -> Element {
    let mut el = Element::new(name);
    for (key, value) in attrs {
        if let Some(value) = attr_string(value) {
            el.set_attr(key, &value);
        }
    }
    el
}

/// The element for a node that keeps its source. TypeScript leaves out the
/// source, so copying one gave an empty node.
fn source_element(name: &str, kind: &str, attrs: &Attrs) -> Element {
    let source = get(attrs, "source");
    element(name, &[(kind, &json!("")), ("source", source)])
}

fn get<'a>(attrs: &'a Attrs, name: &str) -> &'a Value {
    attrs.get(name).unwrap_or(&Value::Null)
}

/// TipTap's `mergeAttributes` for two attribute lists: later keys replace
/// earlier ones unless the new value is empty and the key already holds a
/// value (classes merge instead).
fn merge(base: Vec<(String, Value)>, extra: Vec<(String, Value)>) -> Vec<(String, Value)> {
    let mut merged = base;
    for (key, value) in extra {
        let truthy = |v: &Value| {
            !matches!(v, Value::Null | Value::Bool(false)) && v != &json!("") && v != &json!(0)
        };
        match merged.iter_mut().find(|(k, _)| *k == key) {
            Some(entry) if truthy(&entry.1) && key == "class" => {
                let existing: Vec<String> = entry
                    .1
                    .as_str()
                    .unwrap_or("")
                    .split(' ')
                    .map(str::to_string)
                    .collect();
                let mut classes = existing.clone();
                if let Some(value) = attr_string(&value) {
                    for class in value.split(' ') {
                        if !existing.iter().any(|c| c == class) {
                            classes.push(class.to_string());
                        }
                    }
                }
                entry.1 = Value::String(classes.join(" "));
            }
            Some(entry) => entry.1 = value,
            None => merged.push((key, value)),
        }
    }
    merged
}

/// The element a mark renders as; its children go inside it.
pub(crate) fn mark_dom(mark: &Mark) -> Element {
    match mark.kind {
        MarkKind::Bold => Element::new("strong"),
        MarkKind::Italic => Element::new("em"),
        MarkKind::Code => Element::new("code"),
        MarkKind::Strike => Element::new("s"),
        MarkKind::Link => {
            let options = vec![
                ("target".to_string(), json!("_blank")),
                ("rel".to_string(), json!("noopener noreferrer nofollow")),
                ("class".to_string(), Value::Null),
            ];
            let mut rendered: Vec<(String, Value)> = ["href", "target", "rel", "class", "title"]
                .iter()
                .map(|name| (name.to_string(), get(&mark.attrs, name).clone()))
                .collect();
            // TipTap blanks hrefs that fail its XSS check instead of
            // writing them out.
            let href = get(&mark.attrs, "href");
            if let Some(href) = href.as_str() {
                if !is_allowed_uri(href) {
                    rendered[0].1 = json!("");
                }
            }
            let merged = merge(options, rendered);
            let mut el = Element::new("a");
            for (key, value) in merged {
                if let Some(value) = attr_string(&value) {
                    el.set_attr(&key, &value);
                }
            }
            el
        }
    }
}

/// A node's element, with its content rendered into the content hole.
pub(crate) fn node_dom(node: &Node) -> DomNode {
    if node.is_text() {
        return DomNode::Text(node.text_str().to_string());
    }
    let attrs = &node.attrs;
    let mut content_into_code = false;
    let mut el = match node.kind {
        NodeKind::Paragraph => Element::new("p"),
        NodeKind::Heading => {
            let level = get(attrs, "level")
                .as_u64()
                .filter(|l| (1..=6).contains(l))
                .unwrap_or(1);
            Element::new(&format!("h{level}"))
        }
        NodeKind::Blockquote => Element::new("blockquote"),
        NodeKind::BulletList => Element::new("ul"),
        NodeKind::OrderedList => {
            let mut el = Element::new("ol");
            let start = get(attrs, "start");
            if start != &json!(1) {
                if let Some(start) = attr_string(start) {
                    el.set_attr("start", &start);
                }
            }
            let kind = get(attrs, "type");
            let truthy = !matches!(kind, Value::Null | Value::Bool(false))
                && kind != &json!("")
                && kind != &json!(0);
            if truthy && kind != &json!("1") {
                if let Some(kind) = attr_string(kind) {
                    el.set_attr("type", &kind);
                }
            }
            el
        }
        NodeKind::ListItem => match attrs.get("checked") {
            Some(Value::Bool(checked)) => element("li", &[("data-checked", &json!(checked))]),
            _ => Element::new("li"),
        },
        NodeKind::CodeBlock => {
            content_into_code = true;
            Element::new("pre")
        }
        NodeKind::HorizontalRule => Element::new("hr"),
        NodeKind::HardBreak => Element::new("br"),
        NodeKind::Image | NodeKind::BlockImage => element(
            "img",
            &[
                ("src", get(attrs, "src")),
                ("alt", get(attrs, "alt")),
                ("title", get(attrs, "title")),
                ("width", get(attrs, "width")),
                ("height", get(attrs, "height")),
            ],
        ),
        NodeKind::HtmlInline => source_element("span", "data-html-inline", attrs),
        NodeKind::HtmlBlock => source_element("div", "data-html-block", attrs),
        NodeKind::MarkdownBlock => element("div", &[("data-markdown-block", get(attrs, "source"))]),
        NodeKind::MdxImport => element("div", &[("data-mdx-import", get(attrs, "statement"))]),
        NodeKind::MdxComponent => {
            // TypeScript has only the name, so a copy had lost its props.
            let mut el = element("div", &[("data-mdx-component", get(attrs, "name"))]);
            el.set_attr("data-component", &Value::Object(attrs.clone()).to_string());
            el
        }
        NodeKind::MdxSlot => {
            let slot = match get(attrs, "slot") {
                Value::Null => json!(""),
                other => other.clone(),
            };
            element("div", &[("data-mdx-slot", &slot)])
        }
        NodeKind::RawBlock => source_element("div", "data-mdx-raw", attrs),
        NodeKind::RawInline => source_element("span", "data-mdx-raw-inline", attrs),
        NodeKind::Doc => Element::new("div"),
        NodeKind::Text => Element::new("span"),
    };
    if node.kind.is_leaf() {
        return DomNode::Element(el);
    }
    let mut children = Vec::new();
    serialize_fragment(&node.content, &mut children);
    if content_into_code {
        let language = get(attrs, "language");
        let class = match language {
            Value::Null | Value::Bool(false) => Value::Null,
            Value::String(s) if s.is_empty() => Value::Null,
            other => json!(format!(
                "language-{}",
                attr_string(other).unwrap_or_default()
            )),
        };
        let mut code = element("code", &[("class", &class)]);
        code.children = children;
        el.children.push(DomNode::Element(code));
    } else {
        el.children = children;
    }
    DomNode::Element(el)
}

/// ProseMirror's `DOMSerializer.serializeFragment`: adjacent nodes that
/// share leading marks share their mark elements.
pub(crate) fn serialize_fragment(content: &[std::sync::Arc<Node>], target: &mut Vec<DomNode>) {
    let mut active: Vec<(Mark, Element)> = Vec::new();
    fn close(active: &mut Vec<(Mark, Element)>, target: &mut Vec<DomNode>) {
        if let Some((_, el)) = active.pop() {
            match active.last_mut() {
                Some((_, parent)) => parent.children.push(DomNode::Element(el)),
                None => target.push(DomNode::Element(el)),
            }
        }
    }
    for node in content {
        if !active.is_empty() || !node.marks.is_empty() {
            let mut keep = 0;
            let mut rendered = 0;
            while keep < active.len() && rendered < node.marks.len() {
                if node.marks[rendered] != active[keep].0 {
                    break;
                }
                keep += 1;
                rendered += 1;
            }
            while keep < active.len() {
                close(&mut active, target);
            }
            while rendered < node.marks.len() {
                let mark = node.marks[rendered].clone();
                rendered += 1;
                let dom = mark_dom(&mark);
                active.push((mark, dom));
            }
        }
        let dom = node_dom(node);
        match active.last_mut() {
            Some((_, parent)) => parent.children.push(dom),
            None => target.push(dom),
        }
    }
    while !active.is_empty() {
        close(&mut active, target);
    }
}

/// `DOMSerializer.serializeNode`: the node wrapped in its marks.
pub(crate) fn serialize_node(node: &Node) -> DomNode {
    let mut dom = node_dom(node);
    for mark in node.marks.iter().rev() {
        let mut wrap = mark_dom(mark);
        wrap.children.push(dom);
        dom = DomNode::Element(wrap);
    }
    dom
}

/* --- Parse rules. ------------------------------------------------------- */

/// What a matched tag rule produces.
#[derive(Clone, Debug)]
pub(crate) enum RuleTarget {
    Node(NodeKind, Attrs),
    Mark(Mark),
}

#[derive(Clone, Debug)]
pub(crate) struct TagMatch {
    pub target: RuleTarget,
    /// The rule's `preserveWhitespace: "full"` (only `<pre>`).
    pub preserve_full: bool,
}

/// TipTap's `fromString`: numeric strings become numbers, "true" and
/// "false" booleans.
pub(crate) fn from_string(value: &str) -> Value {
    let numeric = {
        let body = value.strip_prefix(['+', '-']).unwrap_or(value);
        let (int, frac) = match body.split_once('.') {
            Some((int, frac)) => (int, Some(frac)),
            None => (body, None),
        };
        match frac {
            Some(frac) => {
                int.chars().all(|c| c.is_ascii_digit())
                    && !frac.is_empty()
                    && frac.chars().all(|c| c.is_ascii_digit())
            }
            None => !int.is_empty() && int.chars().all(|c| c.is_ascii_digit()),
        }
    };
    if numeric {
        if let Ok(number) = value.parse::<f64>() {
            return js_number(number);
        }
    }
    match value {
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        _ => Value::String(value.to_string()),
    }
}

/// A JavaScript number as JSON: integral values print without a fraction.
fn js_number(number: f64) -> Value {
    if number.is_finite() && number.fract() == 0.0 && number.abs() < 9.007_199_254_740_992e15 {
        json!(number as i64)
    } else {
        serde_json::Number::from_f64(number).map_or(Value::Null, Value::Number)
    }
}

/// Attributes read the TipTap way: each declared attribute from the
/// element attribute of the same name, skipped when absent.
fn read_attrs(el: &Element, names: &[&str], base: Attrs) -> Attrs {
    let mut attrs = base;
    for name in names {
        if let Some(value) = el.attr(name) {
            attrs.insert(name.to_string(), from_string(value));
        }
    }
    attrs
}

fn node_match(kind: NodeKind, attrs: Attrs) -> Option<TagMatch> {
    Some(TagMatch {
        target: RuleTarget::Node(kind, kind.compute_attrs(&attrs)),
        preserve_full: false,
    })
}

fn mark_match(kind: MarkKind, attrs: Attrs) -> Option<TagMatch> {
    Some(TagMatch {
        target: RuleTarget::Mark(Mark::new(kind, &attrs)),
        preserve_full: false,
    })
}

/// `parseInt` for an ordered list's `start`.
fn parse_int(value: &str) -> Value {
    let trimmed = value.trim_start();
    let (sign, digits) = match trimmed.strip_prefix('-') {
        Some(rest) => (-1i64, rest),
        None => (1, trimmed.strip_prefix('+').unwrap_or(trimmed)),
    };
    let digits: String = digits.chars().take_while(char::is_ascii_digit).collect();
    match digits.parse::<i64>() {
        Ok(n) => json!(sign * n),
        // NaN, which JSON writes as null.
        Err(_) => Value::Null,
    }
}

/// The ordered list `type` attribute from a CSS `list-style-type`.
fn css_list_style_type(style: &str) -> Option<&'static str> {
    let lower = style.to_ascii_lowercase();
    let value = lower.split(';').find_map(|decl| {
        let (name, value) = decl.split_once(':')?;
        (name.trim() == "list-style-type").then(|| value.trim().to_string())
    })?;
    match value.as_str() {
        "lower-alpha" | "lower-latin" => Some("a"),
        "upper-alpha" | "upper-latin" => Some("A"),
        "lower-roman" => Some("i"),
        "upper-roman" => Some("I"),
        "decimal" => Some("1"),
        _ => None,
    }
}

/// The components a document can have, which decides what a paste makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PastedComponents {
    None,
    Jsx,
    Shortcodes,
}

impl PastedComponents {
    pub fn of(syntax: &BodySyntax) -> Self {
        match syntax.components {
            ComponentSyntax::None => Self::None,
            ComponentSyntax::Jsx => Self::Jsx,
            ComponentSyntax::Shortcodes(_) => Self::Shortcodes,
        }
    }
}

/// The first tag rule that matches `el`, in the order ProseMirror sorts
/// them (marks before nodes, each in schema order). MDX rules exist only
/// when the schema has the MDX nodes.
pub(crate) fn match_tag(el: &Element, components: PastedComponents) -> Option<TagMatch> {
    let mdx = components == PastedComponents::Jsx;
    let name = el.name.as_str();
    match name {
        "a" => {
            if let Some(href) = el.attr("href") {
                if !href.is_empty() && is_allowed_uri(href) {
                    let mut attrs = Attrs::new();
                    attrs.insert("href".into(), json!(href));
                    return mark_match(
                        MarkKind::Link,
                        read_attrs(el, &["target", "rel", "class", "title"], attrs),
                    );
                }
            }
        }
        "strong" => return mark_match(MarkKind::Bold, Attrs::new()),
        "b" if el.style_value("font-weight") != "normal" => {
            return mark_match(MarkKind::Bold, Attrs::new())
        }
        "code" => return mark_match(MarkKind::Code, Attrs::new()),
        "em" => return mark_match(MarkKind::Italic, Attrs::new()),
        "i" if el.style_value("font-style") != "normal" => {
            return mark_match(MarkKind::Italic, Attrs::new())
        }
        "s" | "del" | "strike" => return mark_match(MarkKind::Strike, Attrs::new()),
        _ => {}
    }
    match name {
        "p" => node_match(NodeKind::Paragraph, Attrs::new()),
        "blockquote" => node_match(NodeKind::Blockquote, Attrs::new()),
        "ul" => node_match(NodeKind::BulletList, Attrs::new()),
        "pre" => {
            let mut attrs = Attrs::new();
            let language = el.first_element_child().and_then(|child| {
                child
                    .attr("class")?
                    .split_ascii_whitespace()
                    .find_map(|class| {
                        class
                            .strip_prefix("language-")
                            .map(|l| l.replacen("language-", "", 0))
                    })
            });
            if let Some(language) = language.filter(|l| !l.is_empty()) {
                attrs.insert("language".into(), json!(language));
            }
            Some(TagMatch {
                target: RuleTarget::Node(
                    NodeKind::CodeBlock,
                    NodeKind::CodeBlock.compute_attrs(&attrs),
                ),
                preserve_full: true,
            })
        }
        "br" => node_match(NodeKind::HardBreak, Attrs::new()),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let mut attrs = Attrs::new();
            attrs.insert("level".into(), json!(name[1..].parse::<u64>().unwrap_or(1)));
            node_match(NodeKind::Heading, read_attrs(el, &["level"], attrs))
        }
        "hr" => node_match(NodeKind::HorizontalRule, Attrs::new()),
        "li" => {
            let mut attrs = Attrs::new();
            if let Some(checked) = el.attr("data-checked") {
                attrs.insert("checked".into(), json!(checked == "true"));
            }
            node_match(NodeKind::ListItem, attrs)
        }
        "ol" => {
            let mut attrs = Attrs::new();
            attrs.insert("start".into(), el.attr("start").map_or(json!(1), parse_int));
            let kind = el
                .attr("type")
                .filter(|t| !t.is_empty())
                .map(str::to_string)
                .or_else(|| {
                    el.attr("style")
                        .and_then(css_list_style_type)
                        .map(str::to_string)
                })
                .or_else(|| {
                    el.query(&|e| e.name == "li")
                        .and_then(|li| li.attr("style"))
                        .and_then(css_list_style_type)
                        .map(str::to_string)
                });
            if let Some(kind) = kind {
                attrs.insert("type".into(), json!(kind));
            }
            node_match(NodeKind::OrderedList, attrs)
        }
        "img" if el.attr("src").is_some_and(|src| !src.starts_with("data:")) => {
            // The block image's rule comes first in schema order, so it
            // wins; ProseMirror then fits it around inline content.
            node_match(
                NodeKind::BlockImage,
                read_attrs(
                    el,
                    &["src", "alt", "title", "width", "height"],
                    Attrs::new(),
                ),
            )
        }
        "div" if el.has_attr("data-html-block") => node_match(
            NodeKind::HtmlBlock,
            read_attrs(el, &["source"], Attrs::new()),
        ),
        "div" if el.has_attr("data-markdown-block") => {
            let source = el.attr("data-markdown-block").unwrap_or_default();
            let mut attrs = Attrs::new();
            attrs.insert("source".into(), json!(source));
            node_match(NodeKind::MarkdownBlock, attrs)
        }
        "span" if el.has_attr("data-html-inline") => node_match(
            NodeKind::HtmlInline,
            read_attrs(el, &["source"], Attrs::new()),
        ),
        "div" if mdx && el.has_attr("data-mdx-import") => node_match(
            NodeKind::MdxImport,
            read_attrs(el, &["statement"], Attrs::new()),
        ),
        "div" if el.has_attr("data-mdx-component") => {
            let attrs = match serde_json::from_str(el.attr("data-component").unwrap_or("")) {
                Ok(Value::Object(attrs)) => attrs,
                _ => read_attrs(el, &["name", "props", "propsSource", "raw"], Attrs::new()),
            };
            // One from a document with the other kind is only its content.
            let kind = match attrs.contains_key("form") {
                true => PastedComponents::Shortcodes,
                false => PastedComponents::Jsx,
            };
            node_match(NodeKind::MdxComponent, attrs).filter(|_| kind == components)
        }
        "div" if components != PastedComponents::None && el.has_attr("data-mdx-slot") => {
            let mut attrs = Attrs::new();
            let slot = el.attr("data-mdx-slot").filter(|s| !s.is_empty());
            attrs.insert("slot".into(), slot.map_or(Value::Null, |s| json!(s)));
            node_match(NodeKind::MdxSlot, read_attrs(el, &["slot"], attrs))
        }
        "div" if el.has_attr("data-mdx-raw") => node_match(
            NodeKind::RawBlock,
            read_attrs(el, &["source"], Attrs::new()),
        ),
        "span" if el.has_attr("data-mdx-raw-inline") => node_match(
            NodeKind::RawInline,
            read_attrs(el, &["source"], Attrs::new()),
        ),
        _ => None,
    }
}

/// What a style rule does to the marks in effect.
#[derive(Clone, Debug)]
pub(crate) enum StyleEffect {
    Add(Mark),
    Clear(MarkKind),
}

/// The style properties some rule looks at, in rule order.
pub(crate) const MATCHED_STYLES: [&str; 3] = ["font-weight", "font-style", "text-decoration"];

/// The style rules for one property and value: bold's and italic's stop at
/// the first match; strike's doesn't consume, but is the only one for its
/// property.
pub(crate) fn match_style(prop: &str, value: &str) -> Option<StyleEffect> {
    match prop {
        "font-weight" => {
            if value == "400" {
                return Some(StyleEffect::Clear(MarkKind::Bold));
            }
            let heavy = value == "bold"
                || value == "bolder"
                || (value.len() >= 3
                    && value.chars().all(|c| c.is_ascii_digit())
                    && value.starts_with(['5', '6', '7', '8', '9']));
            heavy.then(|| StyleEffect::Add(Mark::of(MarkKind::Bold)))
        }
        "font-style" => match value {
            "normal" => Some(StyleEffect::Clear(MarkKind::Italic)),
            "italic" => Some(StyleEffect::Add(Mark::of(MarkKind::Italic))),
            _ => None,
        },
        "text-decoration" => value
            .contains("line-through")
            .then(|| StyleEffect::Add(Mark::of(MarkKind::Strike))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_string_matches_tiptap() {
        assert_eq!(from_string("12"), json!(12));
        assert_eq!(from_string("-1.5"), json!(-1.5));
        assert_eq!(from_string(".5"), json!(0.5));
        assert_eq!(from_string("1."), json!("1."));
        assert_eq!(from_string("true"), json!(true));
        assert_eq!(from_string("/a.png"), json!("/a.png"));
    }

    #[test]
    fn link_renders_without_null_attributes() {
        let mut attrs = Attrs::new();
        attrs.insert("href".into(), json!("https://example.com"));
        attrs.insert("target".into(), Value::Null);
        let el = mark_dom(&Mark::new(MarkKind::Link, &attrs));
        let mut out = DomNode::Element(el);
        if let DomNode::Element(el) = &mut out {
            el.children.push(DomNode::Text("x".into()));
        }
        let mut wrap = Element::new("div");
        wrap.children.push(out);
        assert_eq!(
            wrap.inner_html(),
            "<a rel=\"noopener noreferrer nofollow\" href=\"https://example.com\">x</a>"
        );
    }
}
