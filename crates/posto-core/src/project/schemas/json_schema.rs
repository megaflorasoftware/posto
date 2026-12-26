//! Turns the JSON schema of a collection into form fields: one that Astro
//! generates, or that [`crate::zod`] reads from a config's source.
//!
//! Astro 5 writes them with zod-to-json-schema (draft 7, the root behind a
//! `$ref`), Astro 6 and 7 with zod's own `toJSONSchema` (draft 2020-12). Both
//! describe what a file may contain, before defaults and transforms.
//!
//! A value the form has no control for becomes an `unsupported` field, which
//! is shown but never written. References and images are only marked or plain
//! strings here: the schemas don't say more about them.

use crate::jsext::parse_json;
use crate::posto::annotations::field_default_annotation;
use crate::schema::validate::kinds_text;
use crate::types::{Field, FieldCondition, FieldOptions, ListOption, Pattern, Scalar, UNSUPPORTED};
use serde_json::{Map, Number, Value};

type JsonSchema = Map<String, Value>;

/// How many `$ref`s deep a field may be. Schemas that only refer to
/// themselves stop at the first repeat.
const MAX_REFS: usize = 8;

/// Zod 3's own check, which its generated schemas only name.
const EMAIL: &str = r"^(?!\.)(?!.*\.\.)([A-Za-z0-9_'+\-\.]*)[A-Za-z0-9_+-]@([A-Za-z0-9][A-Za-z0-9\-]*\.)+[A-Za-z]{2,}$";
/// What `new URL()` takes, apart from rare mistakes in a host name.
const URL: &str = r"^\s*(?:(?:[Hh][Tt][Tt][Pp][Ss]?|[Ww][Ss][Ss]?|[Ff][Tt][Pp]):[/\\]*[^\s/\\?#]+(?:[/\\?#].*)?|(?![Hh][Tt][Tt][Pp][Ss]?:|[Ww][Ss][Ss]?:|[Ff][Tt][Pp]:)[A-Za-z][A-Za-z0-9+.\-]*:.*)$";
const DATE: &str = r"^\d{4}-\d{2}-\d{2}$";
const DATE_TIME: &str =
    r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(?::\d{2}(?:\.\d+)?)?(?:Z|[+-]\d{2}:?\d{2})?$";

/// A schema with its references followed, and the references that took.
#[derive(Clone)]
struct Resolved {
    schema: JsonSchema,
    refs: Vec<String>,
}

/// A field, and whether `null` is a value it takes.
type Shape = (Field, bool);

struct Converter<'a> {
    root: &'a Value,
    /// Written by zod-to-json-schema, for Astro 5.
    draft7: bool,
}

fn field(name: &str, kind: &str) -> Field {
    Field {
        name: name.to_string(),
        kind: kind.to_string(),
        ..Field::default()
    }
}

fn text<'a>(schema: &'a JsonSchema, key: &str) -> Option<&'a str> {
    schema.get(key).and_then(Value::as_str)
}

fn has_type(schema: &JsonSchema, kinds: &[&str]) -> bool {
    text(schema, "type").is_some_and(|kind| kinds.contains(&kind))
}

fn number(schema: &JsonSchema, key: &str) -> Option<Number> {
    schema.get(key).and_then(Value::as_number).cloned()
}

fn requires(schema: &JsonSchema, name: &str) -> bool {
    schema
        .get("required")
        .and_then(Value::as_array)
        .is_some_and(|required| required.iter().any(|key| key == name))
}

fn properties(schema: &JsonSchema) -> Option<&JsonSchema> {
    schema
        .get("properties")
        .and_then(Value::as_object)
        .filter(|properties| properties.keys().any(|key| key != "$schema"))
}

/// The values a schema spells out, `null` among them.
fn literals(schema: &JsonSchema) -> Option<Vec<Value>> {
    let values = match (schema.get("const"), schema.get("enum")) {
        (Some(value), _) => vec![value.clone()],
        (None, Some(Value::Array(values))) => values.clone(),
        _ => return None,
    };
    values
        .iter()
        .all(|value| !value.is_array() && !value.is_object())
        .then_some(values)
}

fn takes_anything(schema: &JsonSchema) -> bool {
    const NOTES: [&str; 3] = ["$schema", "description", "default"];
    schema.keys().all(|key| NOTES.contains(&key.as_str()))
}

