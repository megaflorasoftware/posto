//! Schemas read from the content config's source: what they leave open, and
//! whether a generated schema still says the same.

use crate::project::schemas::json_schema::entry_fields;
use crate::types::{Field, UNSUPPORTED};
use crate::zod;
use serde_json::Value;

/// A collection's schema as its source has it.
pub(crate) struct SourceSchema {
    /// `None` when they aren't known at all.
    pub fields: Option<Vec<Field>>,
    /// The fields whose type can't be read.
    pub unknown: Vec<Vec<String>>,
    /// The objects that may have more fields. The entry itself has no name.
    pub open: Vec<Vec<String>>,
    /// The fields with a rule or default that can't be read.
    pub unruled: Vec<Vec<String>>,
}

impl SourceSchema {
    pub fn read(schema: &Value) -> Self {
        let mut read = Self {
            fields: entry_fields(schema, false),
            unknown: Vec::new(),
            open: Vec::new(),
            unruled: Vec::new(),
        };
        zod::walk(schema, &mut |place, schema| {
            // What may be in something unknown is part of not knowing it.
            if is_within(&place.path, &read.unknown) {
                return;
            }
            let list = if schema.contains_key(zod::UNKNOWN) {
                &mut read.unknown
            } else if !schema.contains_key(zod::UNREAD) {
                return;
            } else if schema.contains_key("properties") {
                &mut read.open
            } else {
                &mut read.unruled
            };
            if !list.contains(&place.path) {
                list.push(place.path.clone());
            }
        });
        read
    }

    /// The fields that only the source has, and those that only the generated
    /// schema has. Where the source can't be read, nothing is said.
    pub fn compare(&self, generated: &[Field]) -> (Vec<String>, Vec<String>) {
        let (mut added, mut removed) = (Vec::new(), Vec::new());
        if let Some(fields) = &self.fields {
            self.compare_at(&[], fields, generated, &mut added, &mut removed);
        }
        (added, removed)
    }

    fn compare_at(
        &self,
        path: &[String],
        source: &[Field],
        generated: &[Field],
        added: &mut Vec<String>,
        removed: &mut Vec<String>,
    ) {
        if is_within(path, &self.unknown) {
            return;
        }
        let at = |field: &Field| [path, std::slice::from_ref(&field.name)].concat();
        let named = |fields: &[Field], name: &str| fields.iter().any(|field| field.name == name);
        let report = |list: &mut Vec<String>, field: &Field| {
            let name = at(field).join(".");
            if !list.contains(&name) {
                list.push(name);
            }
        };
        for field in source {
            if !named(generated, &field.name) && !is_within(&at(field), &self.unknown) {
                report(added, field);
            }
        }
        if !self.open.iter().any(|open| open == path) {
            for field in generated.iter().filter(|field| !named(source, &field.name)) {
                report(removed, field);
            }
        }
        for field in source {
            // The branches of a union can have a field each of the same name.
            let same = |fields: &[Field]| -> Vec<Field> {
                let fields = fields.iter().filter(|other| other.name == field.name);
                fields.cloned().collect()
            };
            let (ours, theirs) = (same(source), same(generated));
            if let ([ours], [theirs]) = (ours.as_slice(), theirs.as_slice()) {
                if let (Some(ours), Some(theirs)) = (&ours.fields, &theirs.fields) {
                    self.compare_at(&at(field), ours, theirs, added, removed);
                }
            }
        }
    }

    /// Marks the fields that the form can't edit because their type can't be
    /// read, unlike those of a type it has no control for.
    pub fn mark_unread(&self, fields: &mut [Field]) {
        self.mark_at(&[], fields);
    }

    fn mark_at(&self, path: &[String], fields: &mut [Field]) {
        for field in fields {
            let path = [path, std::slice::from_ref(&field.name)].concat();
            if field.kind == UNSUPPORTED && self.unknown.contains(&path) {
                field.options.unread = Some(true);
            }
            self.mark_at(&path, field.fields.as_deref_mut().unwrap_or_default());
        }
    }
}

fn is_within(path: &[String], places: &[Vec<String>]) -> bool {
    places.iter().any(|place| path.starts_with(place))
}

/// The paths of the fields that are still read-only for want of a type.
pub(crate) fn unread_fields(fields: &[Field]) -> Vec<String> {
    let mut found = Vec::new();
    for field in fields {
        if field.kind == UNSUPPORTED && field.options.unread == Some(true) {
            found.push(field.name.clone());
        }
        let inside = unread_fields(field.fields.as_deref().unwrap_or_default());
        found.extend(inside.iter().map(|name| format!("{}.{name}", field.name)));
    }
    found.dedup();
    found
}

/// `a`, `a and b` or `a, b and c`, and how many more there are after five.
pub(crate) fn listed(names: &[String]) -> String {
    const SHOWN: usize = 5;
    let more = names.len().saturating_sub(SHOWN);
    let mut names: Vec<String> = names.iter().take(SHOWN).cloned().collect();
    if more > 0 {
        names.push(format!("{more} more"));
    }
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        Some((only, _)) => only.clone(),
        None => String::new(),
    }
}
