//! New files: created at once (no dialog) with a name from the collection's
//! template over default values, then renamed as the user edits the fields
//! the template reads. Ported from `newFile.ts`.

use crate::entry_files::moves_with;
use crate::form_model::writable;
use posto_core::frontmatter::{
    can_have_frontmatter, parse_file, serialize_file, FrontmatterFormat, ParsedFile, SetOptions,
};
use posto_core::js::scalar_string;
use posto_core::project::adapter::{NewEntry, ProjectAdapter};
use posto_core::schema::filename::{
    bundle_pattern, collection_extension, date_tokens, entry_filename_pattern, generate_filename,
    new_entry_values_at, renamed_filename, renamed_folder,
};
use posto_core::schema::frontmatter_fields;
use posto_core::schema::infer::infer_fields;
use posto_core::schema::matching::{
    belongs, bundle_folder, collection_folder, match_collection_for_dir, match_entry,
    new_entry_folder, path_in_collection,
};
use posto_core::schema::usage::fields_in;
use posto_core::{
    Collection, EntryLayout, EntryType, Field, FileEntry, FileGroup, ProjectIo, SiteConfig,
    TemplateEditBehavior,
};
use regex::Regex;
use serde_json::{Map, Value};
use std::cell::LazyCell;
use std::collections::HashSet;
use std::sync::LazyLock;

/// A file to create.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewFile {
    pub path: String,
    pub content: String,
    /// Files to copy beside it: from where, and to where.
    pub files: Vec<(String, String)>,
    /// What to tell the user.
    pub notices: Vec<String>,
}

impl NewFile {
    /// Writes it. Blocks.
    pub fn create(&self) -> Result<(), String> {
        posto_backend::fs::create_text_file(self.path.clone(), self.content.clone())?;
        for (from, to) in &self.files {
            posto_backend::fs::copy_new_file(from, to)?;
        }
        Ok(())
    }
}

/// Where new files are made, and by which rules.
#[derive(Clone, Copy)]
pub struct NewFileSite<'a> {
    pub root: &'a str,
    pub config: &'a SiteConfig,
    pub adapter: &'a dyn ProjectAdapter,
    pub io: &'a dyn ProjectIo,
}

/// The ID that an entry's values give it. Astro makes text of a number.
pub(crate) fn own_slug(values: &Map<String, Value>) -> Option<String> {
    let slug = values.get("slug").map(scalar_string);
    slug.filter(|slug| !slug.is_empty())
}

/// The entry that a file at `to` would share its ID with, among `others`: to
/// the framework, only one of them would be there. `from` is where the file is
/// now, if it's there already, and `slug` the ID that it gives itself.
pub(crate) fn same_entry<'a>(
    (root, config): (&str, &SiteConfig),
    adapter: &dyn ProjectAdapter,
    from: Option<&str>,
    to: &str,
    slug: Option<&str>,
    others: impl Iterator<Item = &'a FileEntry> + Clone,
) -> Option<&'a FileEntry> {
    let ids = adapter.capabilities().entry_ids?;
    let id = |collection: &Collection, path: &str, slug: Option<&str>| {
        let relative = path_in_collection(collection, root, path);
        ids.unique(relative.unwrap_or(path), slug)
    };
    let goes_along = |path: &str| {
        from.is_some_and(|from| {
            let (own, _) = moves_with(from, to);
            let inside = path.strip_prefix(own);
            inside.is_some_and(|inside| inside.is_empty() || inside.starts_with('/'))
        })
    };
    // Nobody but the site's own code knows some IDs.
    let mut collections = config.content.iter().filter(|collection| {
        collection.data_file.is_none()
            && collection.opaque_entry_ids != Some(true)
            && belongs(collection, root, to)
    });
    collections.find_map(|collection| {
        let new = id(collection, to, slug);
        if from.is_some_and(|from| id(collection, from, slug) == new) {
            return None;
        }
        others.clone().find(|file| {
            let own = file.frontmatter.as_ref();
            let own = own
                .and_then(|values| values.get("slug"))
                .map(String::as_str);
            belongs(collection, root, &file.path)
                && id(collection, &file.path, own) == new
                && !goes_along(&file.path)
        })
    })
}