fn takes_nothing(schema: &Value) -> bool {
    schema
        .get("not")
        .and_then(Value::as_object)
        .is_some_and(takes_anything)
}

/// `z.date()`, which a string in the file doesn't satisfy.
fn is_date(schema: &JsonSchema, draft7: bool) -> bool {
    match text(schema, "format") {
        Some("date-time") => !draft7 && !schema.contains_key("pattern"),
        Some("unix-time") => true,
        _ => false,
    }
}

/// `reference()`: an ID (a number too, since Astro 7), or an object naming
/// the collection.
fn is_reference(branches: &[Resolved]) -> bool {
    let (mut id, mut object) = (false, false);
    for Resolved { schema, .. } in branches {
        if has_type(schema, &["object"]) && requires(schema, "collection") {
            object = true;
        } else if is_plain_string(schema) {
            id = true;
        } else if !has_type(schema, &["number"]) {
            return false;
        }
    }
    id && object
}

fn is_plain_string(schema: &JsonSchema) -> bool {
    has_type(schema, &["string"])
        && !["format", "pattern", "patterns", "enum", "const"]
            .iter()
            .any(|key| schema.contains_key(*key))
}

/// One schema for what both `left` and `right` describe; `None` when that's
/// more than one schema can say. Patterns that differ collect in `patterns`.
fn merge(left: &JsonSchema, right: &JsonSchema) -> Option<JsonSchema> {
    let mut merged = left.clone();
    for (key, value) in right {
        let Some(existing) = merged.get(key).cloned() else {
            merged.insert(key.clone(), value.clone());
            continue;
        };
        if existing == *value {
            continue;
        }
        let value = match key.as_str() {
            "properties" => {
                let mut properties = existing.as_object()?.clone();
                for (name, child) in value.as_object()? {
                    let child = match properties.get(name) {
                        Some(own) if own != child => serde_json::json!({ "allOf": [own, child] }),
                        _ => child.clone(),
                    };
                    properties.insert(name.clone(), child);
                }
                Value::Object(properties)
            }
            "required" => {
                let mut required = existing.as_array()?.clone();
                for name in value.as_array()? {
                    if !required.contains(name) {
                        required.push(name.clone());
                    }
                }
                Value::Array(required)
            }
            "pattern" => {
                let patterns = merged
                    .entry("patterns")
                    .or_insert_with(|| Value::Array(vec![]));
                patterns.as_array_mut()?.push(value.clone());
                continue;
            }
            "minimum" | "exclusiveMinimum" | "minLength" | "minItems"
                if value.as_f64()? > existing.as_f64()? =>
            {
                value.clone()
            }
            "maximum" | "exclusiveMaximum" | "maxLength" | "maxItems"
                if value.as_f64()? < existing.as_f64()? =>
            {
                value.clone()
            }
            "type" => match (existing.as_str()?, value.as_str()?) {
                ("number", "integer") | ("integer", "number") => "integer".into(),
                _ => return None,
            },
            "anyOf" | "oneOf" | "enum" | "const" | "items" | "prefixItems" | "format" => {
                return None
            }
            _ => continue,
        };
        merged.insert(key.clone(), value);
    }
    Some(merged)
}

/// The format of a string. Zod leaves it out for times without a zone, whose
/// pattern then starts like every other date's.
fn string_format(schema: &JsonSchema) -> Option<&str> {
    const ZOD_DATE: &str = r"^(?:(?:\d\d[2468][048]|\d\d[13579][26]|";
    text(schema, "format").or_else(|| {
        text(schema, "pattern")
            .filter(|pattern| pattern.starts_with(ZOD_DATE) && pattern.contains(")T(?:"))
            .map(|_| "date-time")
    })
}

fn default_message(format: Option<&str>) -> Option<&'static str> {
    match format? {
        "email" => Some("Must be an email address"),
        "uri" => Some("Must be a full URL, such as https://example.com"),
        "date" => Some("Must be a date like 2026-08-06"),
        "date-time" => Some("Must be a date and time like 2026-08-06T10:30:00Z"),
        _ => None,
    }
}

