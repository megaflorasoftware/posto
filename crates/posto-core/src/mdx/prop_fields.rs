//! Bridges Astro `Props` declarations and MDX prop attributes to the schema
//! field model, so component cards render the same controls as the frontmatter
//! form. Types that don't map to a form control (generics, object shapes,
//! imported types, …) return `None` and fall back to a raw expression input.

use super::mdx::{is_js_space, js_trim, parse_type_members, AstroPropDef, MdxProp, MdxPropKind};
use crate::types::{
    Collection, CollectionSchema, EntryType, Field, FieldOptions, IdScheme, ListOption,
    MediaLibrary,
};
use serde_json::{Number, Value};

/// Splits a type string on top-level `|`, respecting brackets and quotes.
fn split_union(kind: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0i64;
    let mut quote: Option<char> = None;
    let mut current = String::new();
    for ch in kind.chars() {
        if let Some(q) = quote {
            current.push(ch);
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => {
                quote = Some(ch);
                current.push(ch);
            }
            '<' | '(' | '[' | '{' => {
                depth += 1;
                current.push(ch);
            }
            '>' | ')' | ']' | '}' => {
                depth -= 1;
                current.push(ch);
            }
            '|' if depth == 0 => parts.push(std::mem::take(&mut current)),
            _ => current.push(ch),
        }
    }
    parts.push(current);
    parts
        .iter()
        .map(|part| js_trim(part).to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

/// Inner text of a string-literal type member, or `None` when it isn't one.
fn literal_value(member: &str) -> Option<&str> {
    let quote = member
        .chars()
        .next()
        .filter(|&ch| ch == '"' || ch == '\'')?;
    if member.len() < 2 || !member.ends_with(quote) {
        return None;
    }
    Some(&member[1..member.len() - 1])
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AstroPropTypeContext {
    /// Every collection with a schema. Collection-aware Astro utility types resolve against these.
    pub collections: Vec<CollectionSchema>,
    /// File-backed collections that can power reference pickers.
    pub editable_collections: Option<Vec<Collection>>,
    /// Collections discovered as managed image libraries.
    pub media_libraries: Option<Vec<MediaLibrary>>,
}

fn collection_schema<'a>(
    context: Option<&'a AstroPropTypeContext>,
    collection: &str,
) -> Option<&'a CollectionSchema> {
    context?
        .collections
        .iter()
        .find(|entry| entry.name == collection)
}

fn editable_collection<'a>(
    context: Option<&'a AstroPropTypeContext>,
    collection: &str,
) -> Option<&'a Collection> {
    context?
        .editable_collections
        .as_ref()?
        .iter()
        .find(|entry| entry.kind == EntryType::Collection && entry.name == collection)
        // Without knowing where its files are, there are none to pick from.
        .filter(|entry| entry.unresolved != Some(true))
}

fn clone_field(field: &Field, name: &str) -> Field {
    Field {
        name: name.to_string(),
        ..field.clone()
    }
}

fn simple_field(name: &str, kind: &str) -> Field {
    Field {
        name: name.to_string(),
        kind: kind.to_string(),
        ..Field::default()
    }
}

fn field_with_options(name: &str, kind: &str, options: FieldOptions) -> Field {
    Field {
        options,
        ..simple_field(name, kind)
    }
}

fn select_field(name: &str, values: Vec<String>) -> Field {
    let options = FieldOptions {
        values: Some(values.into_iter().map(Value::String).collect()),
        ..FieldOptions::default()
    };
    field_with_options(name, "select", options)
}

fn collection_data_field(
    name: &str,
    collection: &CollectionSchema,
    path: &[String],
) -> Option<Field> {
    if path.is_empty() {
        return Some(Field {
            fields: Some(
                collection
                    .fields
                    .iter()
                    .filter(|field| field.name != "body")
                    .cloned()
                    .collect(),
            ),
            ..simple_field(name, "object")
        });
    }
    let mut fields: &[Field] = &collection.fields;
    let mut selected: Option<&Field> = None;
    for segment in path {
        let found = fields.iter().find(|field| &field.name == segment)?;
        selected = Some(found);
        fields = found.fields.as_deref().unwrap_or(&[]);
    }
    selected.map(|field| clone_field(field, name))
}