/// `name.md`, else `name-2.md`, `name-3.md`, ... until it isn't taken.
pub fn dedupe_filename(name: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_string();
    }
    let (stem, extension) = match name.rfind('.').filter(|dot| *dot > 0) {
        Some(dot) => name.split_at(dot),
        None => (name, ""),
    };
    (2..)
        .map(|index| format!("{stem}-{index}{extension}"))
        .find(|candidate| !taken(candidate))
        .unwrap_or_default()
}

fn taken(group: &FileGroup) -> HashSet<&str> {
    group.files.iter().map(|file| file.name.as_str()).collect()
}

/// The frontmatter format for a new file in `dir`: the one the site is set to,
/// else the one most of its collection's files use, or its folder's outside
/// one, else the framework's usual one. Blocks.
pub fn new_file_format(root: &str, dir: &str, config: &SiteConfig) -> FrontmatterFormat {
    match match_collection_for_dir(config, root, dir) {
        Some(entry) => collection_format(root, entry, config),
        None => config
            .frontmatter
            .or_else(|| posto_backend::fs::frontmatter_format(dir, |_| true))
            .or(config.usual_frontmatter)
            .unwrap_or_default(),
    }
}

/// [`new_file_format`] for a known collection. Blocks.
pub fn collection_format(root: &str, entry: &Collection, config: &SiteConfig) -> FrontmatterFormat {
    let in_files = || {
        let folder = format!("{root}/{}", collection_folder(entry)?);
        posto_backend::fs::frontmatter_format(&folder, |path| belongs(entry, root, path))
    };
    let found = config.frontmatter.or_else(in_files);
    found.or(config.usual_frontmatter).unwrap_or_default()
}

fn untitled(group: &FileGroup, format: FrontmatterFormat) -> NewFile {
    let taken = taken(group);
    let name = dedupe_filename("untitled.md", |name| taken.contains(name));
    let mut file = ParsedFile::with_format(format, "");
    file.doc
        .set(&["title".into()], &"Untitled".into(), SetOptions::default());
    NewFile {
        path: format!("{}/{name}", group.path),
        content: serialize_file(&file),
        ..NewFile::default()
    }
}

/// The path and content for a new file in a sidebar folder. In a
/// collection the name comes from its template over the values a new entry
/// starts with ([`new_entry_values`]), and the content carries those.
/// Elsewhere it's `untitled.md` titled "Untitled". A framework or site with a
/// template for new entries decides what's in it.
pub fn build_new_file(
    site: NewFileSite,
    group: &FileGroup,
    format: FrontmatterFormat,
) -> Result<NewFile, String> {
    let entry = match_collection_for_dir(site.config, site.root, &group.path);
    let Some(entry) = entry else {
        return Ok(untitled(group, format));
    };
    let now = site.adapter.now(site.root, site.io);
    let values = new_entry_values_at(now, entry_filename_pattern(entry), entry);
    let file = new_entry_file(site, entry, group, &values, format);
    // Only `.posto` gives a collection without a schema of its own defaults.
    let defaults = entry.fields.iter().filter(|field| field.default.is_some());
    let defaults: HashSet<_> = defaults.map(|field| field.name.as_str()).collect();
    start_entry(site, entry, file, &values, format, |name, current| {
        defaults.contains(name) && current.is_none()
    })
}

/// The entry with values that the user filled in, all of which count.
pub fn build_filled_file(
    site: NewFileSite,
    entry: &Collection,
    group: &FileGroup,
    values: &Map<String, Value>,
    format: FrontmatterFormat,
) -> Result<NewFile, String> {
    let file = new_entry_file(site, entry, group, values, format);
    start_entry(site, entry, file, values, format, |_, _| true)
}

