//! What's wrong with a `.posto/` file. Parsing drops what it can't use, so a
//! typo never takes a site down; this says what was dropped, and why.
//!
//! Shapes are checked against the JSON Schemas that Posto publishes for
//! editors, so those can't promise what the parser doesn't take.

use super::config::{newer_version, posto_collection_path, POSTO_CONFIG_VERSION, POSTO_INDEX_PATH};
use super::definition::{
    block_key, data_format, field_option_applies, is_index_name, is_negated, media_folder,
    site_path, takes_children, BLOCK, PLACES,
};
use super::site::check_site;
use crate::jsext::{parse_json, parse_json_whole};
use crate::media::sources::parse_cdn_sources;
use crate::schema::matching::is_content_extension;
use crate::schema::route::mistake_in;
use crate::schema::validate::compiled;
use crate::types::{Diagnostic, Pattern};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::sync::LazyLock;

/// JSON Schema of `.posto/index.json`.
pub const INDEX_SCHEMA: &str = include_str!("../../schemas/posto-index.schema.json");
/// JSON Schema of `.posto/collections/<name>.json`.
pub const COLLECTION_SCHEMA: &str = include_str!("../../schemas/posto-collection.schema.json");

/// Code of the diagnostic for a file this Posto is too old for.
pub const NEWER_VERSION: &str = "newer-version";

/// Problems found in one file.
pub(super) struct Report {
    file: String,
    collection: Option<String>,
    pub(super) found: Vec<Diagnostic>,
}

impl Report {
    pub(super) fn index() -> Self {
        Self {
            file: POSTO_INDEX_PATH.to_string(),
            collection: None,
            found: Vec::new(),
        }
    }

    pub(super) fn collection(name: &str) -> Self {
        Self {
            file: posto_collection_path(name),
            collection: Some(name.to_string()),
            found: Vec::new(),
        }
    }

    /// Notes a problem with the value at `key`, which `text` finishes the
    /// sentence about.
    pub(super) fn add(&mut self, code: &str, key: &str, text: impl AsRef<str>) {
        let subject = if key.is_empty() { "the file" } else { key };
        let problem = Diagnostic {
            feature: "posto-config".into(),
            collection: self.collection.clone(),
            code: code.into(),
            message: format!("{}: {subject} {}", self.file, text.as_ref()),
        };
        // A field's label and its template can be wrong for one reason.
        if !self.found.contains(&problem) {
            self.found.push(problem);
        }
    }
}

pub(super) fn child(key: &str, name: &str) -> String {
    match key {
        "" => name.to_string(),
        key => format!("{key}.{name}"),
    }
}

/// Problems in `.posto/index.json`.
pub fn check_posto_index(source: &str) -> Vec<Diagnostic> {
    static SCHEMA: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(INDEX_SCHEMA).unwrap());
    let mut report = Report::index();
    let Some(doc) = checked(source, &SCHEMA, &mut report) else {
        return report.found;
    };
    check_site(&doc, &mut report);
    let media = |name: &str| {
        let items = doc.get("media").and_then(|media| media.get(name));
        items.and_then(Value::as_array).into_iter().flatten()
    };
    let mut names = Vec::new();
    for (index, folder) in media("folders").enumerate() {
        let key = format!("media.folders[{index}]");
        check_name(folder, &key, &mut names, &mut report);
        let input = folder.get("input").and_then(Value::as_str);
        if input.is_some_and(|input| site_path(input).is_none()) {
            report.add(
                "bad-path",
                &child(&key, "input"),
                "must be a folder in the site",
            );
        } else if input.is_some() && media_folder(folder).is_none() {
            report.add(
                "missing-key",
                &key,
                "needs \"output\", unless it's \"relative\"",
            );
        }
    }
    names.clear();
    for (index, source) in media("sources").enumerate() {
        let key = format!("media.sources[{index}]");
        check_name(source, &key, &mut names, &mut report);
        let valid = parse_cdn_sources(Some(&Value::Array(vec![source.clone()]))).is_some();
        let reported = report
            .found
            .iter()
            .any(|diagnostic| diagnostic.message.contains(&key));
        if !valid && !reported {
            report.add(
                "bad-media-source",
                &key,
                "isn't used: its name takes letters, digits, - and _, its prefix is a folder, \
                 its publicUrl is a plain https address, and an S3 source needs such an endpoint",
            );
        }
    }
    report.found
}

fn check_name<'a>(item: &'a Value, key: &str, names: &mut Vec<&'a str>, report: &mut Report) {
    let Some(name) = item.get("name").and_then(Value::as_str) else {
        return;
    };
    if names.contains(&name) {
        let text = format!("is \"{name}\" again, so it isn't used");
        report.add("repeated-name", &child(key, "name"), text);
    }
    names.push(name);
}