/// `^CollectionEntry<(["'])([^"']+)\1>([\s\S]*)$`: the collection name and the
/// accessor text after the type arguments. Written by hand because the regex
/// crate has no backreferences; `[^"']+` can't backtrack past a quote, so the
/// first quote after the name must be the matching one.
fn collection_entry(compact: &str) -> Option<(&str, &str)> {
    let rest = compact.strip_prefix("CollectionEntry<")?;
    let quote = rest.chars().next().filter(|&ch| ch == '"' || ch == '\'')?;
    let inner = &rest[1..];
    let close = inner.find(['"', '\''])?;
    if close == 0 || !inner[close..].starts_with(quote) {
        return None;
    }
    let after = inner[close + 1..].strip_prefix('>')?;
    Some((&inner[..close], after))
}

/// Maps Astro's generated content utility types to values the MDX author can
/// safely serialize. Full CollectionEntry/SchemaContext values remain raw
/// expressions: they are runtime objects and must not be fabricated as JSON.
/// The outer `None` means "not an Astro content type"; `Some(None)` means it
/// is one, with no form control.
fn astro_content_field(
    name: &str,
    kind: &str,
    context: Option<&AstroPropTypeContext>,
) -> Option<Option<Field>> {
    let compact: String = kind.chars().filter(|&ch| !is_js_space(ch)).collect();
    if compact == "CollectionKey" {
        let values: Vec<String> = context
            .map(|context| context.collections.iter().map(|c| c.name.clone()).collect())
            .unwrap_or_default();
        return Some((!values.is_empty()).then(|| select_field(name, values)));
    }
    if compact == "SchemaContext" {
        return Some(None);
    }

    let (collection_name, accessor) = collection_entry(&compact)?;
    let collection = collection_schema(context, collection_name);
    let editable = editable_collection(context, collection_name);
    // A complete entry includes compiled/runtime-only properties. It is valid
    // as a prop type, but can only be authored as an expression such as `{post}`.
    if accessor.is_empty() {
        return Some(None);
    }

    let path = accessor_path(accessor);
    let rebuilt: usize = path.iter().map(|segment| segment.len() + 4).sum();
    if rebuilt != accessor.len() || path.is_empty() {
        return Some(None);
    }

    let (property, data_path) = (&path[0], &path[1..]);
    let field = match property.as_str() {
        "id" => {
            if collection.is_none() {
                return Some(None);
            }
            let is_library = context
                .and_then(|context| context.media_libraries.as_ref())
                .is_some_and(|libraries| {
                    libraries
                        .iter()
                        .any(|library| library.collection == collection_name)
                });
            let derivable = editable.is_some_and(|entry| entry.opaque_entry_ids != Some(true));
            if is_library || derivable {
                let options = FieldOptions {
                    collection: Some(collection_name.into()),
                    id_scheme: Some(IdScheme::Framework),
                    ..FieldOptions::default()
                };
                Some(field_with_options(name, "reference", options))
            } else {
                Some(simple_field(name, "string"))
            }
        }
        "filePath" => {
            if editable.is_some() {
                let options = FieldOptions {
                    collection: Some(collection_name.into()),
                    ..FieldOptions::default()
                };
                Some(field_with_options(name, "reference", options))
            } else {
                collection.map(|_| simple_field(name, "string"))
            }
        }
        "collection" => Some(select_field(name, vec![collection_name.to_string()])),
        "data" => collection.and_then(|c| collection_data_field(name, c, data_path)),
        "body" => data_path.is_empty().then(|| simple_field(name, "text")),
        // RenderedContent is loader/compiler output, not authorable source data.
        _ => None,
    };
    Some(field)
}

/// Segments of `['a']["b"]` accessors, as `\[['"]([^'"]+)['"]\]` matches them.
fn accessor_path(accessor: &str) -> Vec<String> {
    let bytes = accessor.as_bytes();
    let mut path = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'[' && matches!(bytes.get(i + 1), Some(b'"' | b'\'')) {
            let start = i + 2;
            let len = accessor[start..]
                .find(['"', '\''])
                .unwrap_or(accessor.len() - start);
            let end = start + len;
            if len > 0 && bytes.get(end + 1) == Some(&b']') {
                path.push(accessor[start..end].to_string());
                i = end + 2;
                continue;
            }
        }
        i += 1;
    }
    path
}