fn pattern(schema: &JsonSchema) -> Option<Pattern> {
    let format = string_format(schema);
    let own = text(schema, "pattern").or(match format {
        Some("email") => Some(EMAIL),
        Some("uri") => Some(URL),
        Some("date") => Some(DATE),
        Some("date-time") => Some(DATE_TIME),
        _ => None,
    })?;
    let others = schema.get("patterns").and_then(Value::as_array);
    let Some(others) = others else {
        return Some(match default_message(format) {
            Some(message) => Pattern::WithMessage {
                regex: own.to_string(),
                message: Some(message.to_string()),
            },
            None => Pattern::Regex(own.to_string()),
        });
    };
    let all: Vec<&str> = std::iter::once(own)
        .chain(others.iter().filter_map(Value::as_str))
        .collect();
    let regex = all
        .iter()
        .map(|pattern| format!(r"(?=[\s\S]*?(?:{pattern}))"))
        .collect::<String>();
    Some(Pattern::WithMessage {
        regex: format!("^{regex}"),
        message: Some(format!("Must match patterns {}", all.join(" and "))),
    })
}

fn string_field(name: &str, schema: &JsonSchema, draft7: bool) -> Field {
    if is_date(schema, draft7) {
        return field(name, "date");
    }
    // A date in a string schema (`z.string().date()`, `z.iso.datetime()`) has
    // to stay quoted, or YAML reads a timestamp the schema then rejects.
    let format = string_format(schema);
    let date = matches!(format, Some("date" | "date-time"));
    Field {
        pattern: pattern(schema),
        options: FieldOptions {
            quoted: date.then_some(true),
            time: (format == Some("date-time")).then_some(true),
            min_length: number(schema, "minLength"),
            max_length: number(schema, "maxLength"),
            ..FieldOptions::default()
        },
        ..field(name, if date { "date" } else { "string" })
    }
}

/// An end of a number's range, and whether that end itself is excluded. Zod
/// gives every integer the range a JavaScript number is exact in, which says
/// nothing about the field.
fn bound(schema: &JsonSchema, inclusive: &str, exclusive: &str) -> (Option<Number>, Option<bool>) {
    const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
    let own = number(schema, inclusive).filter(|limit| {
        limit
            .as_f64()
            .is_some_and(|limit| limit.abs() < MAX_SAFE_INTEGER)
    });
    let excluded = number(schema, exclusive);
    let tighter = match (&own, &excluded) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(own), Some(excluded)) => {
            let (own, excluded) = (own.as_f64(), excluded.as_f64());
            if inclusive == "minimum" {
                excluded >= own
            } else {
                excluded <= own
            }
        }
    };
    if tighter {
        (excluded, Some(true))
    } else {
        (own, None)
    }
}

fn number_field(name: &str, schema: &JsonSchema) -> Field {
    let (min, exclusive_min) = bound(schema, "minimum", "exclusiveMinimum");
    let (max, exclusive_max) = bound(schema, "maximum", "exclusiveMaximum");
    Field {
        options: FieldOptions {
            min,
            max,
            exclusive_min,
            exclusive_max,
            integer: has_type(schema, &["integer"]).then_some(true),
            ..FieldOptions::default()
        },
        ..field(name, "number")
    }
}

fn select(name: &str, values: Vec<Value>) -> Shape {
    let nullable = values.iter().any(Value::is_null);
    let mut options: Vec<Value> = Vec::new();
    for value in values {
        if !value.is_null() && !options.contains(&value) {
            options.push(value);
        }
    }
    if options.is_empty() {
        return (field(name, UNSUPPORTED), nullable);
    }
    let options = FieldOptions {
        values: Some(options),
        ..FieldOptions::default()
    };
    (
        Field {
            options,
            ..field(name, "select")
        },
        nullable,
    )
}

/// The kinds of a union's branches that aren't text. One that's spelled out
/// isn't any value of its kind.
fn other_kinds(branches: &[Resolved]) -> Vec<Scalar> {
    let has = |kinds: &[&str]| {
        let mut branches = branches.iter().map(|branch| &branch.schema);
        branches.any(|schema| {
            has_type(schema, kinds) && literals(schema).is_none() && !schema.contains_key("format")
        })
    };
    let number = has(&["number", "integer"]).then_some(Scalar::Number);
    let boolean = has(&["boolean"]).then_some(Scalar::Boolean);
    number.into_iter().chain(boolean).collect()
}

