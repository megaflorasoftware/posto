//! New files: created at once (no dialog) with a name from the collection's
//! template over default values, then renamed as the user edits the fields
//! the template reads. Ported from `newFile.ts`.

use crate::form_model::writable;
use posto_core::document::{DocumentFormat, EditableDoc};
use posto_core::frontmatter::{
    can_have_frontmatter, parse_file, serialize_file, FrontmatterFormat, ParsedFile, SetOptions,
};
use posto_core::schema::filename::{
    collection_extension, entry_filename_pattern, generate_filename, new_entry_values,
    renamed_filename,
};
use posto_core::schema::matching::{match_collection_for_dir, match_entry};
use posto_core::{EntryType, FileGroup, SiteConfig, TemplateEditBehavior};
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

/// The format for frontmatter where no file beside it shows one. The
/// project's own preference belongs here: `.posto/index.json`'s
/// `frontmatter`, then its framework's default.
fn default_format(_config: &SiteConfig) -> FrontmatterFormat {
    FrontmatterFormat::Yaml
}

/// The frontmatter format for a new file in `dir`: the one most of its
/// collection's files use, or its folder's outside one. Blocks.
pub fn new_file_format(root: &str, dir: &str, config: &SiteConfig) -> FrontmatterFormat {
    let folder = match_collection_for_dir(config, root, dir)
        .map_or_else(|| dir.to_string(), |entry| format!("{root}/{}", entry.path));
    posto_backend::fs::frontmatter_format(&folder).unwrap_or_else(|| default_format(config))
}

/// The format of a file that is all data, by its extension.
fn data_file_format(name: &str) -> Option<DocumentFormat> {
    match name.rsplit_once('.')?.1.to_lowercase().as_str() {
        "yml" | "yaml" => Some(DocumentFormat::Yaml),
        "json" => Some(DocumentFormat::Json),
        "toml" => Some(DocumentFormat::Toml),
        _ => None,
    }
}

fn untitled(group: &FileGroup, format: FrontmatterFormat) -> NewFile {
    let name = dedupe_filename("untitled.md", &taken(group));
    let mut file = ParsedFile::with_format(format, "");
    file.doc
        .set(&["title".into()], &"Untitled".into(), SetOptions::default());
    NewFile {
        path: format!("{}/{name}", group.path),
        content: serialize_file(&file),
    }
}

/// The path and content for a new file in a sidebar folder. In a
/// collection the name comes from its template over the values a new entry
/// starts with ([`new_entry_values`]), and the content carries those.
/// Elsewhere it's `untitled.md` titled "Untitled".
pub fn build_new_file(
    root: &str,
    group: &FileGroup,
    config: &SiteConfig,
    format: FrontmatterFormat,
) -> NewFile {
    let Some(entry) = match_collection_for_dir(config, root, &group.path) else {
        return untitled(group, format);
    };
    let values = new_entry_values(entry_filename_pattern(entry), entry);
    build_new_file_from_values(root, group, config, &values, format)
}