fn type_field(name: &str, kind: &str, context: Option<&AstroPropTypeContext>) -> Option<Field> {
    let members: Vec<String> = split_union(kind)
        .into_iter()
        .filter(|m| m != "undefined" && m != "null")
        .collect();
    if members.is_empty() {
        return None;
    }
    if members.len() > 1 {
        let literals: Option<Vec<String>> = members
            .iter()
            .map(|m| literal_value(m).map(str::to_string))
            .collect();
        return literals.map(|values| select_field(name, values));
    }
    let single = members[0].as_str();
    if let Some(literal) = literal_value(single) {
        return Some(select_field(name, vec![literal.to_string()]));
    }
    match single {
        "string" => return Some(simple_field(name, "string")),
        "number" => return Some(simple_field(name, "number")),
        "boolean" => return Some(simple_field(name, "boolean")),
        _ => {}
    }
    // Resolve the container before Astro utility types: for
    // `CollectionEntry<'media'>['id'][]`, the trailing array brackets are not
    // part of the indexed-access expression.
    let item = if let Some(item) = single.strip_suffix("[]") {
        Some(js_trim(item))
    } else {
        single
            .strip_prefix("ReadonlyArray<")
            .or_else(|| single.strip_prefix("Array<"))
            .and_then(|rest| rest.strip_suffix('>'))
            .filter(|inner| !inner.is_empty())
            .map(js_trim)
    };
    if let Some(mut item) = item {
        if item.starts_with('(') && item.ends_with(')') && item.len() >= 2 {
            item = js_trim(&item[1..item.len() - 1]);
        }
        let item_field = type_field(name, item, context)?;
        if item_field.is_list() {
            // Nested arrays have no control.
            return None;
        }
        return Some(Field {
            list: Some(ListOption::Enabled(true)),
            ..item_field
        });
    }
    if let Some(field) = astro_content_field(name, single, context) {
        return field;
    }
    if single.starts_with('{') && single.ends_with('}') && single.len() >= 2 {
        let mut children = Vec::new();
        for member in parse_type_members(&single[1..single.len() - 1]) {
            // Any unmappable member sends the whole prop to raw expression
            // editing; a partial form would drop the members it can't render.
            let mut child = type_field(&member.name, &member.kind, context)?;
            if !member.optional {
                child.required = Some(true);
            }
            children.push(child);
        }
        if children.is_empty() {
            return None;
        }
        return Some(Field {
            fields: Some(children),
            ..simple_field(name, "object")
        });
    }
    None
}

/// Form field for a declared Astro prop, or `None` when the type has no
/// matching control and the prop should edit as a raw expression.
pub fn astro_prop_field(
    def: &AstroPropDef,
    context: Option<&AstroPropTypeContext>,
) -> Option<Field> {
    let mut field = type_field(&def.name, &def.kind, context)?;
    if !def.optional {
        field.required = Some(true);
    }
    Some(field)
}

/// A JavaScript value as `propJsValue` produces and `jsValueProp` consumes it.
/// JSON has no `undefined`, which authored props can contain and which
/// behaves differently from `null` (absent keys, `[null]` when stringified).
#[derive(Clone, Debug, PartialEq)]
pub enum JsValue {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<JsValue>),
    /// Properties in JavaScript's own order: array-index keys ascending, then
    /// the rest in insertion order. `JsValue::set` keeps that order.
    Object(Vec<(String, JsValue)>),
}

impl JsValue {
    /// `object[key] = value`.
    pub fn set(entries: &mut Vec<(String, JsValue)>, key: String, value: JsValue) {
        if let Some(entry) = entries.iter_mut().find(|(k, _)| *k == key) {
            entry.1 = value;
            return;
        }
        match array_index(&key) {
            Some(index) => {
                let at = entries
                    .iter()
                    .position(|(k, _)| array_index(k).is_none_or(|other| other > index))
                    .unwrap_or(entries.len());
                entries.insert(at, (key, value));
            }
            None => entries.push((key, value)),
        }
    }

    /// The property `key` of an object; `Undefined` when absent.
    pub fn get(&self, key: &str) -> &JsValue {
        match self {
            JsValue::Object(entries) => entries
                .iter()
                .find(|(k, _)| k == key)
                .map_or(&JsValue::Undefined, |(_, v)| v),
            _ => &JsValue::Undefined,
        }
    }

    /// Converts form data. JSON numbers that don't fit an `f64` become NaN,
    /// which no JSON number does in practice.
    pub fn from_json(value: &Value) -> JsValue {
        match value {
            Value::Null => JsValue::Null,
            Value::Bool(b) => JsValue::Bool(*b),
            Value::Number(n) => JsValue::Number(n.as_f64().unwrap_or(f64::NAN)),
            Value::String(s) => JsValue::String(s.clone()),
            Value::Array(items) => JsValue::Array(items.iter().map(JsValue::from_json).collect()),
            Value::Object(map) => {
                let mut entries = Vec::new();
                for (key, value) in map {
                    JsValue::set(&mut entries, key.clone(), JsValue::from_json(value));
                }
                JsValue::Object(entries)
            }
        }
    }

