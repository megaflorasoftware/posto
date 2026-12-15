//! marked's token objects.

use std::any::Any;
use std::fmt;
use std::sync::Arc;

use serde_json::{json, Map, Value};

/// The kind of the placeholder that stands in a token list until the
/// deferred inline pass fills it. It can't collide with a real token type
/// because marked's types never contain a NUL.
const PENDING_INLINE: &str = "\0marked:pending-inline";

/// One marked token. Fields mirror marked's token properties; each is `None`
/// on tokens where marked leaves the property out.
#[derive(Clone, Default)]
pub struct Token {
    /// marked's `type`.
    pub kind: String,
    pub raw: String,
    pub text: Option<String>,
    pub tokens: Option<Vec<Token>>,
    pub depth: Option<u32>,
    pub lang: Option<String>,
    pub code_block_style: Option<String>,
    pub escaped: Option<bool>,
    pub ordered: Option<bool>,
    /// A list's start number. marked uses `""` for bullet lists; that is `None`.
    pub start: Option<u64>,
    pub loose: Option<bool>,
    pub items: Option<Vec<Token>>,
    pub task: Option<bool>,
    pub checked: Option<bool>,
    pub header: Option<Vec<TableCell>>,
    pub align: Option<Vec<Option<String>>>,
    pub rows: Option<Vec<Vec<TableCell>>>,
    pub href: Option<String>,
    /// A link's title. marked's `null` title is `None` too.
    pub title: Option<String>,
    pub block: Option<bool>,
    pub pre: Option<bool>,
    pub in_link: Option<bool>,
    pub in_raw_block: Option<bool>,
    /// A `def` token's normalized label.
    pub tag: Option<String>,
    /// TipTap's ordered-list tokens carry this; marked itself never sets it.
    pub type_marker: Option<String>,
    /// Token lists owned by an extension token. The deferred inline pass
    /// fills pending lists here as it does in `tokens`.
    pub nested: Vec<Vec<Token>>,
    /// Opaque extension payload.
    pub custom: Option<Arc<dyn Any + Send + Sync>>,
}

/// One cell of a GFM table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableCell {
    pub text: String,
    pub tokens: Vec<Token>,
    pub header: bool,
    pub align: Option<String>,
}

impl Token {
    pub fn new(kind: &str, raw: impl Into<String>) -> Token {
        Token {
            kind: kind.to_string(),
            raw: raw.into(),
            ..Token::default()
        }
    }

    /// A placeholder for a list of inline tokens that `Lexer::lex` fills in
    /// once the block pass is done (marked's `inlineQueue`). Lists returned
    /// by `Lexer::block_tokens` inside an extension still hold these until
    /// `lex` finishes.
    pub(crate) fn pending_inline(id: usize) -> Token {
        Token {
            kind: PENDING_INLINE.to_string(),
            start: Some(id as u64),
            ..Token::default()
        }
    }

    /// Whether this is a placeholder awaiting the deferred inline pass.
    pub fn is_pending_inline(&self) -> bool {
        self.kind == PENDING_INLINE
    }

    pub(crate) fn pending_id(&self) -> Option<usize> {
        if self.is_pending_inline() {
            self.start.and_then(|s| usize::try_from(s).ok())
        } else {
            None
        }
    }