/// Like [`build_new_file`], from values the user already entered (the
/// reference field's "Create" dialog).
pub fn build_new_file_from_values(
    root: &str,
    group: &FileGroup,
    config: &SiteConfig,
    values: &Map<String, Value>,
    format: FrontmatterFormat,
) -> NewFile {
    let Some(entry) = match_collection_for_dir(config, root, &group.path) else {
        return untitled(group, format);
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
    // Written like form edits, so date-typed schemas (Astro's `z.date()`)
    // read a real date.
    let write_fields = |doc: &mut EditableDoc| {
        for field in entry.fields.iter().filter(|field| field.name != "body") {
            let value = values.get(&field.name);
            if let Some(value) = value.and_then(|value| writable(field, value, doc.format())) {
                doc.set_field(&[field.name.as_str().into()], field, &value);
            }
        }
    };
    let content = match data_file_format(&name) {
        Some(format) => {
            let mut doc = EditableDoc::empty(format);
            write_fields(&mut doc);
            doc.source().to_string()
        }
        None => {
            let mut file = ParsedFile::with_format(format, "");
            if can_have_frontmatter(&name) {
                write_fields(&mut file.doc);
            }
            serialize_file(&file)
        }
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
    fn entries_of_a_data_collection_are_data_files() {
        let file = |pattern: &str| {
            let config = config(json!({
                "name": "people", "type": "collection", "path": "people", "filenameFallback": pattern,
                "fields": [{"name": "title", "type": "string"}, {"name": "note", "type": "string", "options": {"emptyAsNull": true}}]
            }));
            build_new_file(
                "/site",
                &group("/site/people", &[]),
                &config,
                FrontmatterFormat::Yaml,
            )
        };
        let yaml = file("{primary}.yml");
        assert_eq!(yaml.path, "/site/people/untitled.yml");
        assert_eq!(yaml.content, "title: \"Untitled\"\nnote: null\n");
        assert_eq!(
            serde_json::from_str::<Value>(&file("{primary}.json").content).unwrap(),
            json!({"title": "Untitled", "note": null})
        );
        // It has no null, but text can be empty.
        assert_eq!(
            file("{primary}.toml").content,
            "title = \"Untitled\"\nnote = \"\"\n"
        );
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
            FrontmatterFormat::Yaml,
        );
        assert_eq!(
            created,
            NewFile {
                path: "/site/notes/untitled-2.md".into(),
                content: "---\ntitle: \"Untitled\"\n---\n".into()
            }
        );
    }

    #[test]
    fn collection_files_are_named_from_their_template() {
        let config = config(json!({
            "name": "posts", "type": "collection", "path": "posts", "filename": "{primary}.md",
            "fields": [{"name": "title", "type": "string"}, {"name": "draft", "type": "boolean", "default": true}]
        }));
        let created = build_new_file(
            "/site",
            &group("/site/posts", &["untitled.md"]),
            &config,
            FrontmatterFormat::Yaml,
        );
        assert_eq!(created.path, "/site/posts/untitled-2.md");
        assert_eq!(
            created.content,
            "---\ntitle: \"Untitled\"\ndraft: true\n---\n"
        );
    }

    #[test]
    fn new_files_take_the_format_most_of_their_collection_uses() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().to_string_lossy().replace('\\', "/");
        let write = |path: &str, content: &str| {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
            std::fs::write(path, content).expect("file");
        };
        write("posts/_index.md", "---\ntitle: Posts\n---\n");
        write("posts/one/index.md", "+++\ntitle = 'One'\n+++\n");
        write("posts/two.md", "+++\ntitle = 'Two'\n+++\n");
        write("posts/bare.md", "No frontmatter\n");
        write("notes/a.njk", "---json\n{ \"title\": \"A\" }\n---\n");
        write("empty/a.txt", "+++\n");
        let config = config(json!({
            "name": "posts", "type": "collection", "path": "posts", "filename": "{primary}.md",
            "fields": [
                {"name": "title", "type": "string"},
                {"name": "date", "type": "date"},
                {"name": "seo", "type": "object", "fields": [{"name": "until", "type": "date"}]}
            ]
        }));
        let format = |dir: &str| new_file_format(&root, &format!("{root}/{dir}"), &config);
        assert_eq!(format("posts/one"), FrontmatterFormat::Toml);
        assert_eq!(format("notes"), FrontmatterFormat::FencedJson);
        assert_eq!(format("empty"), FrontmatterFormat::Yaml);
        assert_eq!(format("missing"), FrontmatterFormat::Yaml);

        let values =
            json!({ "title": "Hi", "date": "2024-02-01", "seo": { "until": "2025-01-01" } });
        let build = |format| {
            build_new_file_from_values(
                &root,
                &group(&format!("{root}/posts"), &[]),
                &config,
                values.as_object().expect("values"),
                format,
            )
            .content
        };
        assert_eq!(
            build(FrontmatterFormat::Toml),
            "+++\ntitle = \"Hi\"\ndate = 2024-02-01\n\n[seo]\nuntil = 2025-01-01\n+++\n"
        );
        assert_eq!(
            build(FrontmatterFormat::Yaml),
            "---\ntitle: \"Hi\"\ndate: 2024-02-01\nseo:\n  until: 2025-01-01\n---\n"
        );
        assert_eq!(
            build(FrontmatterFormat::Json),
            "{\n  \"title\": \"Hi\",\n  \"date\": \"2024-02-01\",\n  \"seo\": {\n    \"until\": \"2025-01-01\"\n  }\n}\n"
        );
    }

    #[test]
    fn templates_keep_their_default_values_too() {
        for extension in ["html", "njk", "liquid"] {
            let config = config(json!({
                "name": "posts", "type": "collection", "path": "posts",
                "filename": format!("{{primary}}.{extension}"),
                "fields": [{"name": "title", "type": "string"}, {"name": "draft", "type": "boolean", "default": true}]
            }));
            let created = build_new_file(
                "/site",
                &group("/site/posts", &[]),
                &config,
                FrontmatterFormat::Yaml,
            );
            assert_eq!(created.path, format!("/site/posts/untitled.{extension}"));
            assert_eq!(
                created.content,
                "---\ntitle: \"Untitled\"\ndraft: true\n---\n"
            );
        }
    }

    #[test]
    fn degenerate_template_names_fall_back_to_untitled() {
        let config = config(json!({
            "name": "posts", "type": "collection", "path": "posts", "filename": "{fields.slug}.mdx",
            "fields": [{"name": "slug", "type": "string"}]
        }));
        let values = Map::new();
        let created = build_new_file_from_values(
            "/site",
            &group("/site/posts", &[]),
            &config,
            &values,
            FrontmatterFormat::Yaml,
        );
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
