//! New files: created at once (no dialog) with a name from the collection's
//! template over default values, then renamed as the user edits the fields
//! the template reads. Ported from `newFile.ts`.

use crate::editor_tabs::is_markdown;
use posto_core::pagescms::frontmatter::{parse_file, set_value, SetOptions};
use posto_core::schema::filename::{
    collection_extension, entry_filename_pattern, generate_filename, new_entry_values,
    renamed_filename,
};
use posto_core::schema::matching::{
    collection_folder, match_collection_for_dir, match_entry, new_entry_folder,
};
use posto_core::schema::{frontmatter_fields, plain_date_field};
use posto_core::yaml::YamlDoc;
use posto_core::{
    Collection, EntryLayout, EntryType, Field, FileGroup, PathSegment, SiteConfig,
    TemplateEditBehavior,
};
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
    new_entry_file(entry, group, &values)
}

/// The folder a new file asked for in a sidebar folder goes to. A collection's
/// own row stands for all its folders, which may be the only ones it takes
/// entries in.
pub fn new_file_folder(root: &str, dir: &str, config: &SiteConfig) -> String {
    if match_collection_for_dir(config, root, dir).is_some() {
        return dir.to_string();
    }
    let at = |folder: String| format!("{root}/{folder}").trim_end_matches('/').to_string();
    config
        .content
        .iter()
        .filter(|entry| collection_folder(entry).map(at).as_deref() == Some(dir))
        .filter_map(|entry| new_entry_folder(entry).map(at))
        .find(|folder| match_collection_for_dir(config, root, folder).is_some())
        .unwrap_or_else(|| dir.to_string())
}

/// Like [`build_new_file`], for a known collection and values the user already
/// entered (the reference field's "Create" dialog).
pub fn new_entry_file(
    entry: &Collection,
    group: &FileGroup,
    values: &Map<String, Value>,
) -> NewFile {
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
    let schema: Vec<(&String, Option<&Field>)> = match frontmatter_fields(entry) {
        // Without a schema, whatever there is.
        fields if fields.is_empty() => values.keys().map(|name| (name, None)).collect(),
        fields => fields
            .into_iter()
            .map(|field| (&field.name, Some(field)))
            .collect(),
    };
    for (name, field) in schema {
        let Some(value) = values.get(name) else {
            continue;
        };
        let options = SetOptions {
            date_field: plain_date_field(field),
        };
        set_value(&mut doc, &[PathSegment::Key(name.clone())], value, options);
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
    let slash = path.rfind('/').map_or(0, |slash| slash + 1);
    // A bundle goes by its folder. Its index file has to keep its name.
    if entry.layout == Some(EntryLayout::Bundle) && path[slash..].starts_with("index.") {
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
        let created = new_entry_file(&config.content[0], &group("/site/posts", &[]), &values);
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

    #[test]
    fn a_collection_without_a_schema_still_names_its_files() {
        let config = config(json!({
            "name": "notes", "type": "collection", "path": "notes", "filename": "{fields.title|slug}.md",
            "fields": []
        }));
        let created = build_new_file("/site", &group("/site/notes", &[]), &config);
        assert_eq!(created.path, "/site/notes/untitled.md");
        assert_eq!(created.content, UNTITLED);
        let content = "---\ntitle: Hello\n---\n";
        assert_eq!(
            rename_target_for_content("/site", "/site/notes/untitled.md", content, &config)
                .as_deref(),
            Some("/site/notes/hello.md")
        );
    }

    #[test]
    fn a_collections_row_puts_new_files_where_its_globs_look() {
        let config = config(json!({
            "name": "blog", "type": "collection", "path": "content",
            "include": ["blog/en/*.md", "blog/fr/*.md"], "fields": []
        }));
        let folder = |dir: &str| new_file_folder("/site", dir, &config);
        assert_eq!(folder("/site/content/blog"), "/site/content/blog/en");
        assert_eq!(folder("/site/content/blog/fr"), "/site/content/blog/fr");
        assert_eq!(folder("/site/content"), "/site/content");
    }
}
