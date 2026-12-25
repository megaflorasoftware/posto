//! ProseMirror's `DOMParser.parseSlice` (prosemirror-model `from_dom.ts`)
//! over the owned DOM, with the schema's rules from `schema_dom`. The
//! parse keeps a stack of open node contexts and fits each DOM node into
//! the nearest one that can hold it, opening wrappers or closing contexts
//! as the schema demands.

use super::dom::{DomNode, Element};
use super::linkify::is_js_space;
use super::schema_dom::PastedComponents;
use super::schema_dom::{match_style, match_tag, RuleTarget, StyleEffect, MATCHED_STYLES};
use crate::model::{fragment, Attrs, ContentMatch, Mark, Node, NodeKind, ResolvedPos, Slice};
use std::sync::Arc;

const OPT_PRESERVE_WS: u8 = 1;
const OPT_PRESERVE_WS_FULL: u8 = 2;
const OPT_OPEN_LEFT: u8 = 4;

const BLOCK_TAGS: [&str; 31] = [
    "address",
    "article",
    "aside",
    "blockquote",
    "canvas",
    "dd",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "li",
    "noscript",
    "ol",
    "output",
    "p",
    "pre",
    "section",
    "table",
    "tfoot",
];
const IGNORE_TAGS: [&str; 6] = ["head", "noscript", "object", "script", "style", "title"];

fn is_block_tag(name: &str) -> bool {
    BLOCK_TAGS.contains(&name) || name == "ul"
}

/// The parser's `preserveWhitespace` option.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PreserveWs {
    No,
    Yes,
    Full,
}

pub(crate) struct ParseOptions<'a> {
    pub preserve_whitespace: Option<PreserveWs>,
    /// Where the content will go (`$context`), for picking a textblock to
    /// wrap stray inline content in.
    pub context: Option<&'a ResolvedPos>,
    /// The clipboard's `ruleFromNode`: a `<br>` that ends a block (outside
    /// inline formatting) is dropped.
    pub ignore_trailing_br: bool,
    /// Whether the schema has the MDX nodes.
    pub components: PastedComponents,
}

fn ws_options_for(kind: Option<NodeKind>, preserve: Option<PreserveWs>, base: u8) -> u8 {
    if let Some(preserve) = preserve {
        return match preserve {
            PreserveWs::No => 0,
            PreserveWs::Yes => OPT_PRESERVE_WS,
            PreserveWs::Full => OPT_PRESERVE_WS | OPT_PRESERVE_WS_FULL,
        };
    }
    if kind.is_some_and(NodeKind::is_code) {
        // The code block's whitespace is "pre".
        OPT_PRESERVE_WS | OPT_PRESERVE_WS_FULL
    } else {
        base & !OPT_OPEN_LEFT
    }
}

/// `markMayApply`: whether a mark found at the top of a fragment parse
/// could apply to a node of `kind`. Only paragraphs and headings take
/// marks, and their content is inline nodes.
fn mark_may_apply(kind: NodeKind) -> bool {
    kind.is_inline()
}

fn allows(parent: Option<NodeKind>, mark: &Mark, child: NodeKind) -> bool {
    match parent {
        Some(parent) => parent.allows_mark(mark.kind),
        None => mark_may_apply(child),
    }
}

struct NodeContext {
    /// Identity, standing in for object identity in `sync`.
    id: usize,
    kind: Option<NodeKind>,
    attrs: Attrs,
    marks: Vec<Mark>,
    solid: bool,
    matched: Option<ContentMatch>,
    content: Vec<Arc<Node>>,
    options: u8,
}

impl NodeContext {
    fn find_wrapping(&mut self, node: &Arc<Node>) -> Option<Vec<NodeKind>> {
        if self.matched.is_none() {
            let Some(kind) = self.kind else {
                return Some(Vec::new());
            };
            let start = ContentMatch::start(kind);
            match start.fill_before(std::slice::from_ref(node), false, 0) {
                Some(fill) => self.matched = start.match_fragment(&fill),
                None => {
                    let wrap = start.find_wrapping(node.kind)?;
                    self.matched = Some(start);
                    return Some(wrap);
                }
            }
        }
        self.matched?.find_wrapping(node.kind)
    }

