//! TipTap's input rules: typed markdown shortcuts turn into formatting.
//!
//! Each extension with rules gets its own input-rules plugin in TipTap, and
//! ProseMirror asks the plugins in order whether they handle typed text. A
//! [`RuleGroup`] is one of those plugins; [`run_group`] is its
//! `handleTextInput` (and, with `"\n"`, its Enter handling), and
//! [`handle_text_input`] asks every group in plugin order.

pub mod builders;
pub mod finders;
pub mod rule;

use crate::markdown::templates::is_unclosed;
use crate::model::{Attrs, MarkKind, NodeKind};
use crate::state::{EditorState, InputRuleUndo, Transaction};
use builders::{
    mark_input_rule, node_input_rule, textblock_type_input_rule, wrapping_input_rule, GetAttributes,
};
use posto_core::BodySyntax;
use rule::{Finder, InputRule, Range, RuleMatch};
use serde_json::{Number, Value};
use std::sync::Arc;

/// The extensions that register input rules, in the order TipTap tries their
/// plugins (extensions reversed, then sorted by priority).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleGroup {
    /// A template tag. TypeScript doesn't have this one.
    Template,
    HtmlInline,
    HtmlBlock,
    Image,
    BlockImage,
    Strike,
    OrderedList,
    Italic,
    HorizontalRule,
    Heading,
    CodeBlock,
    Code,
    BulletList,
    Blockquote,
    Bold,
}

impl RuleGroup {
    pub const ORDER: [RuleGroup; 14] = [
        RuleGroup::HtmlInline,
        RuleGroup::HtmlBlock,
        RuleGroup::Image,
        RuleGroup::BlockImage,
        RuleGroup::Strike,
        RuleGroup::OrderedList,
        RuleGroup::Italic,
        RuleGroup::HorizontalRule,
        RuleGroup::Heading,
        RuleGroup::CodeBlock,
        RuleGroup::Code,
        RuleGroup::BulletList,
        RuleGroup::Blockquote,
        RuleGroup::Bold,
    ];

    /// The rules the extension registers, in its order. HtmlNodes.tsx asks
    /// whether the MDX nodes are loaded; that is the state's syntax.
    pub fn rules(self, syntax: &BodySyntax) -> Vec<InputRule> {
        let mdx = syntax.is_mdx();
        let templates = syntax.templates;
        match self {
            RuleGroup::Template => vec![source_rule(
                NodeKind::RawInline,
                Box::new(move |text| finders::template(text, templates)),
            )],
            RuleGroup::HtmlInline => vec![html_rule(NodeKind::HtmlInline, false, mdx)],
            RuleGroup::HtmlBlock => vec![html_rule(NodeKind::HtmlBlock, true, mdx)],
            RuleGroup::Image => vec![image_rule(NodeKind::Image)],
            RuleGroup::BlockImage => vec![image_rule(NodeKind::BlockImage)],
            RuleGroup::Strike => vec![mark_input_rule(
                Box::new(|text| finders::delimited(text, "~~")),
                MarkKind::Strike,
                None,
            )],
            RuleGroup::OrderedList => vec![wrapping_input_rule(
                Box::new(finders::ordered_list),
                NodeKind::OrderedList,
                Some(Box::new(|matched| {
                    let mut attrs = Attrs::new();
                    attrs.insert("start".into(), js_number(matched.group(1).unwrap_or("")));
                    Some(attrs)
                })),
                // Joins only a plain numbered list whose numbering this item
                // continues; lettered or roman lists stay separate.
                Some(Box::new(|matched, node| {
                    let has_default_type = match node.attrs.get("type") {
                        None | Some(Value::Null) => true,
                        Some(Value::String(kind)) => kind.is_empty() || kind == "1",
                        Some(Value::Bool(flag)) => !flag,
                        Some(Value::Number(n)) => n.as_f64() == Some(0.0),
                        Some(_) => false,
                    };
                    let start = node
                        .attrs
                        .get("start")
                        .and_then(Value::as_f64)
                        .unwrap_or(f64::NAN);
                    let typed = js_number(matched.group(1).unwrap_or(""))
                        .as_f64()
                        .unwrap_or(f64::NAN);
                    has_default_type && node.child_count() as f64 + start == typed
                })),
            )],
            RuleGroup::Italic => vec![
                mark_input_rule(
                    Box::new(|text| finders::delimited(text, "*")),
                    MarkKind::Italic,
                    None,
                ),
                mark_input_rule(
                    Box::new(|text| finders::delimited(text, "_")),
                    MarkKind::Italic,
                    None,
                ),
            ],
            RuleGroup::HorizontalRule => vec![node_input_rule(
                Box::new(finders::horizontal_rule),
                NodeKind::HorizontalRule,
                None,
            )],
            RuleGroup::Heading => (1..=6)
                .map(|level| {
                    textblock_type_input_rule(
                        Box::new(move |text| finders::heading(text, level)),
                        NodeKind::Heading,
                        Some(Box::new(move |_| {
                            let mut attrs = Attrs::new();
                            attrs.insert("level".into(), Value::from(level));
                            Some(attrs)
                        })),
                    )
                })
                .collect(),
            RuleGroup::CodeBlock => ["```", "~~~"]
                .into_iter()
                .map(|fence| {
                    textblock_type_input_rule(
                        Box::new(move |text| finders::code_fence(text, fence)),
                        NodeKind::CodeBlock,
                        Some(language_attributes()),
                    )
                })
                .collect(),
            RuleGroup::Code => vec![mark_input_rule(
                Box::new(finders::inline_code),
                MarkKind::Code,
                None,
            )],
            RuleGroup::BulletList => vec![wrapping_input_rule(
                Box::new(finders::bullet_list),
                NodeKind::BulletList,
                None,
                None,
            )],
            RuleGroup::Blockquote => vec![wrapping_input_rule(
                Box::new(finders::blockquote),
                NodeKind::Blockquote,
                None,
                None,
            )],
            RuleGroup::Bold => vec![
                mark_input_rule(
                    Box::new(|text| finders::delimited(text, "**")),
                    MarkKind::Bold,
                    None,
                ),
                mark_input_rule(
                    Box::new(|text| finders::delimited(text, "__")),
                    MarkKind::Bold,
                    None,
                ),
            ],
        }
    }
}

