//! Validates plain frontmatter values (`doc.toJS()` output) against the schema.
//! Keys are dotted paths ("author.email", "images.1.alt") so the form can show
//! errors next to the offending control.

use super::field_applies;
use crate::jsext::{js_string, js_trim};
use crate::types::{Field, Label, ListOption, Pattern, UNSUPPORTED};
use serde_json::{Map, Number, Value};

/// Errors by dotted path, in the order they were found. A JavaScript `Map`
/// in the TypeScript; setting a key again keeps its position.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Errors(Vec<(String, String)>);

impl Errors {
    fn set(&mut self, key: &str, message: String) {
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

fn is_empty(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::String(text)) => js_trim(text).is_empty(),
        Some(Value::Array(items)) => items.is_empty(),
        _ => false,
    }
}

fn field_label(field: &Field) -> &str {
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

fn validate_scalar(field: &Field, value: Option<&Value>, key: &str, errors: &mut Errors) {
    if is_empty(value) {
        if field.required == Some(true) {
            errors.set(key, format!("{} is required", field_label(field)));
        }
        return;
    }
    let Some(value) = value else { return };
    if let (Value::String(text), Some(pattern)) = (value, &field.pattern) {
        let (regex, message) = match pattern {
            Pattern::Regex(regex) => (regex.as_str(), None),
            Pattern::WithMessage { regex, message } => (
                regex.as_str(),
                message.as_deref().filter(|message| !message.is_empty()),
            ),
        };
        // An invalid regex in the config doesn't block the user's content.
        if let Ok(compiled) = fancy_regex::Regex::new(regex) {
            if compiled.is_match(text).is_ok_and(|matched| !matched) {
                let message =
                    message.map_or_else(|| format!("Must match pattern {regex}"), str::to_string);
                errors.set(key, message);
                return;
            }
        }
    }
    let options = &field.options;
    // A select's value must be one of its options (zod enums enforce this at
    // build time; the dropdown only constrains *new* input, not existing data).
    if field.kind == "select" {
        if let Some(values) = &options.values {
            let allowed: Vec<String> = values
                .iter()
                .map(|option| match option {
                    Value::Object(record) => {
                        let chosen = match record.get("value") {
                            None | Some(Value::Null) => record.get("name"),
                            chosen => chosen,
                        };
                        match chosen {
                            Some(Value::String(text)) => text.clone(),
                            Some(scalar @ (Value::Number(_) | Value::Bool(_))) => js_string(scalar),
                            _ => String::new(),
                        }
                    }
                    option => js_string(option),
                })
                .collect();
            if !allowed.contains(&js_string(value)) {
                errors.set(
                    key,
                    format!("{} must be one of the allowed options", field_label(field)),
                );
                return;
            }
        }
    }
    if let Value::String(text) = value {
        // JavaScript lengths count UTF-16 code units.
        let length = text.encode_utf16().count() as f64;
        if let Some(min) = limit(&options.min_length).filter(|min| length < *min) {
            errors.set(
                key,
                format!("Must be at least {} characters", number_text(min)),
            );
        } else if let Some(max) = limit(&options.max_length).filter(|max| length > *max) {
            errors.set(
                key,
                format!("Must be at most {} characters", number_text(max)),
            );
        }
    }
    if let (true, Some(number)) = (field.kind == "number", value.as_f64()) {
        let above = options.exclusive_min == Some(true);
        let below = options.exclusive_max == Some(true);
        let min = limit(&options.min).filter(|min| number < *min || (above && number == *min));
        let max = limit(&options.max).filter(|max| number > *max || (below && number == *max));
        if let Some(min) = min {
            let bound = if above { "more than" } else { "at least" };
            errors.set(key, format!("Must be {bound} {}", number_text(min)));
        } else if let Some(max) = max {
            let bound = if below { "less than" } else { "at most" };
            errors.set(key, format!("Must be {bound} {}", number_text(max)));
        } else if options.integer == Some(true) && number.fract() != 0.0 {
            errors.set(key, "Must be a whole number".to_string());
        }
    }
}

fn validate_one(field: &Field, value: Option<&Value>, key: &str, errors: &mut Errors) {
    if field.kind == "object" {
        if is_empty(value) {
            if field.required == Some(true) {
                errors.set(key, format!("{} is required", field_label(field)));
            }
            return;
        }
        let empty = Map::new();
        let record = value.and_then(Value::as_object).unwrap_or(&empty);
        for child in field.fields.iter().flatten() {
            if !field_applies(child, record) {
                continue;
            }
            let child_value = record.get(&child.name);
            validate_field(child, child_value, &format!("{key}.{}", child.name), errors);
        }
        return;
    }
    validate_scalar(field, value, key, errors);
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
    let items: Vec<Option<&Value>> = match value {
        Some(Value::Array(items)) => items.iter().map(Some).collect(),
        value if is_empty(value) => Vec::new(),
        value => vec![value],
    };
    if items.is_empty() {
        if field.required == Some(true) {
            errors.set(key, format!("{} is required", field_label(field)));
        }
        return;
    }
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
    for (index, item) in items.into_iter().enumerate() {
        validate_one(field, item, &format!("{key}.{index}"), errors);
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