/// Problems in `.posto/collections/<name>.json`, apart from those that depend
/// on the rest of the site.
pub fn check_posto_collection(name: &str, source: &str) -> Vec<Diagnostic> {
    static SCHEMA: LazyLock<Value> =
        LazyLock::new(|| serde_json::from_str(COLLECTION_SCHEMA).unwrap());
    let mut report = Report::collection(name);
    let Some(doc) = checked(source, &SCHEMA, &mut report) else {
        return report.found;
    };
    check_place(&doc, &mut report);
    let route = doc.get("route").and_then(Value::as_str);
    if let Some(reason) = route.and_then(mistake_in) {
        report.add("bad-route", "route", reason);
    }
    if let Some(fields) = doc.get("fields").and_then(Value::as_object) {
        check_fields(fields, "fields", false, &mut report);
    }
    report.found
}

fn check_place(doc: &Map<String, Value>, report: &mut Report) {
    let text = |key: &str| doc.get(key).and_then(Value::as_str);
    let places: Vec<&str> = PLACES
        .into_iter()
        .filter(|key| doc.contains_key(*key))
        .collect();
    if let [used, unused @ ..] = places.as_slice() {
        for key in unused {
            let reason = format!("isn't used beside {used}: a collection is in one place");
            report.add("unused-key", key, reason);
        }
        for key in ["include", "exclude", "layout", "indexName"] {
            if *used != "path" && doc.contains_key(key) {
                let reason = format!("isn't used: {used} is a single file");
                report.add("unused-key", key, reason);
            }
        }
    }
    for key in places {
        let Some(value) = text(key) else { continue };
        let extension = value
            .rsplit_once('.')
            .map_or("", |(_, extension)| extension);
        if site_path(value).is_none_or(|path| path.is_empty() && key != "path") {
            report.add("bad-path", key, "must be a path in the site");
        } else if key == "dataFile" && data_format(value).is_none() {
            report.add("bad-path", key, "must be a JSON, YAML or TOML file");
        } else if key == "file" && data_format(value).is_none() && !is_content_extension(extension)
        {
            report.add(
                "bad-path",
                key,
                "must be a Markdown, JSON, YAML or TOML file",
            );
        }
    }
    if text("indexName").is_some_and(|name| !is_index_name(name)) {
        let reason = "must be a file's name without its extension, such as +page";
        report.add("bad-name", "indexName", reason);
    }
    for key in ["include", "exclude"] {
        let globs = doc.get(key).and_then(Value::as_array);
        for (index, glob) in globs.into_iter().flatten().enumerate() {
            let Some(glob) = glob.as_str() else { continue };
            let key = format!("{key}[{index}]");
            let literal = glob
                .rsplit_once('.')
                .map(|(_, extension)| extension)
                .filter(|extension| extension.chars().all(|c| c.is_ascii_alphanumeric()));
            if glob.starts_with('/') || glob.split('/').any(|segment| segment == "..") {
                report.add("bad-glob", &key, "must be relative to path, and in it");
            } else if is_negated(glob) {
                report.add("bad-glob", &key, "can't start with !. Use \"exclude\"");
            } else if !crate::js::glob_compiles(glob) {
                report.add("bad-glob", &key, "isn't a valid glob");
            } else if key.starts_with("include")
                && literal.is_some_and(|extension| !is_content_extension(extension))
            {
                let reason = "matches nothing: an entry is a Markdown or other text file. \
                              For a file that holds many, use \"dataFile\"";
                report.add("bad-glob", &key, reason);
            }
        }
    }
}