    /// The value as `JSON.parse(JSON.stringify(value))` would give it: `None`
    /// for `undefined`, which has no JSON form.
    pub fn to_json(&self) -> Option<Value> {
        Some(match self {
            JsValue::Undefined => return None,
            JsValue::Null => Value::Null,
            JsValue::Bool(b) => Value::Bool(*b),
            JsValue::Number(n) => json_number(*n),
            JsValue::String(s) => Value::String(s.clone()),
            JsValue::Array(items) => Value::Array(
                items
                    .iter()
                    .map(|item| item.to_json().unwrap_or(Value::Null))
                    .collect(),
            ),
            JsValue::Object(entries) => Value::Object(
                entries
                    .iter()
                    .filter_map(|(k, v)| v.to_json().map(|v| (k.clone(), v)))
                    .collect(),
            ),
        })
    }

    /// `JSON.stringify(value)`; `None` for `undefined`.
    pub fn stringify(&self) -> Option<String> {
        let mut out = String::new();
        if !self.write_json(&mut out) {
            return None;
        }
        Some(out)
    }

    fn write_json(&self, out: &mut String) -> bool {
        match self {
            JsValue::Undefined => return false,
            JsValue::Null => out.push_str("null"),
            JsValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            JsValue::Number(n) if n.is_finite() => out.push_str(&js_number_string(*n)),
            JsValue::Number(_) => out.push_str("null"),
            JsValue::String(s) => write_json_string(s, out),
            JsValue::Array(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    if !item.write_json(out) {
                        out.push_str("null");
                    }
                }
                out.push(']');
            }
            JsValue::Object(entries) => {
                out.push('{');
                let mut first = true;
                for (key, value) in entries {
                    if matches!(value, JsValue::Undefined) {
                        continue;
                    }
                    if !first {
                        out.push(',');
                    }
                    first = false;
                    write_json_string(key, out);
                    out.push(':');
                    value.write_json(out);
                }
                out.push('}');
            }
        }
        true
    }
}

/// A canonical array index (`"0"`, `"17"`, not `"01"`), which JavaScript
/// orders before other keys.
fn array_index(key: &str) -> Option<u32> {
    if key.is_empty() || (key.len() > 1 && key.starts_with('0')) {
        return None;
    }
    if !key.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    key.parse::<u32>().ok().filter(|&index| index != u32::MAX)
}

fn json_number(n: f64) -> Value {
    if !n.is_finite() {
        return Value::Null;
    }
    if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
        // Integral values stay integers, as `JSON.parse` would read them back.
        return Value::Number(Number::from(n as i64));
    }
    Number::from_f64(n).map_or(Value::Null, Value::Number)
}

fn write_json_string(text: &str, out: &mut String) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
}

/// `String(number)`: the shortest digits that round-trip, laid out the way
/// ECMAScript's Number::toString does (exponent form below 1e-6 and from 1e21).
pub(crate) fn js_number_string(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n == 0.0 {
        return "0".into();
    }
    if n.is_infinite() {
        return if n > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    let sign = if n < 0.0 { "-" } else { "" };
    // `{:e}` prints the shortest round-trip digits as `d.ddde±x`.
    let formatted = format!("{:e}", n.abs());
    let (mantissa, exponent) = formatted.split_once('e').unwrap_or((&formatted, "0"));
    let digits: String = mantissa.chars().filter(|ch| *ch != '.').collect();
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let k = digits.len() as i32;
    let n_pos = exponent + 1;
    let body = if k <= n_pos && n_pos <= 21 {
        format!("{digits}{}", "0".repeat((n_pos - k) as usize))
    } else if 0 < n_pos && n_pos <= 21 {
        let (int, frac) = digits.split_at(n_pos as usize);
        format!("{int}.{frac}")
    } else if -6 < n_pos && n_pos <= 0 {
        format!("0.{}{digits}", "0".repeat((-n_pos) as usize))
    } else {
        let e = n_pos - 1;
        let e_sign = if e < 0 { "-" } else { "+" };
        let (first, rest) = digits.split_at(1);
        if rest.is_empty() {
            format!("{first}e{e_sign}{}", e.abs())
        } else {
            format!("{first}.{rest}e{e_sign}{}", e.abs())
        }
    };
    format!("{sign}{body}")
}

/// Parses a JS literal expression: JSON plus what authored MDX actually
/// contains (single-quoted strings, bare object keys, trailing commas,
/// `undefined`). Fails on anything dynamic (identifiers, calls, templates).
struct LiteralParser<'a> {
    src: &'a str,
    i: usize,
}

