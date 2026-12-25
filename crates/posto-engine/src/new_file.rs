//! New files: created at once (no dialog) with a name from the collection's
//! template over default values, then renamed as the user edits the fields
//! the template reads. Ported from `newFile.ts`.

use crate::editor_tabs::is_markdown;
use posto_core::pagescms::frontmatter::{parse_file, set_value, SetOptions};
use posto_core::schema::filename::{
    collection_extension, entry_filename_pattern, generate_filename, new_entry_values,
    renamed_filename,
};
use posto_core::schema::matching::{match_collection_for_dir, match_entry};
use posto_core::schema::plain_date_field;
use posto_core::yaml::YamlDoc;
use posto_core::{EntryType, FileGroup, PathSegment, SiteConfig, TemplateEditBehavior};
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::sync::LazyLock;

/// A file to create.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewFile {
    pub path: String,
    pub content: String,
}

const UNTITLED: &str = "---\ntitle: \"Untitled\"\n---\n";

/// `name.md`, else `name-2.md`, `name-3.md`, ... until no sibling has it.
pub fn dedupe_filename(name: &str, taken: &HashSet<&str>) -> String {
    if !taken.contains(name) {
        return name.to_string();
    }
    let (stem, extension) = match name.rfind('.').filter(|dot| *dot > 0) {
        Some(dot) => name.split_at(dot),
        None => (name, ""),
    };
    (2..)
        .map(|index| format!("{stem}-{index}{extension}"))
        .find(|candidate| !taken.contains(candidate.as_str()))
        .unwrap_or_default()
}

fn taken(group: &FileGroup) -> HashSet<&str> {
    group.files.iter().map(|file| file.name.as_str()).collect()
}

fn untitled(group: &FileGroup) -> NewFile {
    let name = dedupe_filename("untitled.md", &taken(group));
    NewFile {
        path: format!("{}/{name}", group.path),
        content: UNTITLED.to_string(),
    }
}

/// The path and content for a new file in a sidebar folder. In a
/// collection the name comes from its template over default values
/// ("Untitled" for the primary field, today for dates the template needs,
/// schema defaults for the rest), and the content carries those defaults.
/// Elsewhere it's `untitled.md` titled "Untitled".
pub fn build_new_file(root: &str, group: &FileGroup, config: &SiteConfig) -> NewFile {
    let Some(entry) = match_collection_for_dir(config, root, &group.path) else {
        return untitled(group);
    };
    let values = new_entry_values(entry_filename_pattern(entry), entry);
    build_new_file_from_values(root, group, config, &values)
}

/// Like [`build_new_file`], from values the user already entered (the
/// reference field's "Create" dialog).
pub fn build_new_file_from_values(
    root: &str,
    group: &FileGroup,
    config: &SiteConfig,
    values: &Map<String, Value>,
) -> NewFile {
    let Some(entry) = match_collection_for_dir(config, root, &group.path) else {
        return untitled(group);
    };
    static EXTENSION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\.([a-z0-9]+)\s*$").expect("extension pattern"));
    let pattern = entry_filename_pattern(entry);
    let generated = generate_filename(pattern, entry, values, None);
    let generated = crate::date_values::js_trim(&generated);
    // A template over empty fields can expand to "", "/" or a bare ".mdx",
    // which the sidebar would hide as a dotfile. Those become an always
    // visible `untitled.<ext>`.
    let usable = !generated.is_empty() && !generated.contains('/') && !generated.starts_with('.');
    let extension = EXTENSION
        .captures(pattern)
        .map(|found| found[1].to_string())
        .or_else(|| collection_extension(entry))
        .unwrap_or_else(|| "md".to_string());
    let name = if usable {
        generated.to_string()
    } else {
        format!("untitled.{extension}")
    };
    let name = dedupe_filename(&name, &taken(group));
    // Written like form edits: strings quoted, date fields plain, so
    // date-typed schemas (Astro's `z.date()`) read a real date.
    let mut doc = YamlDoc::empty_map();
    let mut has_values = false;
    for field in &entry.fields {
        if field.name == "body" {
            continue;
        }
        let Some(value) = values.get(&field.name) else {
            continue;
        };
        let options = SetOptions {
            date_field: plain_date_field(Some(field)),
        };
        set_value(
            &mut doc,
            &[PathSegment::Key(field.name.clone())],
            value,
            options,
        );
        has_values = true;
    }
    let content = if is_markdown(&name) && has_values {
        format!("---\n{}---\n", doc.to_yaml())
    } else {
        String::new()
    };
    NewFile {
        path: format!("{}/{name}", group.path),
        content,
    }
}