/// `in_block` is for fields of a block, however deep.
fn check_fields(fields: &Map<String, Value>, key: &str, in_block: bool, report: &mut Report) {
    for (name, field) in fields {
        let key = child(key, name);
        let Some(field) = field.as_object() else {
            continue;
        };
        let kind = field.get("type").and_then(Value::as_str);
        if key == "fields.body" && kind.is_some() {
            let reason = "isn't used: the body is what follows the frontmatter";
            report.add("reserved-field", &key, reason);
        }
        if key == "fields.filename" && kind.is_some() {
            let reason = "only takes a template: it's the entry's filename";
            report.add("reserved-field", &key, reason);
        }
        let options = field.get("options").and_then(Value::as_object);
        if let Some(kind) = kind {
            let has = |option: &str| options.is_some_and(|options| options.contains_key(option));
            if kind == "select" && !has("values") {
                report.add("missing-key", &key, "needs options.values to choose from");
            }
            if kind == "reference" && !has("collection") {
                report.add("missing-key", &key, "needs options.collection to pick from");
            }
            if takes_children(kind) != field.contains_key("fields") {
                let reason = match takes_children(kind) {
                    true => "needs fields of its own, being an object",
                    false if kind == BLOCK => "has fields, which each of its blocks has instead",
                    false => "has fields, which only an object can",
                };
                report.add("bad-fields", &key, reason);
            }
            for option in options.into_iter().flat_map(Map::keys) {
                // Unknown ones were reported already.
                if field_option_applies(kind, option) == Some(false) {
                    let reason = format!("has no effect on a {kind} field");
                    report.add("unused-key", &format!("{key}.options.{option}"), reason);
                }
            }
        }
        let pattern = field.get("pattern");
        if let Some(pattern) = pattern.and_then(|pattern| Pattern::deserialize(pattern).ok()) {
            if let Err(error) = compiled(&pattern) {
                let key = match pattern {
                    Pattern::Regex(_) => child(&key, "pattern"),
                    Pattern::WithMessage { .. } => child(&key, "pattern.regex"),
                };
                let reason = format!("isn't used, as it isn't a valid regular expression: {error}");
                report.add("bad-pattern", &key, reason);
            }
        }
        check_blocks(field, kind, &key, report);
        for setting in ["template", "editBehavior", "rows"] {
            if in_block && field.contains_key(setting) {
                let reason = "isn't used: fields of blocks have no templates or rows";
                report.add("unused-key", &child(&key, setting), reason);
            }
        }
        if let Some(children) = field.get("fields").and_then(Value::as_object) {
            check_fields(children, &key, in_block, report);
        }
    }
}

/// The kinds of blocks a field takes, and what's in each.
fn check_blocks(field: &Map<String, Value>, kind: Option<&str>, key: &str, report: &mut Report) {
    if kind != Some(BLOCK) {
        for setting in ["blocks", "blockKey"] {
            if field.contains_key(setting) {
                let reason = "isn't used: it's for a \"type\" of \"block\"";
                report.add("unused-key", &child(key, setting), reason);
            }
        }
        return;
    }
    let blocks = field.get("blocks").and_then(Value::as_object);
    if field.get("blocks").is_none() || blocks.is_some_and(Map::is_empty) {
        report.add("missing-key", key, "needs \"blocks\" to choose from");
    }
    if field.get("blockKey").and_then(Value::as_str) == Some("") {
        report.add("bad-value", &child(key, "blockKey"), "is empty");
    }
    let own_key = block_key(field);
    for (name, block) in blocks.into_iter().flatten() {
        let key = child(&child(key, "blocks"), name);
        let Some(fields) = block.get("fields").and_then(Value::as_object) else {
            continue;
        };
        if fields.contains_key(own_key) {
            let reason = "isn't used: that key says which block it is";
            report.add("reserved-field", &child(&key, own_key), reason);
        }
        check_fields(fields, &key, true, report);
    }
}

/// Parses a file and checks it against its schema. `None` when it isn't a JSON
/// object of a version Posto knows, so there's nothing more to say.
fn checked(source: &str, schema: &Value, report: &mut Report) -> Option<Map<String, Value>> {
    let value = match parse_json(source) {
        Ok(value) => value,
        Err(error) => {
            report.add("invalid-json", "", format!("isn't valid JSON: {error}"));
            return None;
        }
    };
    if let Some(version) = value.as_object().and_then(newer_version) {
        // What this version doesn't know isn't a mistake.
        let reason = format!(
            "is {version}, and this Posto only knows up to {POSTO_CONFIG_VERSION}. It uses what \
             it can and changes nothing here. Update Posto to change these settings"
        );
        report.add(NEWER_VERSION, "version", reason);
        return None;
    }
    if let Err(error) = parse_json_whole(source) {
        report.add(
            "not-whole",
            "",
            format!("can't be changed in Posto: {error}"),
        );
    }
    check_value(schema, schema, &value, "", report);
    match value {
        Value::Object(doc) => Some(doc),
        _ => None,
    }
}

fn resolved<'a>(root: &'a Value, schema: &'a Value) -> &'a Value {
    let target = schema
        .get("$ref")
        .and_then(Value::as_str)
        .and_then(|reference| root.pointer(reference.trim_start_matches('#')));
    target.unwrap_or(schema)
}