struct NotLiteral;

impl LiteralParser<'_> {
    fn peek(&self) -> Option<char> {
        self.src[self.i..].chars().next()
    }

    fn ws(&mut self) {
        while let Some(ch) = self.peek().filter(|&ch| is_js_space(ch)) {
            self.i += ch.len_utf8();
        }
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.i += ch.len_utf8();
        Some(ch)
    }

    fn string(&mut self) -> Result<String, NotLiteral> {
        let quote = self.bump().ok_or(NotLiteral)?;
        let mut out = String::new();
        while let Some(ch) = self.bump() {
            if ch == quote {
                return Ok(out);
            }
            if ch == '\\' {
                match self.bump() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(other),
                    // A trailing backslash leaves the string unterminated.
                    None => return Err(NotLiteral),
                }
            } else {
                out.push(ch);
            }
        }
        Err(NotLiteral)
    }

    fn take_while(&mut self, first: impl Fn(u8) -> bool, rest: impl Fn(u8) -> bool) -> &str {
        let bytes = &self.src.as_bytes()[self.i..];
        let len = match bytes.first() {
            Some(&b) if first(b) => 1 + bytes[1..].iter().take_while(|&&b| rest(b)).count(),
            _ => 0,
        };
        let start = self.i;
        self.i += len;
        &self.src[start..self.i]
    }

    /// `^-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?`
    fn number_len(&self) -> usize {
        let bytes = &self.src.as_bytes()[self.i..];
        let digits = |from: usize| {
            bytes[from..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count()
        };
        let mut at = usize::from(bytes.first() == Some(&b'-'));
        let int = digits(at);
        if int == 0 {
            return 0;
        }
        at += int;
        if bytes.get(at) == Some(&b'.') {
            let frac = digits(at + 1);
            if frac > 0 {
                at += 1 + frac;
            }
        }
        if matches!(bytes.get(at), Some(b'e' | b'E')) {
            let sign = usize::from(matches!(bytes.get(at + 1), Some(b'+' | b'-')));
            let exp = digits(at + 1 + sign);
            if exp > 0 {
                at += 1 + sign + exp;
            }
        }
        at
    }

    fn value(&mut self) -> Result<JsValue, NotLiteral> {
        self.ws();
        match self.peek() {
            Some('{') => {
                self.i += 1;
                let mut out = Vec::new();
                self.ws();
                if self.peek() == Some('}') {
                    self.i += 1;
                    return Ok(JsValue::Object(out));
                }
                loop {
                    self.ws();
                    let key = if matches!(self.peek(), Some('"' | '\'')) {
                        self.string()?
                    } else {
                        let ident = self.take_while(
                            |b| b.is_ascii_alphabetic() || b == b'_' || b == b'$',
                            |b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$',
                        );
                        if ident.is_empty() {
                            return Err(NotLiteral);
                        }
                        ident.to_string()
                    };
                    self.ws();
                    if self.peek() != Some(':') {
                        return Err(NotLiteral);
                    }
                    self.i += 1;
                    let value = self.value()?;
                    JsValue::set(&mut out, key, value);
                    self.ws();
                    if self.peek() == Some(',') {
                        self.i += 1;
                        self.ws();
                        if self.peek() != Some('}') {
                            continue;
                        }
                    }
                    if self.peek() != Some('}') {
                        return Err(NotLiteral);
                    }
                    self.i += 1;
                    return Ok(JsValue::Object(out));
                }
            }
            Some('[') => {
                self.i += 1;
                let mut out = Vec::new();
                self.ws();
                if self.peek() == Some(']') {
                    self.i += 1;
                    return Ok(JsValue::Array(out));
                }
                loop {
                    out.push(self.value()?);
                    self.ws();
                    if self.peek() == Some(',') {
                        self.i += 1;
                        self.ws();
                        if self.peek() != Some(']') {
                            continue;
                        }
                    }
                    if self.peek() != Some(']') {
                        return Err(NotLiteral);
                    }
                    self.i += 1;
                    return Ok(JsValue::Array(out));
                }
            }
            Some('"' | '\'') => self.string().map(JsValue::String),
            _ => {
                let len = self.number_len();
                if len > 0 {
                    let text = &self.src[self.i..self.i + len];
                    self.i += len;
                    return text
                        .parse::<f64>()
                        .map(JsValue::Number)
                        .map_err(|_| NotLiteral);
                }
                let word = self.take_while(|b| b.is_ascii_lowercase(), |b| b.is_ascii_lowercase());
                match word {
                    "true" => Ok(JsValue::Bool(true)),
                    "false" => Ok(JsValue::Bool(false)),
                    "null" => Ok(JsValue::Null),
                    "undefined" => Ok(JsValue::Undefined),
                    _ => Err(NotLiteral),
                }
            }
        }
    }
}