/// A union that takes any text, and maybe other values.
fn text_or_other(name: &str, branches: &[Resolved]) -> Field {
    let others = other_kinds(branches);
    let types =
        (!others.is_empty()).then(|| std::iter::once(Scalar::String).chain(others).collect());
    Field {
        options: FieldOptions {
            types,
            ..FieldOptions::default()
        },
        ..field(name, "string")
    }
}

/// Text as a pattern for exactly that, also in JavaScript.
fn escape(text: &str) -> String {
    let special = |c: char| r".*+?^${}()|[]\/".contains(c);
    let escaped = text
        .chars()
        .flat_map(|c| special(c).then_some('\\').into_iter().chain([c]));
    escaped.collect()
}

fn object(name: &str, fields: Vec<Field>) -> Field {
    Field {
        fields: Some(fields),
        ..field(name, "object")
    }
}

impl Converter<'_> {
    /// Follows `$ref` and joins `allOf`. `None` when the schema refers to
    /// itself, or its parts can't be joined.
    fn resolve(&self, schema: &JsonSchema, refs: &[String]) -> Option<Resolved> {
        let mut schema = schema.clone();
        let mut refs = refs.to_vec();
        while let Some(reference) = schema.shift_remove("$ref") {
            let reference = reference.as_str()?.to_string();
            if refs.contains(&reference) || refs.len() == MAX_REFS {
                return None;
            }
            let target = self.root.pointer(reference.strip_prefix('#')?)?;
            // What stands beside a `$ref`, such as a default, is the field's.
            let mut resolved = target.as_object()?.clone();
            resolved.extend(schema);
            schema = resolved;
            refs.push(reference);
        }
        if let Some(Value::Array(parts)) = schema.shift_remove("allOf") {
            for part in parts {
                let part = self.resolve(part.as_object()?, &refs)?;
                schema = merge(&schema, &part.schema)?;
                refs = part.refs;
            }
        }
        Some(Resolved { schema, refs })
    }

    /// The schemas a union chooses between, unions inside it included. `None`
    /// when it isn't a union; a branch that can't be read is an empty schema,
    /// which nothing below has a control for.
    fn branches(&self, resolved: &Resolved) -> Option<Vec<Resolved>> {
        let Resolved { schema, refs } = resolved;
        if let Some(Value::Array(kinds)) = schema.get("type") {
            if !schema.contains_key("enum") {
                let with_type = |kind: &Value| {
                    let mut schema = schema.clone();
                    schema.insert("type".into(), kind.clone());
                    let refs = refs.clone();
                    Resolved { schema, refs }
                };
                return Some(kinds.iter().map(with_type).collect());
            }
        }
        let key = ["anyOf", "oneOf"]
            .into_iter()
            .find(|key| schema.contains_key(*key))?;
        // An intersection with a union leaves the shared part beside it.
        let mut shared = schema.clone();
        for key in [
            key,
            "$schema",
            "$defs",
            "definitions",
            "default",
            "description",
        ] {
            shared.shift_remove(key);
        }
        let mut branches = Vec::new();
        let given = schema.get(key)?.as_array()?;
        // Astro 5 has one that nothing fits for `undefined`, which a file can't
        // have: `.optional().nullable()`.
        for branch in given.iter().filter(|branch| !takes_nothing(branch)) {
            let resolved = branch
                .as_object()
                .and_then(|branch| self.resolve(branch, refs))
                .and_then(|branch| {
                    let schema = merge(&shared, &branch.schema)?;
                    Some(Resolved { schema, ..branch })
                })
                .unwrap_or_else(|| Resolved {
                    schema: JsonSchema::new(),
                    refs: refs.clone(),
                });
            match self.branches(&resolved) {
                Some(nested) => branches.extend(nested),
                None => branches.push(resolved),
            }
        }
        Some(branches)
    }

    fn convert(&self, name: &str, schema: &Value, required: bool, refs: &[String]) -> Field {
        let resolved = schema
            .as_object()
            .and_then(|schema| self.resolve(schema, refs));
        let Some(resolved) = resolved else {
            return Field {
                required: required.then_some(true),
                ..field(name, UNSUPPORTED)
            };
        };
        let (mut field, nullable) = self.shape(name, &resolved);
        field.required = (required && !nullable).then_some(true);
        field.options.empty_as_null = (required && nullable).then_some(true);
        field.options.default_from = field_default_annotation(resolved.schema.get("description"));
        // Astro computed the default when it wrote the schema, so one like
        // `new Date()` is only right for that moment.
        let fixed = field.kind != "date" && field.kind != UNSUPPORTED;
        field.options.build_default = resolved
            .schema
            .get("default")
            .filter(|default| fixed && !default.is_null())
            .cloned();
        field
    }

    fn shape(&self, name: &str, resolved: &Resolved) -> Shape {
        let Resolved { schema, refs } = resolved;
        if let Some(values) = literals(schema) {
            return select(name, values);
        }
        if let Some(branches) = self.branches(resolved) {
            return self.union(name, branches);
        }
        let shape = match text(schema, "type") {
            Some("string") => string_field(name, schema, self.draft7),
            Some("number" | "integer") => number_field(name, schema),
            Some("boolean") => field(name, "boolean"),
            Some("array") => self.list(name, schema, refs),
            // Without properties it's a record, whose keys are up to the file.
            Some("object") => match properties(schema) {
                Some(_) => object(name, self.fields(schema, refs)),
                None => field(name, UNSUPPORTED),
            },
            // `z.any()`. Zod 4 wants the key to be there, whatever it holds.
            None if takes_anything(schema) => return (field(name, UNSUPPORTED), true),
            _ => field(name, UNSUPPORTED),
        };
        (shape, false)
    }

    fn fields(&self, schema: &JsonSchema, refs: &[String]) -> Vec<Field> {
        properties(schema)
            .into_iter()
            .flatten()
            .filter(|(key, _)| *key != "$schema")
            .map(|(key, child)| self.convert(key, child, requires(schema, key), refs))
            .collect()
    }

    fn list(&self, name: &str, schema: &JsonSchema, refs: &[String]) -> Field {
        // Tuples have a schema per item, in `prefixItems` or an array.
        let items = schema
            .get("items")
            .filter(|items| items.is_object() && !schema.contains_key("prefixItems"));
        let Some(items) = items else {
            return field(name, UNSUPPORTED);
        };
        let item = self.convert(name, items, false, refs);
        if item.is_list() || item.kind == UNSUPPORTED {
            return field(name, UNSUPPORTED);
        }
        let limit = |key: &str| schema.get(key).and_then(Value::as_f64);
        let list = match (limit("minItems"), limit("maxItems")) {
            (None, None) => ListOption::Enabled(true),
            (min, max) => ListOption::Limits { min, max },
        };
        Field {
            list: Some(list),
            ..item
        }
    }

    fn union(&self, name: &str, branches: Vec<Resolved>) -> Shape {
        let total = branches.len();
        let branches: Vec<Resolved> = branches
            .into_iter()
            .filter(|branch| !has_type(&branch.schema, &["null"]))
            .collect();
        let nullable = branches.len() < total;
        if let [only] = branches.as_slice() {
            let (field, null) = self.shape(name, only);
            return (field, nullable || null);
        }
        let all = |test: &dyn Fn(&JsonSchema) -> bool| {
            !branches.is_empty() && branches.iter().all(|branch| test(&branch.schema))
        };
        // Astro 5 describes `z.date()` as each way to write one.
        let date = |schema: &JsonSchema| {
            matches!(
                text(schema, "format"),
                Some("date" | "date-time" | "unix-time")
            ) && !schema.contains_key("pattern")
        };
        if all(&date) {
            return (field(name, "date"), nullable);
        }
        if is_reference(&branches) {
            return (field(name, "reference"), nullable);
        }
        if all(&|schema| has_type(schema, &["boolean"]) && !schema.contains_key("const")) {
            return (field(name, "boolean"), nullable);
        }
        let choices: Option<Vec<Vec<Value>>> = branches
            .iter()
            .map(|branch| match literals(&branch.schema) {
                None if has_type(&branch.schema, &["boolean"]) => {
                    Some(vec![Value::Bool(true), Value::Bool(false)])
                }
                values => values,
            })
            .collect();
        if let Some(choices) = choices.filter(|choices| !choices.is_empty()) {
            let (field, null) = select(name, choices.concat());
            return (field, nullable || null);
        }
        if all(&|schema| has_type(schema, &["number", "integer"]) && literals(schema).is_none()) {
            return (field(name, "number"), nullable);
        }
        // Text the union takes as it is, whatever its other branches are.
        let scalar =
            |schema: &JsonSchema| has_type(schema, &["string", "number", "integer", "boolean"]);
        let any_text = branches
            .iter()
            .any(|branch| is_plain_string(&branch.schema));
        let only_text =
            all(&|schema| has_type(schema, &["string"]) && !is_date(schema, self.draft7));
        if all(&scalar) && (any_text || only_text) {
            return (text_or_other(name, &branches), nullable);
        }
        if let Some(field) = self.limited_scalars(name, &branches) {
            return (field, nullable);
        }
        if all(&|schema| has_type(schema, &["object"]) && properties(schema).is_some()) {
            return (object(name, self.union_fields(&branches)), nullable);
        }
        (field(name, UNSUPPORTED), nullable)
    }

    /// A union of numbers, booleans and text that has to be something, such as
    /// `z.number().or(z.literal('auto'))`. Dates aren't text that a control for
    /// all of these could tell from other text.
    fn limited_scalars(&self, name: &str, branches: &[Resolved]) -> Option<Field> {
        let schemas = || branches.iter().map(|branch| &branch.schema);
        let is_text = |schema: &&JsonSchema| has_type(schema, &["string"]);
        let fixed = |schema: &JsonSchema| literals(schema).is_some();
        let kinds = other_kinds(branches);
        // A number that's spelled out would need another control.
        let known = schemas().all(|schema| match text(schema, "type") {
            Some("string") => true,
            Some("number" | "integer" | "boolean") => !fixed(schema),
            _ => false,
        });
        if !known || kinds.is_empty() {
            return None;
        }
        let words: Vec<String> = schemas()
            .filter(is_text)
            .filter_map(literals)
            .flatten()
            .filter_map(|word| word.as_str().map(str::to_string))
            .collect();
        let texts: Vec<Field> = schemas()
            .filter(is_text)
            .filter(|schema| !fixed(schema))
            .map(|schema| string_field(name, schema, self.draft7))
            .collect();
        let mut found = match (texts.as_slice(), words.as_slice()) {
            ([], []) => field(name, "string"),
            ([], words) => {
                let choices: Vec<_> = words.iter().map(|word| escape(word)).collect();
                let message = format!("Must be {} or {}", kinds_text(&kinds), words.join(" or "));
                Field {
                    pattern: Some(Pattern::WithMessage {
                        regex: format!("^(?:{})$", choices.join("|")),
                        message: Some(message),
                    }),
                    ..field(name, "string")
                }
            }
            ([only], []) => only.clone(),
            // Several rules for text are more than one field can have.
            _ => field(name, "string"),
        };
        if found.kind != "string" || texts.iter().any(|text| text.kind != "string") {
            return None;
        }
        let has_text = !texts.is_empty() || !words.is_empty();
        let text = has_text.then_some(Scalar::String);
        found.options.types = Some(text.into_iter().chain(kinds).collect());
        let mut numbers = schemas().filter(|schema| has_type(schema, &["number", "integer"]));
        if let (Some(only), None) = (numbers.next(), numbers.next()) {
            let limits = number_field(name, only).options;
            found.options = FieldOptions {
                min: limits.min,
                max: limits.max,
                exclusive_min: limits.exclusive_min,
                exclusive_max: limits.exclusive_max,
                integer: limits.integer,
                ..found.options
            };
        }
        Some(found)
    }

    /// The property that says which branch a value is: spelled out in every
    /// branch, and never the same in two.
    fn discriminator(&self, branches: &[Resolved]) -> Option<(String, Vec<Vec<Value>>)> {
        let choices = |name: &str| -> Option<Vec<Vec<Value>>> {
            let mut seen: Vec<Value> = Vec::new();
            branches
                .iter()
                .map(|branch| {
                    let schema = properties(&branch.schema)?.get(name)?.as_object()?;
                    let values = literals(&self.resolve(schema, &branch.refs)?.schema)?;
                    if values.iter().any(|value| seen.contains(value)) {
                        return None;
                    }
                    seen.extend(values.iter().cloned());
                    Some(values)
                })
                .collect()
        };
        properties(&branches.first()?.schema)?
            .keys()
            .find_map(|name| Some((name.clone(), choices(name)?)))
    }

    /// One list of fields for a union of objects. When a property tells the
    /// branches apart, it's a select, and the fields of some branches only
    /// say which. Otherwise, a field that isn't in every branch is optional.
    fn union_fields(&self, branches: &[Resolved]) -> Vec<Field> {
        let discriminator = self.discriminator(branches);
        let converted: Vec<Vec<Field>> = branches
            .iter()
            .map(|branch| self.fields(&branch.schema, &branch.refs))
            .collect();
        let mut names: Vec<&str> = Vec::new();
        for field in converted.iter().flatten() {
            if !names.contains(&field.name.as_str()) {
                names.push(&field.name);
            }
        }
        let mut fields = Vec::new();
        for name in names {
            // The different versions of the field, and the branches of each.
            let mut versions: Vec<(Field, Vec<usize>)> = Vec::new();
            for (index, branch) in converted.iter().enumerate() {
                let Some(found) = branch.iter().find(|field| field.name == name) else {
                    continue;
                };
                match versions.iter_mut().find(|(version, _)| version == found) {
                    Some((_, indexes)) => indexes.push(index),
                    None => versions.push((found.clone(), vec![index])),
                }
            }
            match &discriminator {
                Some((key, choices)) if key == name => {
                    let (mut choice, _) = select(name, choices.concat());
                    choice.required = versions
                        .iter()
                        .all(|(version, _)| version.required == Some(true))
                        .then_some(true);
                    fields.push(choice);
                }
                Some((key, choices)) => {
                    for (mut version, indexes) in versions {
                        if indexes.len() < branches.len() {
                            version.options.when = Some(FieldCondition {
                                field: key.clone(),
                                values: indexes
                                    .iter()
                                    .flat_map(|index| choices[*index].clone())
                                    .collect(),
                            });
                        }
                        fields.push(version);
                    }
                }
                None => {
                    let everywhere = versions
                        .iter()
                        .map(|(_, indexes)| indexes.len())
                        .sum::<usize>()
                        == branches.len();
                    let everywhere = everywhere
                        && versions
                            .iter()
                            .all(|(version, _)| version.required == Some(true));
                    let optional = |version: &Field| {
                        let mut version = version.clone();
                        version.required = everywhere.then_some(true);
                        version.options.empty_as_null = None;
                        version
                    };
                    let first = optional(&versions[0].0);
                    let same = versions
                        .iter()
                        .all(|(version, _)| optional(version) == first);
                    fields.push(if same {
                        first
                    } else {
                        field(name, UNSUPPORTED)
                    });
                }
            }
        }
        fields
    }
}