/// Where a just-saved file should move when its frontmatter no longer
/// matches its collection's configured filename template. Default patterns
/// only name new files; they never rename. `None` when the file isn't a
/// collection entry, has no template, the template is manual or reads no
/// fields, the frontmatter is invalid or incomplete, or the name is right.
pub fn rename_target_for_content(
    root: &str,
    path: &str,
    content: &str,
    config: &SiteConfig,
) -> Option<String> {
    let entry = match_entry(config, root, path)?;
    if entry.kind != EntryType::Collection {
        return None;
    }
    let pattern = entry
        .filename
        .as_deref()
        .filter(|pattern| !pattern.is_empty())?;
    let manual = entry.field_schemas.iter().flatten().any(|(name, schema)| {
        name == "filename" && schema.edit_behavior == TemplateEditBehavior::Manual
    });
    if manual {
        return None;
    }
    let parsed = parse_file(content);
    if parsed.error.is_some() || !parsed.had_frontmatter {
        return None;
    }
    let Value::Object(values) = parsed.doc.to_value() else {
        return None;
    };
    let slash = path.rfind('/').map_or(0, |slash| slash + 1);
    let next = renamed_filename(pattern, entry, &values, &path[slash..])?;
    Some(format!("{}{next}", &path[..slash]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_core::FileEntry;
    use serde_json::json;

    fn config(entry: Value) -> SiteConfig {
        serde_json::from_value(json!({"media": [], "content": [entry]})).expect("config")
    }

    fn group(path: &str, names: &[&str]) -> FileGroup {
        FileGroup {
            label: "Posts".into(),
            path: path.into(),
            files: names
                .iter()
                .map(|name| FileEntry {
                    name: name.to_string(),
                    path: format!("{path}/{name}"),
                    ..FileEntry::default()
                })
                .collect(),
            ..FileGroup::default()
        }
    }

    #[test]
    fn dedupes_names_against_siblings() {
        let taken: HashSet<&str> = ["untitled.md", "untitled-2.md", "README"].into();
        assert_eq!(dedupe_filename("untitled.md", &taken), "untitled-3.md");
        assert_eq!(dedupe_filename("README", &taken), "README-2");
        assert_eq!(dedupe_filename("other.md", &taken), "other.md");
    }

    #[test]
    fn folders_without_a_schema_get_an_untitled_markdown_file() {
        let created = build_new_file(
            "/site",
            &group("/site/notes", &["untitled.md"]),
            &SiteConfig::default(),
        );
        assert_eq!(
            created,
            NewFile {
                path: "/site/notes/untitled-2.md".into(),
                content: UNTITLED.into()
            }
        );
    }

    #[test]
    fn collection_files_are_named_from_their_template() {
        let config = config(json!({
            "name": "posts", "type": "collection", "path": "posts", "filename": "{primary}.md",
            "fields": [{"name": "title", "type": "string"}, {"name": "draft", "type": "boolean", "default": true}]
        }));
        let created = build_new_file("/site", &group("/site/posts", &["untitled.md"]), &config);
        assert_eq!(created.path, "/site/posts/untitled-2.md");
        assert_eq!(
            created.content,
            "---\ntitle: \"Untitled\"\ndraft: true\n---\n"
        );
    }

    #[test]
    fn degenerate_template_names_fall_back_to_untitled() {
        let config = config(json!({
            "name": "posts", "type": "collection", "path": "posts", "filename": "{fields.slug}.mdx",
            "fields": [{"name": "slug", "type": "string"}]
        }));
        let values = Map::new();
        let created =
            build_new_file_from_values("/site", &group("/site/posts", &[]), &config, &values);
        assert_eq!(created.path, "/site/posts/untitled.mdx");
        assert_eq!(created.content, "");
    }

    #[test]
    fn renames_follow_explicit_templates_only() {
        let explicit = config(json!({
            "name": "posts", "type": "collection", "path": "posts", "filename": "{fields.title|slug}.md",
            "fields": [{"name": "title", "type": "string"}]
        }));
        let content = "---\ntitle: Hello World\n---\nBody";
        assert_eq!(
            rename_target_for_content("/site", "/site/posts/untitled.md", content, &explicit)
                .as_deref(),
            Some("/site/posts/hello-world.md")
        );
        assert_eq!(
            rename_target_for_content("/site", "/site/posts/hello-world.md", content, &explicit),
            None
        );
        assert_eq!(
            rename_target_for_content(
                "/site",
                "/site/posts/a.md",
                "---\ntitle: [\n---\n",
                &explicit
            ),
            None
        );
        assert_eq!(
            rename_target_for_content("/site", "/site/posts/a.md", "no frontmatter", &explicit),
            None
        );

        let fallback = config(json!({
            "name": "posts", "type": "collection", "path": "posts", "filenameFallback": "{fields.title|slug}.md",
            "fields": [{"name": "title", "type": "string"}]
        }));
        assert_eq!(
            rename_target_for_content("/site", "/site/posts/untitled.md", content, &fallback),
            None
        );

        let manual = config(json!({
            "name": "posts", "type": "collection", "path": "posts", "filename": "{fields.title|slug}.md",
            "fieldSchemas": {"filename": {"editBehavior": "manual"}},
            "fields": [{"name": "title", "type": "string"}]
        }));
        assert_eq!(
            rename_target_for_content("/site", "/site/posts/untitled.md", content, &manual),
            None
        );
    }
}