    fn inline_context(&self, parent: Option<&str>) -> bool {
        if let Some(kind) = self.kind {
            return kind.inline_content();
        }
        if let Some(first) = self.content.first() {
            return first.is_inline();
        }
        parent.is_some_and(|name| !is_block_tag(name))
    }

    fn finish(mut self, open_end: bool) -> Finished {
        if self.options & OPT_PRESERVE_WS == 0 {
            // Strip trailing whitespace.
            if let Some(last) = self.content.last().cloned() {
                if last.is_text() {
                    let text = last.text_str();
                    let trimmed = text.trim_end_matches([' ', '\t', '\r', '\n', '\u{C}']);
                    if trimmed.len() != text.len() {
                        self.content.pop();
                        if !trimmed.is_empty() {
                            self.content.push(Arc::new(last.with_text(trimmed)));
                        }
                    }
                }
            }
        }
        let mut content = fragment::from_array(self.content);
        if !open_end {
            if let Some(matched) = self.matched {
                if let Some(fill) = matched.fill_before(&[], true, 0) {
                    content = fragment::append(&content, &fill);
                }
            }
        }
        match self.kind {
            Some(kind) => {
                let mut node = Node::new(kind, kind.compute_attrs(&self.attrs), content);
                node.marks = Mark::set_from(&self.marks);
                Finished::Node(Arc::new(node))
            }
            None => Finished::Fragment(content),
        }
    }
}

enum Finished {
    Node(Arc<Node>),
    Fragment(Vec<Arc<Node>>),
}

/// Where a DOM node sits, for the checks that look at its neighbours.
#[derive(Clone, Copy)]
struct Place<'a> {
    parent: Option<&'a str>,
    prev_is_br: bool,
    has_next: bool,
}

const DETACHED: Place<'static> = Place {
    parent: None,
    prev_is_br: false,
    has_next: false,
};

struct ParseContext<'a> {
    options: ParseOptions<'a>,
    open: usize,
    nodes: Vec<NodeContext>,
    needs_block: bool,
    local_preserve_ws: bool,
    next_id: usize,
}

