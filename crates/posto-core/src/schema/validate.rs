//! Validates plain frontmatter values (`doc.toJS()` output) against the schema.
//! Keys are dotted paths ("author.email", "images.1.alt") so the form can show
//! errors next to the offending control.
//!
//! Required means the key is there with a value of the right kind. Empty text
//! and an empty list are values, unless the schema asks for more.

use super::{field_applies, is_unlisted_block, list_items};
use crate::jsext::js_trim;
use crate::types::{Field, Label, ListOption, Pattern, Scalar, UNSUPPORTED};
use serde_json::{Map, Number, Value};

/// Errors by dotted path, in the order they were found. A JavaScript `Map`
/// in the TypeScript; setting a key again keeps its position.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Errors(Vec<(String, String)>);

impl Errors {
    pub fn set(&mut self, key: &str, message: String) {
        match self.0.iter_mut().find(|(existing, _)| existing == key) {
            Some(entry) => entry.1 = message,
            None => self.0.push((key.to_string(), message)),
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(existing, _)| existing == key)
            .map(|(_, message)| message.as_str())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .map(|(key, message)| (key.as_str(), message.as_str()))
    }
}

impl IntoIterator for Errors {
    type Item = (String, String);
    type IntoIter = std::vec::IntoIter<(String, String)>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

fn is_blank(value: &Value) -> bool {
    matches!(value, Value::String(text) if js_trim(text).is_empty())
}

/// Whether a field has nothing a build could read: no key, `null`, or blank
/// text where text isn't what it takes.
fn is_missing(field: &Field, value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        // Only a path or an ID says something here.
        Some(value) => matches!(field.kind.as_str(), "image" | "reference") && is_blank(value),
    }
}

pub fn field_label(field: &Field) -> &str {
    match &field.label {
        Some(Label::Text(label)) => label,
        _ => &field.name,
    }
}

fn number_text(value: f64) -> String {
    crate::js::number_string(value)
}

fn limit(option: &Option<Number>) -> Option<f64> {
    option.as_ref().and_then(Number::as_f64)
}

/// What values of these kinds have to be, such as `a number or true or false`.
pub fn kinds_text(kinds: &[Scalar]) -> String {
    let names = kinds.iter().map(|kind| match kind {
        Scalar::String => "text",
        Scalar::Number => "a number",
        Scalar::Boolean => "true or false",
    });
    names.collect::<Vec<_>>().join(" or ")
}

/// What's wrong with a value of another kind than the field's. Text that holds
/// a number isn't listed, unless the field says what it takes.
pub(crate) fn wrong_kind(field: &Field, value: &Value) -> Option<String> {
    if let Some(kinds) = field.options.types.as_ref() {
        let fits = Scalar::of(value).is_some_and(|kind| kinds.contains(&kind));
        return (!fits).then(|| format!("Must be {}", kinds_text(kinds)));
    }
    wrong_shape(field, value).map(str::to_string)
}

fn wrong_shape(field: &Field, value: &Value) -> Option<&'static str> {
    let nested = value.is_array() || value.is_object();
    match field.kind.as_str() {
        "number" if !value.is_number() => Some("Must be a number"),
        "boolean" if !value.is_boolean() => Some("Must be true or false"),
        "date" if nested || value.is_boolean() || is_blank(value) => Some("Must be a date"),
        "string" | "text" if nested => Some("Must be text"),
        "object" if !value.is_object() => Some("Must be a group of fields"),
        _ => None,
    }
}

/// Whether a select offers this value, as this kind: `"1"` isn't `1`.
pub(crate) fn is_choice(options: &[Value], value: &Value) -> bool {
    options.iter().any(|option| {
        let option = match option {
            Value::Object(record) => match record.get("value") {
                None | Some(Value::Null) => record.get("name").unwrap_or(&Value::Null),
                Some(chosen) => chosen,
            },
            option => option,
        };
        match (option, value) {
            (Value::Number(option), Value::Number(value)) => option.as_f64() == value.as_f64(),
            _ => option == value,
        }
    })
}

/// The regex of a pattern, or why it isn't one. Then it's not used.
pub(crate) fn compiled(pattern: &Pattern) -> Result<fancy_regex::Regex, String> {
    let (Pattern::Regex(regex) | Pattern::WithMessage { regex, .. }) = pattern;
    fancy_regex::Regex::new(regex).map_err(|error| error.to_string())
}