/// Written like form edits, so date-typed schemas (Astro's `z.date()`) read a
/// real date.
fn set_fields(file: &mut ParsedFile, fields: &[Field], values: &Map<String, Value>) {
    for field in fields {
        let value = values.get(&field.name);
        if let Some(value) = value.and_then(|value| writable(field, value, file.doc.format())) {
            let path = [field.name.as_str().into()];
            file.doc.set_field(&path, field, &value);
        }
    }
}

/// Starts an entry with what the framework has for it, if anything. `counts`
/// says whether one of our values goes over what that has for the field.
fn start_entry(
    site: NewFileSite,
    entry: &Collection,
    file: NewFile,
    values: &Map<String, Value>,
    format: FrontmatterFormat,
    counts: impl Fn(&str, Option<&Value>) -> bool,
) -> Result<NewFile, String> {
    let in_site = |path: &str| format!("{}/{path}", site.root);
    let relative = file.path.strip_prefix(&format!("{}/", site.root));
    let starting = site.adapter.starting_content(
        &NewEntry {
            root: site.root,
            config: site.config,
            collection: Some(entry),
            path: relative.unwrap_or(&file.path),
            values,
            format,
            now: site.adapter.now(site.root, site.io),
        },
        site.io,
    )?;
    let Some(starting) = starting else {
        return Ok(file);
    };
    let mut parsed = parse_file(&starting.content);
    // What `.posto` says of the format counts for templates too.
    let set = site.config.frontmatter;
    if let Some(format) = set.filter(|_| parsed.had_frontmatter && parsed.error.is_none()) {
        if parsed.doc.format() != ParsedFile::with_format(format, "").doc.format() {
            let mut written = ParsedFile::with_format(format, parsed.body.clone());
            let own = parsed.doc.plain_values();
            let mut fields = fields_in(&entry.fields, &own);
            fields.sort_by_key(|field| own.keys().position(|key| *key == field.name));
            set_fields(&mut written, &fields, &own);
            parsed = written;
        }
    }
    let mut changed = set.is_some();
    if parsed.error.is_none() {
        let own = parsed.doc.plain_values();
        let mut fields = fields_in(&entry.fields, values);
        fields.retain(|field| {
            field.name != "body"
                && values.contains_key(&field.name)
                && counts(&field.name, own.get(&field.name))
        });
        changed |= !fields.is_empty();
        set_fields(&mut parsed, &fields, values);
    }
    let files = starting.files.iter();
    Ok(NewFile {
        content: match changed {
            true => serialize_file(&parsed),
            false => starting.content,
        },
        files: files
            .map(|(from, to)| (in_site(from), in_site(to)))
            .collect(),
        notices: starting.notices,
        ..file
    })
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
    site: NewFileSite,
    entry: &Collection,
    group: &FileGroup,
    values: &Map<String, Value>,
    format: FrontmatterFormat,
) -> NewFile {
    static EXTENSION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\.([a-z0-9]+)\s*$").expect("extension pattern"));
    let pattern = entry_filename_pattern(entry);
    let dates = date_tokens(site.adapter.now(site.root, site.io));
    let generated = generate_filename(pattern, entry, values, Some(&dates));
    let generated = crate::date_values::js_trim(&generated);
    // A template over empty fields can expand to "", "/" or a bare ".mdx",
    // which the sidebar would hide as a dotfile. Those become an always
    // visible `untitled.<ext>`.
    let bundle = bundle_pattern(pattern, entry.index());
    let named = match bundle {
        Some((_, file)) => generated.strip_suffix(&format!("/{file}")).unwrap_or(""),
        None => generated,
    };
    let usable = !named.is_empty() && !named.contains('/') && !named.starts_with('.');
    let extension = EXTENSION
        .captures(pattern)
        .map(|found| found[1].to_string())
        .or_else(|| collection_extension(entry))
        .unwrap_or_else(|| "md".to_string());
    let name = match (usable, bundle) {
        (true, _) => named.to_string(),
        (false, Some(_)) => "untitled".to_string(),
        (false, None) => format!("untitled.{extension}"),
    };
    let mut taken = taken(group);
    // A folder and a file of one name would be the same page.
    let files: Vec<String>;
    if matches!(entry.layout, Some(EntryLayout::Bundle | EntryLayout::Mixed)) {
        let stems: Vec<_> = taken.iter().map(|name| stem(name)).collect();
        match bundle {
            Some(_) => taken.extend(stems),
            None => {
                let named = stems.iter().map(|stem| format!("{stem}.{extension}"));
                files = named.collect();
                taken = files.iter().map(String::as_str).collect();
            }
        }
    }
    let in_bundle = |name: &str| match bundle {
        Some((_, file)) => format!("{name}/{file}"),
        None => name.to_string(),
    };
    let slug = own_slug(values);
    let slug = slug.as_deref();
    let others = LazyCell::new(|| with_slugs(site, entry, group));
    let name = dedupe_filename(&name, |name| {
        let to = format!("{}/{}", group.path, in_bundle(name));
        let place = (site.root, site.config);
        let same = || same_entry(place, site.adapter, None, &to, slug, others.iter());
        taken.contains(name) || same().is_some()
    });
    entry_at(entry, group, in_bundle(&name), values, format)
}