impl<'a> ParseContext<'a> {
    fn new(options: ParseOptions<'a>) -> ParseContext<'a> {
        // Always the open (slice) variant: the clipboard and TipTap's
        // `insertContent` both parse slices.
        let top_options = ws_options_for(None, options.preserve_whitespace, 0) | OPT_OPEN_LEFT;
        let top = NodeContext {
            id: 0,
            kind: None,
            attrs: Attrs::new(),
            marks: Vec::new(),
            solid: true,
            matched: None,
            content: Vec::new(),
            options: top_options,
        };
        ParseContext {
            options,
            open: 0,
            nodes: vec![top],
            needs_block: false,
            local_preserve_ws: false,
            next_id: 1,
        }
    }

    fn top(&mut self) -> &mut NodeContext {
        let open = self.open;
        &mut self.nodes[open]
    }

    fn add_dom(&mut self, dom: &DomNode, marks: &[Mark], place: Place) {
        match dom {
            DomNode::Text(text) => self.add_text_node(text, marks, place),
            DomNode::Element(element) => self.add_element(element, marks, place),
            DomNode::Other => {}
        }
    }

    fn add_text_node(&mut self, value: &str, marks: &[Mark], place: Place) {
        let top_options = self.top().options;
        let preserve = if top_options & OPT_PRESERVE_WS_FULL != 0 {
            PreserveWs::Full
        } else if self.local_preserve_ws || top_options & OPT_PRESERVE_WS != 0 {
            PreserveWs::Yes
        } else {
            PreserveWs::No
        };
        let has_visible = value
            .chars()
            .any(|c| !matches!(c, ' ' | '\t' | '\r' | '\n' | '\u{C}'));
        let inline_context = self.top().inline_context(place.parent);
        if !(preserve == PreserveWs::Full || inline_context || has_visible) {
            return;
        }
        let mut value = value.to_string();
        match preserve {
            PreserveWs::No => {
                value = collapse_whitespace(&value);
                if value.starts_with(' ') && self.open == self.nodes.len() - 1 {
                    let top = &self.nodes[self.open];
                    let strip = match top.content.last() {
                        None => true,
                        Some(before) => {
                            place.prev_is_br
                                || (before.is_text()
                                    && before
                                        .text_str()
                                        .ends_with([' ', '\t', '\r', '\n', '\u{C}']))
                        }
                    };
                    if strip {
                        value.remove(0);
                    }
                }
            }
            PreserveWs::Full => {
                value = value.replace("\r\n", "\n").replace('\r', "\n");
            }
            PreserveWs::Yes => {
                let has_break = value.contains(['\r', '\n']);
                let hard_break =
                    Arc::new(Node::create(NodeKind::HardBreak, &Attrs::new(), Vec::new()));
                if has_break && self.top().find_wrapping(&hard_break).is_some() {
                    let normalized = value.replace("\r\n", "\n").replace('\r', "\n");
                    for (index, line) in normalized.split('\n').enumerate() {
                        if index > 0 {
                            self.insert_node(hard_break.clone(), marks, true);
                        }
                        if !line.is_empty() {
                            let cautious = !line.chars().any(|c| !is_js_space(c));
                            self.insert_node(
                                Arc::new(Node::text(line, Vec::new())),
                                marks,
                                cautious,
                            );
                        }
                    }
                    value.clear();
                } else {
                    value = value.replace("\r\n", " ").replace(['\r', '\n'], " ");
                }
            }
        }
        if !value.is_empty() {
            let cautious = !value.chars().any(|c| !is_js_space(c));
            self.insert_node(Arc::new(Node::text(value, Vec::new())), marks, cautious);
        }
    }

    fn add_element(&mut self, dom: &Element, marks: &[Mark], place: Place) {
        let outer_ws = self.local_preserve_ws;
        let top_id = self.nodes[self.open].id;
        let white_space = dom.style_value("white-space");
        if dom.name == "pre" || white_space.contains("pre") {
            self.local_preserve_ws = true;
        }
        let normalized;
        let dom = if (dom.name == "ul" || dom.name == "ol") && needs_list_normalize(dom) {
            normalized = normalize_list(dom);
            &normalized
        } else {
            dom
        };
        let ignored_br = self.options.ignore_trailing_br
            && dom.name == "br"
            && !place.has_next
            && place.parent.is_some_and(|parent| !is_inline_parent(parent));
        let rule = if ignored_br {
            None
        } else {
            match_tag(dom, self.options.components)
        };
        if ignored_br || (rule.is_none() && IGNORE_TAGS.contains(&dom.name.as_str())) {
            self.ignore_fallback(dom, marks);
        } else if let Some(rule) = rule {
            if let Some(inner) = self.read_styles(dom, marks) {
                self.add_element_by_rule(dom, rule, inner);
            }
        } else {
            let mut sync = false;
            let old_needs_block = self.needs_block;
            let mut top_id = top_id;
            if is_block_tag(&dom.name) {
                let top = &self.nodes[self.open];
                if top.content.first().is_some_and(|n| n.is_inline()) && self.open > 0 {
                    self.open -= 1;
                }
                top_id = self.nodes[self.open].id;
                sync = true;
                if self.nodes[self.open].kind.is_none() {
                    self.needs_block = true;
                }
            } else if dom.children.is_empty() {
                self.leaf_fallback(dom, marks);
                self.local_preserve_ws = outer_ws;
                return;
            }
            if let Some(inner) = self.read_styles(dom, marks) {
                self.add_all(dom, &inner);
            }
            if sync {
                self.sync(top_id);
            }
            self.needs_block = old_needs_block;
        }
        self.local_preserve_ws = outer_ws;
    }

    fn leaf_fallback(&mut self, dom: &Element, marks: &[Mark]) {
        if dom.name == "br" && self.top().kind.is_some_and(NodeKind::inline_content) {
            self.add_text_node("\n", marks, DETACHED);
        }
    }

    fn ignore_fallback(&mut self, dom: &Element, marks: &[Mark]) {
        if dom.name == "br" && !self.top().kind.is_some_and(NodeKind::inline_content) {
            let dash = Arc::new(Node::text("-", Vec::new()));
            self.find_place(&dash, marks.to_vec(), true);
        }
    }

    fn read_styles(&self, dom: &Element, marks: &[Mark]) -> Option<Vec<Mark>> {
        let mut marks = marks.to_vec();
        if dom.style().is_empty() {
            return Some(marks);
        }
        for name in MATCHED_STYLES {
            let value = dom.style_value(name);
            if value.is_empty() {
                continue;
            }
            match match_style(name, &value) {
                Some(StyleEffect::Clear(kind)) => marks.retain(|mark| mark.kind != kind),
                Some(StyleEffect::Add(mark)) => marks.push(mark),
                None => {}
            }
        }
        Some(marks)
    }

    fn add_element_by_rule(
        &mut self,
        dom: &Element,
        rule: super::schema_dom::TagMatch,
        marks: Vec<Mark>,
    ) {
        let mut marks = marks;
        let mut sync = false;
        let mut leaf = false;
        match rule.target {
            RuleTarget::Node(kind, attrs) => {
                if !kind.is_leaf() {
                    let preserve = rule.preserve_full.then_some(PreserveWs::Full);
                    if let Some(inner) = self.enter(kind, attrs, marks.clone(), preserve) {
                        sync = true;
                        marks = inner;
                    }
                } else {
                    leaf = true;
                    let node = Arc::new(Node::create(kind, &attrs, Vec::new()));
                    if !self.insert_node(node, &marks, dom.name == "br") {
                        self.leaf_fallback(dom, &marks);
                    }
                }
            }
            RuleTarget::Mark(mark) => marks.push(mark),
        }
        let start_in = self.nodes[self.open].id;
        if !leaf {
            self.add_all(dom, &marks);
        }
        if sync && self.sync(start_in) {
            self.open -= 1;
        }
    }

    fn add_all(&mut self, parent: &Element, marks: &[Mark]) {
        let count = parent.children.len();
        for (index, child) in parent.children.iter().enumerate() {
            let prev_is_br = index > 0
                && matches!(&parent.children[index - 1], DomNode::Element(e) if e.name == "br");
            let place = Place {
                parent: Some(parent.name.as_str()),
                prev_is_br,
                has_next: index + 1 < count,
            };
            self.add_dom(child, marks, place);
        }
    }

    /// Finds a context that can hold `node`, possibly through wrappers,
    /// and opens them. Returns the marks still to apply, or `None`.
    fn find_place(
        &mut self,
        node: &Arc<Node>,
        marks: Vec<Mark>,
        cautious: bool,
    ) -> Option<Vec<Mark>> {
        let mut route: Option<Vec<NodeKind>> = None;
        let mut sync_id = 0;
        let mut penalty = 0;
        for depth in (0..=self.open).rev() {
            let cx = &mut self.nodes[depth];
            let found = cx.find_wrapping(node);
            if let Some(found) = found {
                if route
                    .as_ref()
                    .is_none_or(|route| route.len() > found.len() + penalty)
                {
                    let done = found.is_empty();
                    route = Some(found);
                    sync_id = cx.id;
                    if done {
                        break;
                    }
                }
            }
            if cx.solid {
                if cautious {
                    break;
                }
                penalty += 2;
            }
        }
        let route = route?;
        self.sync(sync_id);
        let mut marks = marks;
        for kind in route {
            marks = self.enter_inner(kind, Attrs::new(), marks, false, None);
        }
        Some(marks)
    }

    fn insert_node(&mut self, node: Arc<Node>, marks: &[Mark], cautious: bool) -> bool {
        let mut marks = marks.to_vec();
        if node.is_inline() && self.needs_block && self.top().kind.is_none() {
            if let Some(block) = self.textblock_from_context() {
                marks = self.enter_inner(block, Attrs::new(), marks, false, None);
            }
        }
        let Some(inner) = self.find_place(&node, marks, cautious) else {
            return false;
        };
        self.close_extra(false);
        let top = self.top();
        top.matched = top.matched.and_then(|m| m.match_type(node.kind));
        let mut node_marks: Vec<Mark> = Vec::new();
        for mark in inner.iter().chain(node.marks.iter()) {
            if allows(top.kind, mark, node.kind) {
                node_marks = mark.add_to_set(&node_marks);
            }
        }
        top.content.push(Arc::new(node.with_marks(node_marks)));
        true
    }

    fn enter(
        &mut self,
        kind: NodeKind,
        attrs: Attrs,
        marks: Vec<Mark>,
        preserve: Option<PreserveWs>,
    ) -> Option<Vec<Mark>> {
        let probe = Arc::new(Node::create(kind, &attrs, Vec::new()));
        self.find_place(&probe, marks.clone(), false)?;
        Some(self.enter_inner(kind, attrs, marks, true, preserve))
    }

    fn enter_inner(
        &mut self,
        kind: NodeKind,
        attrs: Attrs,
        marks: Vec<Mark>,
        solid: bool,
        preserve: Option<PreserveWs>,
    ) -> Vec<Mark> {
        self.close_extra(false);
        let top = self.top();
        top.matched = top.matched.and_then(|m| m.match_type(kind));
        let mut options = ws_options_for(Some(kind), preserve, top.options);
        if top.options & OPT_OPEN_LEFT != 0 && top.content.is_empty() {
            options |= OPT_OPEN_LEFT;
        }
        let parent = top.kind;
        let mut apply: Vec<Mark> = Vec::new();
        let mut rest = Vec::new();
        for mark in marks {
            if allows(parent, &mark, kind) {
                apply = mark.add_to_set(&apply);
            } else {
                rest.push(mark);
            }
        }
        let matched = if options & OPT_OPEN_LEFT != 0 {
            None
        } else {
            Some(ContentMatch::start(kind))
        };
        let id = self.next_id;
        self.next_id += 1;
        self.nodes.push(NodeContext {
            id,
            kind: Some(kind),
            attrs,
            marks: apply,
            solid,
            matched,
            content: Vec::new(),
            options,
        });
        self.open += 1;
        rest
    }

    fn close_extra(&mut self, open_end: bool) {
        while self.nodes.len() - 1 > self.open {
            let Some(cx) = self.nodes.pop() else {
                break;
            };
            match cx.finish(open_end) {
                Finished::Node(node) => {
                    if let Some(parent) = self.nodes.last_mut() {
                        parent.content.push(node);
                    }
                }
                Finished::Fragment(content) => {
                    if let Some(parent) = self.nodes.last_mut() {
                        parent.content.extend(content);
                    }
                }
            }
        }
    }

    fn finish(mut self) -> Vec<Arc<Node>> {
        self.open = 0;
        self.close_extra(true);
        match self.nodes.pop() {
            Some(top) => match top.finish(true) {
                Finished::Fragment(content) => content,
                Finished::Node(node) => vec![node],
            },
            None => Vec::new(),
        }
    }

    fn sync(&mut self, to: usize) -> bool {
        for index in (0..=self.open).rev() {
            if self.nodes[index].id == to {
                self.open = index;
                return true;
            } else if self.local_preserve_ws {
                self.nodes[index].options |= OPT_PRESERVE_WS;
            }
        }
        false
    }

    fn textblock_from_context(&self) -> Option<NodeKind> {
        if let Some(context) = self.options.context {
            for depth in (0..=context.depth()).rev() {
                let default = context
                    .node(depth)
                    .content_match_at(context.index_after(depth))
                    .and_then(ContentMatch::default_type);
                if let Some(kind) = default.filter(|kind| kind.is_textblock()) {
                    return Some(kind);
                }
            }
        }
        Some(NodeKind::Paragraph)
    }
}

/// Collapses runs of HTML whitespace to one space.
fn collapse_whitespace(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut in_space = false;
    for c in value.chars() {
        if matches!(c, ' ' | '\t' | '\r' | '\n' | '\u{C}') {
            if !in_space {
                out.push(' ');
            }
            in_space = true;
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out
}

fn is_inline_parent(name: &str) -> bool {
    matches!(
        name,
        "a" | "abbr"
            | "acronym"
            | "b"
            | "cite"
            | "code"
            | "del"
            | "em"
            | "i"
            | "ins"
            | "kbd"
            | "label"
            | "output"
            | "q"
            | "ruby"
            | "s"
            | "samp"
            | "span"
            | "strong"
            | "sub"
            | "sup"
            | "time"
            | "u"
            | "tt"
            | "var"
    )
}

fn needs_list_normalize(list: &Element) -> bool {
    let mut prev_item = false;
    for child in &list.children {
        if let DomNode::Element(element) = child {
            if (element.name == "ul" || element.name == "ol") && prev_item {
                return true;
            }
            prev_item = element.name == "li";
        }
    }
    false
}

/// ProseMirror's `normalizeList`: a list nested directly in a list belongs
/// to the item before it, as browsers render it.
fn normalize_list(list: &Element) -> Element {
    let mut out = Element {
        name: list.name.clone(),
        attrs: list.attrs.clone(),
        children: Vec::new(),
    };
    let mut prev_item: Option<usize> = None;
    for child in &list.children {
        match child {
            DomNode::Element(element)
                if (element.name == "ul" || element.name == "ol") && prev_item.is_some() =>
            {
                if let Some(DomNode::Element(item)) =
                    prev_item.and_then(|index| out.children.get_mut(index))
                {
                    item.children.push(child.clone());
                }
            }
            DomNode::Element(element) => {
                out.children.push(child.clone());
                prev_item = (element.name == "li").then(|| out.children.len() - 1);
            }
            _ => out.children.push(child.clone()),
        }
    }
    out
}

/// `DOMParser.fromSchema(schema).parseSlice(dom, options)`.
pub(crate) fn parse_slice(dom: &Element, options: ParseOptions) -> Slice {
    let mut cx = ParseContext::new(options);
    cx.add_all(dom, &[]);
    Slice::max_open(cx.finish(), true)
}

#[cfg(test)]
mod tests {
    use super::super::dom::parse_body_fragment;
    use super::*;

    fn parse(html: &str) -> Slice {
        parse_slice(
            &parse_body_fragment(html),
            ParseOptions {
                preserve_whitespace: None,
                context: None,
                ignore_trailing_br: false,
                components: PastedComponents::None,
            },
        )
    }

    fn json(slice: &Slice) -> String {
        serde_json::to_string(&slice.content).unwrap_or_default()
    }

    #[test]
    fn parses_paragraphs_and_marks() {
        let slice = parse("<p>a <strong>b</strong></p><p>c</p>");
        assert_eq!(
            json(&slice),
            r#"[{"type":"paragraph","content":[{"type":"text","text":"a "},{"type":"text","marks":[{"type":"bold"}],"text":"b"}]},{"type":"paragraph","content":[{"type":"text","text":"c"}]}]"#
        );
        assert_eq!((slice.open_start, slice.open_end), (1, 1));
    }

    #[test]
    fn inline_content_stays_open() {
        let slice = parse("<span>just text</span>");
        assert_eq!(json(&slice), r#"[{"type":"text","text":"just text"}]"#);
    }

    #[test]
    fn nested_list_moves_into_previous_item() {
        let slice = parse("<ul><li>a</li><ul><li>b</li></ul></ul>");
        let text = json(&slice);
        assert!(text.contains(r#"{"type":"listItem","content":[{"type":"paragraph","content":[{"type":"text","text":"a"}]},{"type":"bulletList""#), "{text}");
    }
}