/// What's wrong with a value that isn't a list or an object, by itself.
pub fn validate_value(field: &Field, value: &Value) -> Option<String> {
    if let Some(message) = wrong_kind(field, value) {
        return Some(message);
    }
    let options = &field.options;
    if let (Value::String(text), Some(pattern)) = (value, &field.pattern) {
        let (regex, message) = match pattern {
            Pattern::Regex(regex) => (regex.as_str(), None),
            Pattern::WithMessage { regex, message } => (
                regex.as_str(),
                message.as_deref().filter(|message| !message.is_empty()),
            ),
        };
        // An invalid regex in the config doesn't count against the user's
        // content.
        if let Ok(compiled) = compiled(pattern) {
            if compiled.is_match(text).is_ok_and(|matched| !matched) {
                return Some(
                    message.map_or_else(|| format!("Must match pattern {regex}"), str::to_string),
                );
            }
        }
    }
    // Zod enums enforce this at build time; the dropdown only constrains *new*
    // input, not existing data.
    if let ("select", Some(values)) = (field.kind.as_str(), &options.values) {
        if !is_choice(values, value) {
            return Some(format!(
                "{} must be one of the allowed options",
                field_label(field)
            ));
        }
    }
    if let Value::String(text) = value {
        // JavaScript lengths count UTF-16 code units.
        let length = text.encode_utf16().count() as f64;
        let plural = |limit: f64| if limit == 1.0 { "" } else { "s" };
        if let Some(min) = limit(&options.min_length).filter(|min| length < *min) {
            return Some(format!(
                "Must be at least {} character{}",
                number_text(min),
                plural(min)
            ));
        }
        if let Some(max) = limit(&options.max_length).filter(|max| length > *max) {
            return Some(format!(
                "Must be at most {} character{}",
                number_text(max),
                plural(max)
            ));
        }
    }
    let numeric = field.kind == "number" || options.types.is_some();
    if let Some(number) = value.as_f64().filter(|_| numeric) {
        let above = options.exclusive_min == Some(true);
        let below = options.exclusive_max == Some(true);
        let min = limit(&options.min).filter(|min| number < *min || (above && number == *min));
        let max = limit(&options.max).filter(|max| number > *max || (below && number == *max));
        if let Some(min) = min {
            let bound = if above { "more than" } else { "at least" };
            return Some(format!("Must be {bound} {}", number_text(min)));
        }
        if let Some(max) = max {
            let bound = if below { "less than" } else { "at most" };
            return Some(format!("Must be {bound} {}", number_text(max)));
        }
        if options.integer == Some(true) && number.fract() != 0.0 {
            return Some("Must be a whole number".to_string());
        }
    }
    None
}

fn required(field: &Field) -> String {
    format!("{} is required", field_label(field))
}

/// A gentler word about a value that's valid, but likely a mistake.
pub fn hint(field: &Field, value: Option<&Value>) -> Option<String> {
    let text = matches!(field.kind.as_str(), "string" | "text") && !field.is_list();
    let blank = text && field.required == Some(true) && value.is_some_and(is_blank);
    blank.then(|| format!("{} is empty", field_label(field)))
}

fn validate_object(field: &Field, record: &Map<String, Value>, key: &str, errors: &mut Errors) {
    for child in field.fields.iter().flatten() {
        if field_applies(child, record) {
            let child_key = format!("{key}.{}", child.name);
            validate_field(child, record.get(&child.name), &child_key, errors);
        }
    }
}

fn validate_one(field: &Field, value: Option<&Value>, key: &str, errors: &mut Errors) {
    let is_required = field.required == Some(true);
    let Some(value) = value.filter(|_| !is_missing(field, value)) else {
        if is_required {
            let found = errors.len();
            // What the object needs says more than that it isn't there.
            if field.kind == "object" {
                validate_object(field, &Map::new(), key, errors);
            }
            if errors.len() == found {
                errors.set(key, required(field));
            }
        }
        return;
    };
    // As for a value without a control: only the raw file can change it.
    if is_unlisted_block(field, value) {
        return;
    }
    if let (Value::Object(record), "object") = (value, field.kind.as_str()) {
        validate_object(field, record, key, errors);
    } else if let Some(message) = validate_value(field, value) {
        let empty = is_required && is_blank(value);
        errors.set(key, if empty { required(field) } else { message });
    }
}

fn validate_field(field: &Field, value: Option<&Value>, key: &str, errors: &mut Errors) {
    // Nobody could fix it in the form, so it never keeps a file from saving.
    if field.kind == UNSUPPORTED {
        return;
    }
    if !field.is_list() {
        validate_one(field, value, key, errors);
        return;
    }
    let Some(value) = value.filter(|value| !value.is_null()) else {
        if field.required == Some(true) {
            errors.set(key, required(field));
        }
        return;
    };
    let Some(items) = list_items(field, value) else {
        errors.set(key, "Must be a list".to_string());
        return;
    };
    if let Some(ListOption::Limits { min, max }) = &field.list {
        let count = items.len() as f64;
        let plural = |limit: f64| if limit == 1.0 { "" } else { "s" };
        if let Some(min) = min.filter(|min| count < *min) {
            errors.set(
                key,
                format!("Needs at least {} item{}", number_text(min), plural(min)),
            );
        } else if let Some(max) = max.filter(|max| count > *max) {
            errors.set(
                key,
                format!("Allows at most {} item{}", number_text(max), plural(max)),
            );
        }
    }
    for (index, item) in items.iter().enumerate() {
        // Whether an item may be `null` isn't part of the schema.
        if !item.is_null() {
            validate_one(field, Some(item), &format!("{key}.{index}"), errors);
        }
    }
}

/// Validates all frontmatter fields against `values` (plain `doc.toJS()`).
pub fn validate_form(fields: &[Field], values: &Map<String, Value>) -> Errors {
    let mut errors = Errors::default();
    for field in fields {
        if field.name == "body" || !field_applies(field, values) {
            continue;
        }
        validate_field(field, values.get(&field.name), &field.name, &mut errors);
    }
    errors
}