    /// The token as marked's `JSON.stringify(token)` would show it. Extension
    /// fields (`nested`, `custom`) are left out.
    pub fn to_json(&self) -> Value {
        let mut map = Map::new();
        map.insert("type".into(), json!(self.kind));
        map.insert("raw".into(), json!(self.raw));
        let mut put = |key: &str, value: Option<Value>| {
            if let Some(value) = value {
                map.insert(key.into(), value);
            }
        };
        put("tag", self.tag.as_ref().map(|v| json!(v)));
        put("href", self.href.as_ref().map(|v| json!(v)));
        let link_with_title = matches!(self.kind.as_str(), "link" | "image")
            && (self.raw.starts_with('[') || self.raw.starts_with('!'));
        if link_with_title {
            // Links built from `[text](href)` or a reference always carry a
            // title, `null` when there is none; autolinks have no title key.
            put(
                "title",
                Some(self.title.as_ref().map_or(Value::Null, |v| json!(v))),
            );
        } else {
            put("title", self.title.as_ref().map(|v| json!(v)));
        }
        put("depth", self.depth.map(|v| json!(v)));
        put("lang", self.lang.as_ref().map(|v| json!(v)));
        put(
            "codeBlockStyle",
            self.code_block_style.as_ref().map(|v| json!(v)),
        );
        put("ordered", self.ordered.map(|v| json!(v)));
        if self.kind == "list" {
            put("start", Some(self.start.map_or(json!(""), |v| json!(v))));
        } else {
            put("start", self.start.map(|v| json!(v)));
        }
        put("loose", self.loose.map(|v| json!(v)));
        put("task", self.task.map(|v| json!(v)));
        put("checked", self.checked.map(|v| json!(v)));
        put("block", self.block.map(|v| json!(v)));
        put("pre", self.pre.map(|v| json!(v)));
        put("inLink", self.in_link.map(|v| json!(v)));
        put("inRawBlock", self.in_raw_block.map(|v| json!(v)));
        put("typeMarker", self.type_marker.as_ref().map(|v| json!(v)));
        put("text", self.text.as_ref().map(|v| json!(v)));
        put("escaped", self.escaped.map(|v| json!(v)));
        put(
            "header",
            self.header.as_ref().map(|cells| cells_json(cells)),
        );
        put(
            "align",
            self.align.as_ref().map(|align| {
                Value::Array(
                    align
                        .iter()
                        .map(|a| a.as_ref().map_or(Value::Null, |v| json!(v)))
                        .collect(),
                )
            }),
        );
        put(
            "rows",
            self.rows
                .as_ref()
                .map(|rows| Value::Array(rows.iter().map(|row| cells_json(row)).collect())),
        );
        put("items", self.items.as_ref().map(|items| tokens_json(items)));
        put(
            "tokens",
            self.tokens.as_ref().map(|tokens| tokens_json(tokens)),
        );
        Value::Object(map)
    }
}

impl TableCell {
    pub fn to_json(&self) -> Value {
        json!({
            "text": self.text,
            "tokens": tokens_json(&self.tokens),
            "header": self.header,
            "align": self.align,
        })
    }
}

/// `JSON.stringify` of a token list, as a JSON value.
pub fn tokens_json(tokens: &[Token]) -> Value {
    Value::Array(tokens.iter().map(Token::to_json).collect())
}

fn cells_json(cells: &[TableCell]) -> Value {
    Value::Array(cells.iter().map(TableCell::to_json).collect())
}

impl PartialEq for Token {
    fn eq(&self, other: &Token) -> bool {
        let custom_eq = match (&self.custom, &other.custom) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        custom_eq
            && self.kind == other.kind
            && self.raw == other.raw
            && self.text == other.text
            && self.tokens == other.tokens
            && self.depth == other.depth
            && self.lang == other.lang
            && self.code_block_style == other.code_block_style
            && self.escaped == other.escaped
            && self.ordered == other.ordered
            && self.start == other.start
            && self.loose == other.loose
            && self.items == other.items
            && self.task == other.task
            && self.checked == other.checked
            && self.header == other.header
            && self.align == other.align
            && self.rows == other.rows
            && self.href == other.href
            && self.title == other.title
            && self.block == other.block
            && self.pre == other.pre
            && self.in_link == other.in_link
            && self.in_raw_block == other.in_raw_block
            && self.tag == other.tag
            && self.type_marker == other.type_marker
            && self.nested == other.nested
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = f.debug_struct("Token");
        s.field("kind", &self.kind).field("raw", &self.raw);
        macro_rules! opt {
            ($($name:ident),*) => {
                $(if let Some(v) = &self.$name { s.field(stringify!($name), v); })*
            };
        }
        opt!(
            text,
            depth,
            lang,
            code_block_style,
            escaped,
            ordered,
            start,
            loose,
            task,
            checked,
            href,
            title,
            block,
            pre,
            in_link,
            in_raw_block,
            tag,
            type_marker,
            align,
            header,
            rows,
            items,
            tokens
        );
        if !self.nested.is_empty() {
            s.field("nested", &self.nested);
        }
        if self.custom.is_some() {
            s.field("custom", &"..");
        }
        s.finish()
    }
}