/// The form's fields for a generated schema. `None` when an entry isn't an
/// object with known properties.
///
/// For a `file()` collection (`items`), Astro describes the whole file since
/// 5.14: an object or, since 6, also a list, of entries. Older versions
/// describe one entry.
pub fn schema_fields(source: &str, items: bool) -> Option<Vec<Field>> {
    entry_fields(&parse_json(source).ok()?, items)
}

/// The same for a schema that's parsed already.
pub fn entry_fields(root: &Value, items: bool) -> Option<Vec<Field>> {
    let converter = Converter {
        root,
        draft7: root
            .get("$schema")
            .and_then(Value::as_str)
            .is_some_and(|dialect| dialect.contains("draft-07")),
    };
    let mut resolved = converter.resolve(root.as_object()?, &[])?;
    if items {
        let document = converter
            .branches(&resolved)
            .into_iter()
            .flatten()
            .chain([resolved.clone()])
            .find(|branch| {
                properties(&branch.schema).is_none()
                    && branch
                        .schema
                        .get("additionalProperties")
                        .is_some_and(Value::is_object)
            });
        if let Some(Resolved { schema, refs }) = document {
            let item = schema.get("additionalProperties")?.as_object()?;
            resolved = converter.resolve(item, &refs)?;
        }
    }
    let (entry, _) = converter.shape("", &resolved);
    match entry.kind.as_str() {
        "object" => entry.fields,
        // `z.object({})`
        _ if has_type(&resolved.schema, &["object"])
            && !resolved
                .schema
                .get("additionalProperties")
                .is_some_and(Value::is_object) =>
        {
            Some(Vec::new())
        }
        _ => None,
    }
}