/// The entries in a folder, with the IDs that they give themselves.
fn with_slugs(site: NewFileSite, entry: &Collection, group: &FileGroup) -> Vec<FileEntry> {
    let files = group.files.iter();
    let files = files.filter(|file| {
        site.adapter.capabilities().entry_ids.is_some()
            && belongs(entry, site.root, &file.path)
            && can_have_frontmatter(&file.path)
    });
    let with_slug = files.map(|file| {
        let read = site.io.front_matter(&file.path);
        let scalars = read.map(|read| read.scalars.iter().cloned().collect());
        FileEntry {
            frontmatter: scalars,
            ..file.clone()
        }
    });
    let others = group
        .files
        .iter()
        .filter(|file| !can_have_frontmatter(&file.path));
    with_slug.chain(others.cloned()).collect()
}

/// `trip` of `trip.fr.md`, and of the folder `trip`.
fn stem(name: &str) -> &str {
    name.split_once('.')
        .map_or(name, |(stem, _)| if stem.is_empty() { name } else { stem })
}

fn entry_at(
    entry: &Collection,
    group: &FileGroup,
    name: String,
    values: &Map<String, Value>,
    format: FrontmatterFormat,
) -> NewFile {
    let mut file = ParsedFile::with_format(format, "");
    let mut fields: Vec<Field> = frontmatter_fields(entry).into_iter().cloned().collect();
    if fields.is_empty() {
        // Without a schema, whatever there is.
        fields = infer_fields(values);
    }
    if can_have_frontmatter(&name) {
        set_fields(&mut file, &fields, values);
    }
    NewFile {
        path: format!("{}/{name}", group.path),
        content: serialize_file(&file),
        ..NewFile::default()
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
    let name = path.rsplit('/').next().unwrap_or(path);
    if entry.kind != EntryType::Collection || config.layout.is_section_page(name) {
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
    let name = template_name(root, path, entry, pattern, &parsed.doc.plain_values())?;
    Some(EntryName::of(root, path, Some(entry)).renamed(&name))
}

/// The name a template gives an entry with these values: its folder's when
/// the entry is a folder. `None` when it's right, or can't be told.
pub fn template_name(
    root: &str,
    path: &str,
    entry: &Collection,
    pattern: &str,
    values: &Map<String, Value>,
) -> Option<String> {
    let current = EntryName::of(root, path, Some(entry));
    match current.is_folder() {
        true => renamed_folder(pattern, entry, values, current.name),
        false => renamed_filename(pattern, entry, values, current.name),
    }
}

/// What an entry is called on disk: its file, or the folder that is all of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryName<'a> {
    /// The folder the entry is in, with a slash.
    parent: &'a str,
    pub name: &'a str,
    /// For a folder, the slash and the entry's file.
    file: &'a str,
}

impl<'a> EntryName<'a> {
    pub fn of(root: &str, path: &'a str, entry: Option<&Collection>) -> Self {
        let relative = path
            .strip_prefix(root)
            .and_then(|path| path.strip_prefix('/'));
        let folder = entry
            .zip(relative)
            .and_then(|(entry, path)| bundle_folder(entry, path));
        let end = match folder.zip(relative) {
            Some((folder, relative)) => path.len() - relative.len() + folder.len(),
            None => path.len(),
        };
        let start = path[..end].rfind('/').map_or(0, |slash| slash + 1);
        Self {
            parent: &path[..start],
            name: &path[start..end],
            file: &path[end..],
        }
    }

    pub fn is_folder(&self) -> bool {
        !self.file.is_empty()
    }

    /// The folder that is all of the entry.
    pub fn folder(&self) -> Option<String> {
        self.is_folder()
            .then(|| format!("{}{}", self.parent, self.name))
    }

    /// The path of the entry's file under another name.
    pub fn renamed(&self, name: &str) -> String {
        format!("{}{name}{}", self.parent, self.file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_core::project::adapter::StartingContent;
    use posto_core::project::generic::GENERIC_ADAPTER;
    use posto_core::FileEntry;
    use serde_json::json;

    fn config(entry: Value) -> SiteConfig {
        serde_json::from_value(json!({"media": [], "content": [entry]})).expect("config")
    }

    fn site(config: &SiteConfig) -> NewFileSite<'_> {
        NewFileSite {
            root: "/site",
            config,
            adapter: &GENERIC_ADAPTER,
            io: &posto_backend::NativeIo,
        }
    }

    fn build(group: &FileGroup, config: &SiteConfig) -> NewFile {
        build_new_file(site(config), group, FrontmatterFormat::Yaml).expect("built")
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
        let dedupe = |name| dedupe_filename(name, |name| taken.contains(name));
        assert_eq!(dedupe("untitled.md"), "untitled-3.md");
        assert_eq!(dedupe("README"), "README-2");
        assert_eq!(dedupe("other.md"), "other.md");
    }

    #[test]
    fn folders_without_a_schema_get_an_untitled_markdown_file() {
        let created = build(
            &group("/site/notes", &["untitled.md"]),
            &SiteConfig::default(),
        );
        assert_eq!(
            created,
            NewFile {
                path: "/site/notes/untitled-2.md".into(),
                content: "---\ntitle: \"Untitled\"\n---\n".into(),
                ..NewFile::default()
            }
        );
    }

    #[test]
    fn collection_files_are_named_from_their_template() {
        let config = config(json!({
            "name": "posts", "type": "collection", "path": "posts", "filename": "{primary}.md",
            "fields": [{"name": "title", "type": "string"}, {"name": "draft", "type": "boolean", "default": true}]
        }));
        let created = build(&group("/site/posts", &["untitled.md"]), &config);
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

        // Whoever says so for the site means its new files, whatever the
        // others have.
        let set = SiteConfig {
            frontmatter: Some(FrontmatterFormat::Json),
            ..config.clone()
        };
        for dir in ["posts/one", "notes", "empty"] {
            let format = new_file_format(&root, &format!("{root}/{dir}"), &set);
            assert_eq!(format, FrontmatterFormat::Json);
        }

        let values =
            json!({ "title": "Hi", "date": "2024-02-01", "seo": { "until": "2025-01-01" } });
        let build = |format| {
            new_entry_file(
                site(&config),
                &config.content[0],
                &group(&format!("{root}/posts"), &[]),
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
            let created = build(&group("/site/posts", &[]), &config);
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
        let created = new_entry_file(
            site(&config),
            &config.content[0],
            &group("/site/posts", &[]),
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

    #[test]
    fn a_collection_without_a_schema_still_names_its_files() {
        let config = config(json!({
            "name": "notes", "type": "collection", "path": "notes", "filename": "{fields.title|slug}.md",
            "fields": []
        }));
        let created = build(&group("/site/notes", &[]), &config);
        assert_eq!(created.path, "/site/notes/untitled.md");
        assert_eq!(created.content, "---\ntitle: \"Untitled\"\n---\n");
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

    #[test]
    fn new_entries_can_be_folders() {
        let collection = |fallback: &str| {
            config(json!({
                "name": "posts", "type": "collection", "path": "posts", "layout": "mixed",
                "filenameFallback": fallback, "fields": [{"name": "title", "type": "string"}]
            }))
        };
        let path = |fallback: &str, names: &[&str]| {
            build(&group("/site/posts", names), &collection(fallback)).path
        };
        let bundle = "{primary}/index.md";
        assert_eq!(path(bundle, &[]), "/site/posts/untitled/index.md");
        // A file of that name would be the same page as the folder.
        assert_eq!(
            path(bundle, &["untitled.fr.md", "untitled-2"]),
            "/site/posts/untitled-3/index.md"
        );
        assert_eq!(
            path("{primary}.md", &["untitled"]),
            "/site/posts/untitled-2.md"
        );
        assert_eq!(
            path("{fields.missing}/index.md", &[]),
            "/site/posts/untitled/index.md"
        );
    }

    #[test]
    fn templates_rename_the_folder_of_an_entry() {
        for template in ["{fields.title|slug}.md", "{fields.title|slug}/index.md"] {
            let mut config = config(json!({
                "name": "posts", "type": "collection", "path": "posts", "layout": "mixed",
                "filename": template, "fields": [{"name": "title", "type": "string"}]
            }));
            config.layout.section_pages = true;
            let content = "---\ntitle: Hello World\n---\n";
            for (from, to) in [
                ("untitled/index.md", Some("hello-world/index.md")),
                ("untitled/index.fr.md", Some("hello-world/index.fr.md")),
                ("2024/untitled/index.md", Some("2024/hello-world/index.md")),
                ("hello-world/index.md", None),
                ("untitled.md", Some("hello-world.md")),
                ("_index.md", None),
            ] {
                let path = format!("/site/posts/{from}");
                let renamed = rename_target_for_content("/site", &path, content, &config);
                let to = to.map(|to| format!("/site/posts/{to}"));
                assert_eq!(renamed, to, "{template} {from}");
            }
        }
    }

    /// An adapter whose site has a template for new entries.
    struct Templated(&'static str);

    impl ProjectAdapter for Templated {
        fn output_paths(&self, _: &str, _: &dyn ProjectIo) -> Vec<String> {
            Vec::new()
        }
        fn starting_content(
            &self,
            entry: &NewEntry,
            _: &dyn ProjectIo,
        ) -> Result<Option<StartingContent>, String> {
            assert_eq!(entry.path, "posts/untitled.md");
            Ok(Some(StartingContent {
                content: self.0.into(),
                files: vec![("templates/a.jpg".into(), "posts/a.jpg".into())],
                notices: vec!["Something was left out.".into()],
            }))
        }
        fn kind(&self) -> posto_core::project::detect::ProjectType {
            GENERIC_ADAPTER.kind()
        }
        fn layout(
            &self,
            root: &str,
            io: &dyn ProjectIo,
        ) -> posto_core::project::layout::SiteLayout {
            GENERIC_ADAPTER.layout(root, io)
        }
        fn markers(&self) -> Vec<posto_core::project::detect::Marker> {
            Vec::new()
        }
        fn body_syntax(
            &self,
            path: &str,
            shortcodes: &std::sync::Arc<posto_core::shortcodes::Shortcodes>,
        ) -> posto_core::BodySyntax {
            GENERIC_ADAPTER.body_syntax(path, shortcodes)
        }
        fn invalidations(
            &self,
            _: Option<&SiteConfig>,
        ) -> Vec<posto_core::project::adapter::InvalidationRule> {
            Vec::new()
        }
        fn file_routes(
            &self,
            _: &posto_core::project::routes::SiteFiles,
        ) -> Vec<posto_core::project::routes::FileRoute> {
            Vec::new()
        }
        fn dev_server(
            &self,
            root: &str,
            io: &dyn ProjectIo,
        ) -> Result<posto_core::project::dev_server::FrameworkServer, String> {
            GENERIC_ADAPTER.dev_server(root, io)
        }
    }

    /// Jekyll leaves out a post from tomorrow.
    #[test]
    fn a_new_post_has_the_day_that_it_is_for_the_site() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().to_string_lossy().into_owned();
        // At any time, it's a later day in the first than in the second.
        for (zone, hours) in [("Pacific/Kiritimati", 14), ("Pacific/Niue", -11)] {
            std::fs::write(
                dir.path().join("_config.yml"),
                format!("timezone: {zone}\n"),
            )
            .expect("written");
            let config = config(json!({
                "name": "posts", "type": "collection", "path": "_posts",
                "filename": "{year}-{month}-{day}-{primary}.md",
                "fields": [{"name": "title", "type": "string"},
                           {"name": "date", "type": "date", "required": true}]
            }));
            let site = NewFileSite {
                root: &root,
                config: &config,
                adapter: &posto_core::project::jekyll::JEKYLL_ADAPTER,
                io: &posto_backend::NativeIo,
            };
            let day = || {
                let now = chrono::Utc::now() + chrono::Duration::hours(hours);
                now.format("%Y-%m-%d").to_string()
            };
            let before = day();
            let group = group(&format!("{root}/_posts"), &[]);
            let created = build_new_file(site, &group, FrontmatterFormat::Yaml).expect("built");
            // Midnight can come in between.
            let is_day = |day: &str| {
                created.path == format!("{root}/_posts/{day}-untitled.md")
                    && created.content.contains(&format!("date: {day}\n"))
            };
            assert!(is_day(&before) || is_day(&day()), "{zone}: {created:?}");
        }
    }

    #[test]
    fn a_sites_own_template_starts_new_entries() {
        const TEMPLATE: &str = "+++\n# About\ntitle = 'From the template'\n+++\nText\n";
        let mut config = config(json!({
            "name": "posts", "type": "collection", "path": "posts", "filenameFallback": "{primary}.md",
            "fields": [
                {"name": "title", "type": "string", "options": {"inferred": true}},
                {"name": "status", "type": "string", "default": "new"}
            ]
        }));
        let build = |config: &SiteConfig, values: Option<Value>| {
            let site = NewFileSite {
                root: "/site",
                config,
                adapter: &Templated(TEMPLATE),
                io: &posto_backend::NativeIo,
            };
            let group = group("/site/posts", &[]);
            let format = FrontmatterFormat::Yaml;
            match values {
                None => build_new_file(site, &group, format),
                Some(values) => {
                    let values = values.as_object().expect("values");
                    // The name comes from the title, which the adapter checks.
                    build_filled_file(site, &config.content[0], &group, values, format)
                }
            }
            .expect("built")
        };
        let created = build(&config, None);
        assert_eq!(
            created.content,
            "+++\n# About\ntitle = 'From the template'\nstatus = \"new\"\n+++\nText\n"
        );
        assert_eq!(
            created.files,
            [("/site/templates/a.jpg".into(), "/site/posts/a.jpg".into())]
        );
        assert_eq!(created.notices, ["Something was left out."]);

        let filled = build(&config, Some(json!({ "title": "Untitled" })));
        assert_eq!(
            filled.content,
            "+++\n# About\ntitle = \"Untitled\"\n+++\nText\n"
        );

        // What `.posto` says of the format goes for templates too.
        config.frontmatter = Some(FrontmatterFormat::Yaml);
        assert_eq!(
            build(&config, None).content,
            "---\ntitle: \"From the template\"\nstatus: \"new\"\n---\nText\n"
        );
    }
}