fn parse_literal(src: &str) -> Result<JsValue, NotLiteral> {
    let mut parser = LiteralParser { src, i: 0 };
    let result = parser.value()?;
    parser.ws();
    if parser.i != src.len() {
        return Err(NotLiteral);
    }
    Ok(result)
}

/// What a prop carries: a plain value, or `Unparsed` (the TypeScript's
/// `UNPARSED` symbol) for dynamic expressions that aren't literal data.
#[derive(Clone, Debug, PartialEq)]
pub enum PropValue {
    Unparsed,
    Value(JsValue),
}

/// JS value carried by a prop: strings verbatim, shorthand booleans as true,
/// literal expressions parsed into plain data. Anything dynamic comes back as
/// `Unparsed`.
pub fn prop_js_value(prop: &MdxProp) -> PropValue {
    match prop.kind {
        MdxPropKind::String => PropValue::Value(JsValue::String(prop.value.clone())),
        MdxPropKind::Boolean => PropValue::Value(JsValue::Bool(true)),
        MdxPropKind::Spread => PropValue::Unparsed,
        MdxPropKind::Expression => match parse_literal(js_trim(&prop.value)) {
            Ok(value) => PropValue::Value(value),
            Err(NotLiteral) => PropValue::Unparsed,
        },
    }
}

/// Prop attribute for an edited JS value; `None` removes the prop. `false` on
/// an optional prop removes it (absent ≈ false), but a required prop keeps an
/// explicit `{false}`.
pub fn js_value_prop(name: &str, value: &JsValue, required: bool) -> Option<MdxProp> {
    let prop = |value: String, kind| MdxProp {
        name: name.to_string(),
        value,
        kind,
    };
    match value {
        JsValue::Undefined | JsValue::Null => None,
        JsValue::String(s) if s.is_empty() => None,
        JsValue::Bool(true) => Some(prop("true".into(), MdxPropKind::Boolean)),
        JsValue::Bool(false) if required => Some(prop("false".into(), MdxPropKind::Expression)),
        JsValue::Bool(false) => None,
        JsValue::String(s) => Some(prop(s.clone(), MdxPropKind::String)),
        JsValue::Number(n) => Some(prop(js_number_string(*n), MdxPropKind::Expression)),
        JsValue::Array(items) if items.is_empty() && !required => None,
        JsValue::Array(_) | JsValue::Object(_) => Some(prop(
            value.stringify().unwrap_or_default(),
            MdxPropKind::Expression,
        )),
    }
}

fn scalar_fits(field: &Field, value: &JsValue) -> bool {
    // Empty slots fit anything: absent members, and the "" placeholders the
    // form's add-item flow writes for every new list entry.
    match value {
        JsValue::Undefined | JsValue::Null => return true,
        JsValue::String(s) if s.is_empty() => return true,
        _ => {}
    }
    match field.kind.as_str() {
        "string" | "select" | "reference" => matches!(value, JsValue::String(_)),
        "number" => matches!(value, JsValue::Number(_)),
        "boolean" => matches!(value, JsValue::Bool(_)),
        "object" => {
            let JsValue::Object(_) = value else {
                return false;
            };
            field
                .fields
                .iter()
                .flatten()
                .all(|child| value_fits(child, value.get(&child.name)))
        }
        _ => true,
    }
}

/// True when a parsed prop value is shaped for the field's control, so the
/// form can edit it without mangling (mismatches keep the expression input).
pub fn value_fits(field: &Field, value: &JsValue) -> bool {
    if matches!(value, JsValue::Undefined) {
        return true;
    }
    if field.is_list() {
        return match value {
            JsValue::Array(items) => items.iter().all(|item| scalar_fits(field, item)),
            _ => false,
        };
    }
    scalar_fits(field, value)
}