/// `{ language: match[1] }`; a fence without a language leaves the
/// attribute unset rather than null, as JavaScript's `undefined` does.
fn language_attributes() -> GetAttributes {
    Box::new(|matched| {
        let mut attrs = Attrs::new();
        if let Some(language) = matched.group(1) {
            attrs.insert("language".into(), Value::from(language));
        }
        Some(attrs)
    })
}

/// The image extension's rule, shared by the inline and block image nodes:
/// alt, src and title from groups 2 to 4.
fn image_rule(kind: NodeKind) -> InputRule {
    node_input_rule(
        Box::new(finders::image),
        kind,
        Some(Box::new(|matched: &RuleMatch| {
            let mut attrs = Attrs::new();
            for (name, index) in [("src", 3), ("alt", 2), ("title", 4)] {
                if let Some(value) = matched.group(index) {
                    attrs.insert(name.into(), Value::from(value));
                }
            }
            Some(attrs)
        })),
    )
}

/// HtmlNodes.tsx's rule: a finished element becomes an HTML node keeping
/// its source.
fn html_rule(kind: NodeKind, block: bool, mdx: bool) -> InputRule {
    source_rule(kind, Box::new(move |text| finders::html(text, block, mdx)))
}

/// Makes what `find` finds a node that keeps it as its source.
fn source_rule(kind: NodeKind, find: Finder) -> InputRule {
    node_input_rule(
        find,
        kind,
        Some(Box::new(|matched: &RuleMatch| {
            let source = matched.data_source.as_deref().unwrap_or(matched.full());
            let mut attrs = Attrs::new();
            attrs.insert("source".into(), Value::from(source));
            Some(attrs)
        })),
    )
}

/// JavaScript's unary `+` on a digit string, as JSON: an integer when it is
/// one, else the nearest double.
fn js_number(digits: &str) -> Value {
    if let Ok(n) = digits.parse::<u64>() {
        if n <= (1u64 << 53) {
            return Value::from(n);
        }
    }
    let n = digits.parse::<f64>().unwrap_or(f64::NAN);
    Number::from_f64(n).map_or(Value::Null, Value::Number)
}

/// TipTap's `run` for one plugin: tries each rule on the text before `from`
/// plus `text`, and returns the first rule's transaction that changed
/// something. Nothing fires inside code blocks or next to code-marked text.
fn run(
    state: &EditorState,
    rules: &[InputRule],
    from: usize,
    to: usize,
    text: &str,
) -> Option<Transaction> {
    let resolved = state.doc.resolve(from).ok()?;
    if resolved.parent().kind.is_code() {
        return None;
    }
    let neighbour = resolved.node_before().or_else(|| resolved.node_after());
    if neighbour.is_some_and(|node| node.marks.iter().any(|mark| mark.kind.is_code())) {
        return None;
    }
    let text_before = rule::text_before(&resolved) + text;
    for rule in rules {
        let Some(matched) = (rule.find)(&text_before) else {
            continue;
        };
        // The match ends with the typed text, which is not in the document
        // yet; JavaScript would throw on a range starting before zero.
        let Some(range_from) = (from + text.len()).checked_sub(matched.full().len()) else {
            continue;
        };
        let range = Range {
            from: range_from,
            to,
        };
        let mut tr = state.tr();
        if (rule.handler)(state, &mut tr, range, &matched).is_none() || tr.steps.is_empty() {
            continue;
        }
        if rule.undoable {
            tr.meta.input_rule = Some(Arc::new(InputRuleUndo {
                steps: tr.steps.clone(),
                docs: tr.docs.clone(),
                from,
                to,
                text: text.to_string(),
            }));
        }
        return Some(tr);
    }
    None
}

/// Runs one extension's rules for `text` typed over `from..to`, as that
/// extension's input-rules plugin would. The transaction records what it
/// replaced in `meta.input_rule`.
pub fn run_group(
    state: &EditorState,
    group: RuleGroup,
    from: usize,
    to: usize,
    text: &str,
) -> Option<Transaction> {
    run(state, &group.rules(&state.config.syntax), from, to, text)
}

/// Whether a template is being typed, in which nothing else means anything.
fn in_template(state: &EditorState, from: usize) -> bool {
    let syntax = state.config.syntax.templates;
    let before = state.doc.resolve(from).ok();
    before.is_some_and(|before| is_unclosed(&rule::text_before(&before), syntax))
}

/// `handleTextInput` across every rule group in plugin order.
pub fn handle_text_input(
    state: &EditorState,
    from: usize,
    to: usize,
    text: &str,
) -> Option<Transaction> {
    let template = run_group(state, RuleGroup::Template, from, to, text);
    if template.is_some() || in_template(state, from) {
        return template;
    }
    RuleGroup::ORDER
        .iter()
        .find_map(|group| run_group(state, *group, from, to, text))
}
