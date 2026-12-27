//! A collection's `.posto` preferences applied to a list of its files.

use crate::form_model::as_string;
use posto_core::posto::config::{
    compare_sort_values, expand_entry_name, sort_comparison_mode, sort_value, LABEL_SORT,
};
use posto_core::schema::names::field_named;
use posto_core::{Collection, FileEntry};

/// Templated entry labels, then the frontmatter sort, then pinned entries on
/// top, in the order they are pinned. Shared by the sidebar and by menus
/// offering a collection's entries, so every list of one shows the same labels
/// in the same order.
pub fn apply_collection_prefs(files: &[FileEntry], collection: &Collection) -> Vec<FileEntry> {
    let mut files = files.to_vec();
    if let Some(template) = collection
        .entry_name
        .as_deref()
        .filter(|name| !name.is_empty())
    {
        for file in &mut files {
            if let Some(label) = expand_entry_name(template, file.frontmatter.as_ref()) {
                file.title = Some(label);
            }
        }
    }
    if let Some(sort) = &collection.sort {
        // Labels are sorted after they are expanded above, so entries are
        // ordered by what they display as.
        if sort.by == LABEL_SORT {
            let labels: Vec<&str> = files.iter().map(file_title).collect();
            let mode = sort_comparison_mode(&labels);
            files.sort_by(|a, b| {
                compare_sort_values(file_title(a), file_title(b), sort.direction, Some(mode))
            });
        } else {
            // A default the site's build applies isn't in the file, but it's
            // what the entry has.
            let default = build_default(collection, &sort.by);
            let value = |file: &FileEntry| {
                let own = sort_value(file.frontmatter.as_ref(), sort);
                if own.is_empty() {
                    default.clone()
                } else {
                    own
                }
            };
            let values: Vec<String> = files.iter().map(value).collect();
            let mode = sort_comparison_mode(&values);
            files.sort_by(|a, b| {
                compare_sort_values(&value(a), &value(b), sort.direction, Some(mode))
            });
        }
    }
    if let Some(pinned) = &collection.pinned {
        let rank = |file: &FileEntry| {
            pinned
                .iter()
                .rposition(|name| *name == file.name)
                .unwrap_or(usize::MAX)
        };
        files.sort_by_key(rank);
    }
    files
}

/// The default the build gives a field, named as a sort names it.
fn build_default(collection: &Collection, by: &str) -> String {
    let name = by.strip_prefix("fields.").unwrap_or(by);
    let field = field_named(&collection.fields, name);
    as_string(field.and_then(|field| field.options.build_default.as_ref()))
}

fn file_title(file: &FileEntry) -> &str {
    file.title.as_deref().unwrap_or(&file.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_core::schema::filename::{expand_field_template, generate_filename};
    use serde_json::json;

    /// Labels, sorting and filenames find a field by the same names.
    #[test]
    fn a_dot_leads_into_an_object_unless_a_field_has_the_whole_name() {
        let named = |source: &str, name: &str| {
            let read = posto_core::frontmatter::FrontMatter::read(source).expect("frontmatter");
            let file = FileEntry {
                name: "a.md".into(),
                frontmatter: Some(read.scalars.into_iter().collect()),
                ..FileEntry::default()
            };
            let collection: Collection = serde_json::from_value(json!({
                "name": "posts", "path": "posts", "entryName": format!("{{fields.{name}}}"),
                "sort": {"by": format!("fields.{name}"), "direction": "asc"}, "fields": []
            }))
            .expect("collection");
            let sorted = sort_value(file.frontmatter.as_ref(), collection.sort.as_ref().unwrap());
            let label = apply_collection_prefs(&[file], &collection).remove(0).title;
            assert_eq!(label.unwrap_or_default(), sorted);
            let template = format!("{{fields.{name}}}");
            let expanded = expand_field_template(&template, &read.values).unwrap_or_default();
            assert_eq!(expanded, sorted);
            let filename = generate_filename(&template, &collection, &read.values, None);
            assert_eq!(filename, sorted);
            sorted
        };
        let nested = "---\nseo:\n  title: Nested\n  deep: { order: 7 }\n---\n";
        assert_eq!(named(nested, "seo.title"), "Nested");
        assert_eq!(named(nested, "seo.deep.order"), "7");
        assert_eq!(named(nested, "seo"), "");
        let both = "---\nseo:\n  title: Nested\nseo.title: Whole\n---\n";
        assert_eq!(named(both, "seo.title"), "Whole");
        let empty = "---\nseo.title:\nseo:\n  title: Nested\n---\n";
        assert_eq!(named(empty, "seo.title"), "");
    }

    #[test]
    fn an_entry_without_a_value_sorts_by_the_builds_default() {
        let collection: Collection = serde_json::from_value(json!({
            "name": "posts", "path": "posts", "sort": {"by": "fields.order", "direction": "asc"},
            "fields": [{"name": "order", "type": "number", "options": {"buildDefault": 5}}]
        }))
        .expect("collection");
        let file = |name: &str, order: Option<&str>| FileEntry {
            name: name.into(),
            frontmatter: Some(
                order
                    .map(|order| ("order".into(), order.into()))
                    .into_iter()
                    .collect(),
            ),
            ..FileEntry::default()
        };
        let files = [
            file("last", Some("10")),
            file("default", None),
            file("first", Some("2")),
        ];
        let sorted = apply_collection_prefs(&files, &collection);
        let names: Vec<_> = sorted.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(names, ["first", "default", "last"]);
    }
}
