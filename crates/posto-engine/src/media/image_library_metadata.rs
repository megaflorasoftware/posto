//! Reading and editing an image library entry's values
//! (`packages/editor/src/imageLibraryMetadata.ts`).

use posto_core::{Field, MediaLibrary, MetadataExtension, PathSegment};
use serde_json::{Map, Value};

/// The fields an entry's edit form shows: everything but the image itself,
/// which Posto manages.
pub fn image_library_metadata_fields(library: &MediaLibrary) -> Vec<Field> {
    omit_image_field(library, &library.fields, &[])
}

fn omit_image_field(library: &MediaLibrary, fields: &[Field], prefix: &[String]) -> Vec<Field> {
    let target = &library.image_field_path;
    fields
        .iter()
        .filter_map(|field| {
            let mut path = prefix.to_vec();
            path.push(field.name.clone());
            if path == *target {
                return None;
            }
            let children = field
                .fields
                .as_ref()
                .map(|fields| omit_image_field(library, fields, &path));
            let image_is_inside = path.len() <= target.len()
                && path.iter().zip(target).all(|(part, wanted)| part == wanted);
            if children.as_ref().is_some_and(Vec::is_empty) && image_is_inside {
                return None;
            }
            Some(Field {
                fields: children,
                ..field.clone()
            })
        })
        .collect()
}

/// `valueAtPath`: follows keys and indexes through objects and arrays.
pub fn value_at_path<'a>(root: &'a Value, path: &[PathSegment]) -> Option<&'a Value> {
    let mut value = root;
    for segment in path {
        value = match (segment, value) {
            (PathSegment::Key(key), Value::Object(map)) => map.get(key)?,
            (PathSegment::Index(index), Value::Array(items)) => items.get(*index)?,
            (PathSegment::Key(key), Value::Array(items)) => {
                items.get(key.parse::<usize>().ok()?)?
            }
            (PathSegment::Index(index), Value::Object(map)) => map.get(&index.to_string())?,
            _ => return None,
        };
    }
    Some(value)
}

/// `editValueAtPath`: a copy with `value` set at `path`, creating objects and
/// arrays on the way. `None` removes the key.
pub fn edit_value_at_path(
    root: &Map<String, Value>,
    path: &[PathSegment],
    value: Option<Value>,
) -> Map<String, Value> {
    let mut next = Value::Object(root.clone());
    set_in(&mut next, path, value);
    match next {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

fn set_in(target: &mut Value, path: &[PathSegment], value: Option<Value>) {
    let Some((first, rest)) = path.split_first() else {
        return;
    };
    if rest.is_empty() {
        match (target, first, value) {
            (Value::Object(map), PathSegment::Key(key), Some(value)) => {
                map.insert(key.clone(), value);
            }
            (Value::Object(map), PathSegment::Key(key), None) => {
                map.remove(key);
            }
            (Value::Object(map), PathSegment::Index(index), Some(value)) => {
                map.insert(index.to_string(), value);
            }
            (Value::Object(map), PathSegment::Index(index), None) => {
                map.remove(&index.to_string());
            }
            (Value::Array(items), PathSegment::Index(index), value) => {
                // JavaScript fills skipped slots with holes; JSON has only null.
                if items.len() <= *index {
                    items.resize(*index + 1, Value::Null);
                }
                items[*index] = value.unwrap_or(Value::Null);
            }
            _ => {}
        }
        return;
    }
    let child = match (target, first) {
        (Value::Object(map), PathSegment::Key(key)) => {
            map.entry(key.clone()).or_insert(Value::Null)
        }
        (Value::Object(map), PathSegment::Index(index)) => {
            map.entry(index.to_string()).or_insert(Value::Null)
        }
        (Value::Array(items), PathSegment::Index(index)) => {
            if items.len() <= *index {
                items.resize(*index + 1, Value::Null);
            }
            &mut items[*index]
        }
        _ => return,
    };
    if !matches!(child, Value::Object(_) | Value::Array(_)) {
        *child = match rest[0] {
            PathSegment::Index(_) => Value::Array(Vec::new()),
            PathSegment::Key(_) => Value::Object(Map::new()),
        };
    }
    set_in(child, rest, value);
}

/// The metadata format of an entry's file, from its extension.
pub fn metadata_extension(path: &str) -> Result<MetadataExtension, String> {
    let extension = path.rsplit('.').next().unwrap_or("").to_lowercase();
    match extension.as_str() {
        "json" => Ok(MetadataExtension::Json),
        "yaml" => Ok(MetadataExtension::Yaml),
        "yml" => Ok(MetadataExtension::Yml),
        _ => Err(format!("Unsupported image metadata format: {extension}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn key(name: &str) -> PathSegment {
        PathSegment::Key(name.to_string())
    }

    #[test]
    fn omits_the_image_field_and_empty_parents() {
        let library: MediaLibrary = serde_json::from_value(json!({
            "collection": "photos",
            "base": "src/photos",
            "patterns": ["**/*.yml"],
            "metadataExtensions": ["yml"],
            "imageFieldPath": ["media", "src"],
            "fields": [
                { "name": "media", "type": "object", "fields": [{ "name": "src", "type": "image" }] },
                { "name": "alt", "type": "string" }
            ]
        }))
        .expect("library");
        let names: Vec<String> = image_library_metadata_fields(&library)
            .into_iter()
            .map(|field| field.name)
            .collect();
        assert_eq!(names, ["alt"]);
    }

    #[test]
    fn edits_copies_and_creates_containers() {
        let root = json!({ "a": 1 }).as_object().cloned().unwrap_or_default();
        let next = edit_value_at_path(
            &root,
            &[key("list"), PathSegment::Index(1), key("x")],
            Some(json!("y")),
        );
        assert_eq!(
            Value::Object(next.clone()),
            json!({ "a": 1, "list": [null, { "x": "y" }] })
        );
        assert_eq!(root.len(), 1);
        assert_eq!(
            value_at_path(
                &Value::Object(next.clone()),
                &[key("list"), PathSegment::Index(1), key("x")]
            ),
            Some(&json!("y"))
        );
        let removed = edit_value_at_path(&next, &[key("a")], None);
        assert!(!removed.contains_key("a"));
    }

    #[test]
    fn names_unsupported_formats() {
        assert_eq!(metadata_extension("a/b.YML"), Ok(MetadataExtension::Yml));
        assert_eq!(
            metadata_extension("a/b.toml"),
            Err("Unsupported image metadata format: toml".to_string())
        );
    }
}