fn is_type(value: &Value, name: &str) -> bool {
    match name {
        "integer" => value.as_f64().is_some_and(|number| number.fract() == 0.0),
        "number" => value.is_number(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        "null" => value.is_null(),
        _ => false,
    }
}

fn type_names(schema: &Value) -> Vec<&str> {
    match schema.get("type") {
        Some(Value::String(name)) => vec![name],
        Some(Value::Array(names)) => names.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

/// What a schema takes, to follow "must be".
fn expected(root: &Value, schema: &Value) -> Vec<String> {
    let schema = resolved(root, schema);
    if let Some(value) = schema.get("const") {
        return vec![value.to_string()];
    }
    if let Some(branches) = schema.get("anyOf").and_then(Value::as_array) {
        return branches
            .iter()
            .flat_map(|branch| expected(root, branch))
            .collect();
    }
    let names = type_names(schema).into_iter().map(|name| match name {
        "string" => "text",
        "number" => "a number",
        "integer" => "a whole number",
        "boolean" => "true or false",
        "array" => "a list",
        "object" => "an object",
        name => name,
    });
    names.map(str::to_string).collect()
}

/// Reports where `value` departs from `schema`, for the JSON Schema keywords
/// the two schemas use.
fn check_value(root: &Value, schema: &Value, value: &Value, key: &str, report: &mut Report) {
    let schema = resolved(root, schema);
    let must_be = |report: &mut Report, what: String| {
        report.add("bad-value", key, format!("must be {what}"));
    };
    if let Some(branches) = schema.get("anyOf").and_then(Value::as_array) {
        // The branch the value is meant for says best what's wrong with it.
        let meant = branches.iter().find(|branch| {
            let branch = resolved(root, branch);
            let names = type_names(branch);
            names.iter().any(|name| is_type(value, name)) || branch.get("const") == Some(value)
        });
        return match meant {
            Some(branch) => check_value(root, branch, value, key, report),
            None => must_be(report, expected(root, schema).join(" or ")),
        };
    }
    let names = type_names(schema);
    if !names.is_empty() && !names.iter().any(|name| is_type(value, name)) {
        return must_be(report, expected(root, schema).join(" or "));
    }
    if let Some(choices) = schema.get("enum").and_then(Value::as_array) {
        if !choices.contains(value) {
            let choices: Vec<_> = choices.iter().filter_map(Value::as_str).collect();
            return must_be(report, format!("one of {}", choices.join(", ")));
        }
    }
    let limit = |name: &str| schema.get(name).and_then(Value::as_f64);
    if let Some(number) = value.as_f64() {
        if let Some(least) = limit("minimum").filter(|least| number < *least) {
            must_be(report, format!("at least {least}"));
        }
        if let Some(most) = limit("maximum").filter(|most| number > *most) {
            must_be(report, format!("at most {most}"));
        }
    }
    if let Value::Array(items) = value {
        if limit("minItems").is_some_and(|least| (items.len() as f64) < least) {
            report.add("bad-value", key, "is empty");
        }
        if let Some(schema) = schema.get("items") {
            for (index, item) in items.iter().enumerate() {
                check_value(root, schema, item, &format!("{key}[{index}]"), report);
            }
        }
    }
    if let Value::Object(map) = value {
        let required = schema.get("required").and_then(Value::as_array);
        for name in required.into_iter().flatten().filter_map(Value::as_str) {
            if !map.contains_key(name) {
                report.add("missing-key", key, format!("needs \"{name}\""));
            }
        }
        for (name, value) in map {
            let known = schema.get("properties").and_then(|known| known.get(name));
            match known.or(schema.get("additionalProperties")) {
                Some(Value::Bool(false)) => {
                    report.add(
                        "unknown-key",
                        &child(key, name),
                        "isn't a setting Posto knows",
                    );
                }
                Some(schema) => check_value(root, schema, value, &child(key, name), report),
                None => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A keyword [`check_value`] doesn't know would be promised to editors and
    /// not checked here.
    #[test]
    fn the_schemas_use_only_keywords_that_are_checked() {
        const CHECKED: [&str; 12] = [
            "$ref",
            "$defs",
            "type",
            "enum",
            "const",
            "anyOf",
            "properties",
            "additionalProperties",
            "required",
            "items",
            "minItems",
            "minimum",
        ];
        const OTHER: [&str; 4] = ["maximum", "title", "description", "$schema"];
        fn visit(schema: &Value) {
            let Some(map) = schema.as_object() else {
                return;
            };
            for (keyword, value) in map {
                assert!(
                    CHECKED.contains(&keyword.as_str()) || OTHER.contains(&keyword.as_str()),
                    "{keyword}"
                );
                match keyword.as_str() {
                    "properties" | "$defs" => {
                        value.as_object().unwrap().values().for_each(visit);
                    }
                    "anyOf" => value.as_array().unwrap().iter().for_each(visit),
                    "items" | "additionalProperties" => visit(value),
                    _ => {}
                }
            }
        }
        for schema in [INDEX_SCHEMA, COLLECTION_SCHEMA] {
            visit(&serde_json::from_str(schema).unwrap());
        }
    }
}
