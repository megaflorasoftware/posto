//! What the adapters of frameworks without schemas have in common: a
//! collection's fields and file names follow from the entries it has.

use crate::frontmatter::{serialize_file, ParsedFile, SetOptions};
use crate::paths::name_of;
use crate::project::adapter::DerivedConfig;
use crate::project::content_source::{NewEntry, StartingContent};
use crate::project::data_document::{
    collection_entries, data_document_format, is_positional, parse_data_document,
};
use crate::project::data_files::DATA_EXTENSIONS;
use crate::schema::inherited::for_file;
use crate::schema::matching::{belongs, collection_folder, listed_types};
use crate::schema::usage::{day_of, read_for_days, sample, FieldUsage};
use crate::types::{
    Collection, Diagnostic, DirFile, EntryType, Field, FieldOptions, InheritedValues, ListOption,
    ProjectIo, SiteConfig,
};
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

/// The files of a collection, by their paths in the site, and what's in their
/// frontmatter.
#[derive(Default)]
pub(crate) struct Entries {
    pub paths: Vec<String>,
    pub usage: FieldUsage,
}

impl Entries {
    pub fn read(root: &str, paths: Vec<String>, io: &dyn ProjectIo) -> Self {
        let mut usage = FieldUsage::default();
        let front = |path: &str| io.front_matter(&format!("{root}/{path}"));
        for path in sample(&paths, |path| day_of(path, || front(path))) {
            if let Some(found) = front(path) {
                usage.add(&found.values);
            }
        }
        Self { paths, usage }
    }

    /// [`Entries::read`], where nothing has read all of the entries yet.
    pub fn read_first(root: &str, paths: Vec<String>, io: &dyn ProjectIo) -> Self {
        let unread = read_for_days(paths.iter().map(String::as_str)).into_iter();
        let unread: Vec<_> = unread.map(|path| format!("{root}/{path}")).collect();
        io.prepare_front_matter(&unread);
        Self::read(root, paths, io)
    }

    /// The fields that entries are always offered, then those they have, then
    /// what they inherit and what they can also have. `known` is what the
    /// framework says of a name.
    pub fn fields(
        &mut self,
        offered: &[&str],
        also: &[&str],
        inherited: &[InheritedValues],
        known: &dyn Fn(&str) -> Option<Field>,
    ) -> Vec<Field> {
        let names = offered.iter().map(|name| (name.to_string(), Value::Null));
        self.usage.add_template(&names.collect());
        let mut fields = self.usage.fields(known);
        let mut others = FieldUsage::default();
        for given in inherited {
            let values = given.values.iter().filter(|(name, value)| {
                // Text that only the folder has is mostly for its own page.
                let settable = value.is_boolean() || known(name).is_some();
                settable && !fields.iter().any(|field| field.name == **name)
            });
            let values = values.map(|(name, value)| (name.clone(), value.clone()));
            others.add_template(&values.collect());
        }
        let also = also
            .iter()
            .filter(|name| !fields.iter().any(|field| field.name == **name));
        others.add_template(&also.map(|name| (name.to_string(), Value::Null)).collect());
        fields.extend(others.fields(known));
        for field in &mut fields {
            let Some(known) = known(&field.name) else {
                continue;
            };
            // `layout: false` is for a page without one.
            if field.kind == "boolean" && known.kind == "string" {
                field.kind = known.kind;
                field.options.suggestions = known.options.suggestions;
            } else if known.is_list() && known.kind == field.kind {
                // One tag can be written without a list, but a page can have
                // more.
                field.list = known.list;
                field.options.suggestions = known.options.suggestions;
            }
        }
        let place = |field: &Field| {
            let mut offered = offered.iter();
            let place = offered.position(|name| *name == field.name);
            place.unwrap_or(usize::MAX)
        };
        fields.sort_by_key(place);
        fields
    }

    /// The template for the names of new entries: with a date where most have
    /// one, and the type that most Markdown files have.
    pub fn filename(&self, dated: bool) -> String {
        let mut types: BTreeMap<&str, usize> = BTreeMap::new();
        for path in &self.paths {
            let extension = path
                .rsplit_once('.')
                .map_or("md", |(_, extension)| extension);
            if is_markdown(extension) {
                *types.entry(extension).or_default() += 1;
            }
        }
        let most = types.into_iter().max_by_key(|(_, count)| *count);
        let extension = most.map_or("md", |(extension, _)| extension);
        let with_date = self
            .paths
            .iter()
            .filter(|path| date_of(name_of(path)).is_some());
        if dated || with_date.count() * 2 > self.paths.len() {
            format!("{DATED}{{primary}}.{extension}")
        } else {
            format!("{{primary}}.{extension}")
        }
    }
}

/// How a name with a date starts in a filename template.
pub(crate) const DATED: &str = "{year}-{month}-{day}-";

fn is_markdown(extension: &str) -> bool {
    matches!(extension, "md" | "markdown")
}

/// The date that a file's name starts with, and the `-` after it.
pub(crate) fn date_of(name: &str) -> Option<&str> {
    static DATED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\d{4}-\d{1,2}-\d{1,2}-").expect("dated name"));
    DATED.find(name).map(|found| found.as_str())
}

/// The name for an entry that's called something else, with the date that the
/// file or folder at `path` has in its own.
pub(crate) fn keeping_date(path: &str, wanted: &str) -> String {
    match date_of(name_of(path)).filter(|_| date_of(wanted).is_none()) {
        Some(date) => format!("{date}{wanted}"),
        None => wanted.to_string(),
    }
}

/// The site's files with one of these extensions, by their paths in it.
pub(crate) fn site_files(
    root: &str,
    output: &[String],
    extensions: &[&str],
    io: &dyn ProjectIo,
) -> Result<Vec<String>, String> {
    let listed = io.list_dir_files_optional(root, extensions)?;
    let files = listed.into_iter().flatten().filter_map(|file| {
        let path = file.path.strip_prefix(root)?.strip_prefix('/')?;
        let written = output
            .iter()
            .any(|folder| crate::project::folders::is_within(path, folder));
        (!written).then(|| path.to_string())
    });
    Ok(files.collect())
}

pub(crate) fn field(name: &str, kind: &str) -> Field {
    Field {
        name: name.to_string(),
        kind: kind.to_string(),
        ..Field::default()
    }
}

pub(crate) fn described(field: Field, description: &str) -> Field {
    Field {
        description: Some(description.to_string()),
        ..field
    }
}

pub(crate) fn list(field: Field) -> Field {
    Field {
        list: Some(ListOption::Enabled(true)),
        ..field
    }
}

/// Text for which the site has these values already.
pub(crate) fn suggesting(field: Field, values: Vec<String>) -> Field {
    Field {
        options: FieldOptions {
            suggestions: (!values.is_empty()).then_some(values),
            ..field.options
        },
        ..field
    }
}

/// Without repeating any.
pub(crate) fn merged(lists: impl IntoIterator<Item = Vec<String>>) -> Vec<String> {
    let mut seen = HashSet::new();
    let all = lists.into_iter().flatten();
    all.filter(|value| seen.insert(value.clone())).collect()
}

/// The config of a site whose collections all follow from its folders.
pub(crate) fn derived(
    mut content: Vec<Collection>,
    diagnostics: Vec<Diagnostic>,
) -> Option<DerivedConfig> {
    for collection in &mut content {
        collection.guessed = Some(true);
    }
    let config = SiteConfig {
        content,
        ..SiteConfig::default()
    };
    let says_anything = !config.content.is_empty() || !diagnostics.is_empty();
    says_anything.then_some(DerivedConfig {
        config,
        diagnostics,
    })
}

/// Adds collections under names that aren't taken: a data file can be called
/// what a folder is.
pub(crate) fn add_apart(content: &mut Vec<Collection>, more: Vec<Collection>, suffix: &str) {
    for mut collection in more {
        while content.iter().any(|known| known.name == collection.name) {
            collection.name = format!("{}-{suffix}", collection.name);
        }
        content.push(collection);
    }
}

/// What a reference to an entry of the collection can be: the keys of a data
/// file, or the names of files.
fn entry_names(
    root: &str,
    collection: &Collection,
    files: &[String],
    io: &dyn ProjectIo,
) -> HashSet<String> {
    let Some(data_file) = &collection.data_file else {
        let own = files
            .iter()
            .filter(|path| belongs(collection, root, &format!("{root}/{path}")));
        let names = own.filter_map(|path| name_of(path).rsplit_once('.'));
        let names: HashSet<_> = names.map(|(name, _)| name.to_string()).collect();
        return match names.is_empty() {
            true => data_names(root, collection, io),
            false => names,
        };
    };
    let source = io.read_text_file_optional(&format!("{root}/{}", data_file.path));
    let (Ok(Some(source)), Some(format)) = (source, data_document_format(&data_file.path)) else {
        return HashSet::new();
    };
    let entries = collection_entries(collection, &parse_data_document(&source, format));
    entries.into_iter().map(|entry| entry.id).collect()
}

/// The names of a collection's data files, which aren't among a site's texts.
fn data_names(root: &str, collection: &Collection, io: &dyn ProjectIo) -> HashSet<String> {
    let folder = format!("{root}/{}", collection.path);
    let listed = io.list_dir_files_optional(folder.trim_end_matches('/'), &DATA_EXTENSIONS);
    let listed = listed.ok().flatten().unwrap_or_default().into_iter();
    let own = listed.filter(|file| belongs(collection, root, &file.path));
    let names = own.filter_map(|file| Some(file.name.rsplit_once('.')?.0.to_string()));
    names.collect()
}

/// Turns `author` and `authors` into references where there's a collection of
/// authors and every value in use is one of them. `certain` has the names for
/// which the site's theme says so.
pub(crate) fn link_references(
    root: &str,
    content: &mut [Collection],
    files: &[String],
    certain: &[&str],
    io: &dyn ProjectIo,
) {
    let targets: Vec<_> = content
        .iter()
        .filter(|entry| entry.kind == EntryType::Collection && !is_positional(entry))
        .map(|entry| (entry.name.clone(), entry.data_file.is_some()))
        .collect();
    let mut names: BTreeMap<String, HashSet<String>> = BTreeMap::new();
    let mut links = Vec::new();
    for (at, collection) in content.iter().enumerate() {
        for (number, field) in collection.fields.iter().enumerate() {
            let target = targets.iter().find(|(name, _)| {
                *name == field.name || name.strip_suffix('s') == Some(&field.name)
            });
            let Some((target, in_data)) = target.filter(|(name, _)| *name != collection.name)
            else {
                continue;
            };
            let known = names.entry(target.clone()).or_insert_with(|| {
                let found = content.iter().find(|entry| entry.name == *target);
                found.map_or_else(HashSet::new, |found| entry_names(root, found, files, io))
            });
            let used = field.options.suggestions.as_deref().unwrap_or_default();
            let sure = match used {
                [] => certain.contains(&field.name.as_str()) && !known.is_empty(),
                used => used.iter().all(|value| known.contains(value)),
            };
            if field.kind == "string" && sure {
                links.push((at, number, target.clone(), *in_data));
            }
        }
    }
    for (at, number, target, in_data) in links {
        let field = &mut content[at].fields[number];
        field.kind = "reference".into();
        field.options.suggestions = None;
        field.options.collection = Some(target);
        field.options.value = (!in_data).then(|| "{filename}".to_string());
    }
}

/// A new entry with those of these values that most of its siblings have in
/// their own frontmatter. Without them, a post can end up without its layout,
/// or out of the list of posts.
pub(crate) fn like_siblings(
    entry: &NewEntry,
    names: &[&str],
    io: &dyn ProjectIo,
) -> Result<Map<String, Value>, String> {
    let Some(collection) = entry.collection else {
        return Ok(Map::new());
    };
    let folder = collection_folder(collection).unwrap_or_default();
    let folder = format!("{}/{folder}", entry.root);
    let types = listed_types(collection);
    let types: Vec<&str> = types.iter().map(String::as_str).collect();
    let listed = io.list_dir_files_optional(folder.trim_end_matches('/'), &types)?;
    let siblings: Vec<_> = listed
        .into_iter()
        .flatten()
        .filter(|file| belongs(collection, entry.root, &file.path))
        // The folder's own page isn't like those in it.
        .filter(|file| {
            let own = file.path.strip_prefix(folder.trim_end_matches('/'));
            let own = own.and_then(|own| own.strip_prefix('/'));
            !own.is_some_and(|own| collection.is_index(own))
        })
        .collect();
    let day = |file: &DirFile| {
        let path = file.path.strip_prefix(entry.root).unwrap_or(&file.path);
        day_of(path, || io.front_matter(&file.path))
    };
    let siblings: Vec<_> = sample(&siblings, day)
        .into_iter()
        .filter_map(|file| io.front_matter(&file.path))
        .collect();
    let is_most = |count: usize| count > 0 && count * 5 >= siblings.len() * 4;
    let mut shared = Map::new();
    for name in names {
        // Of a list, those that most have.
        let lists = siblings
            .iter()
            .filter_map(|found| found.values.get(*name)?.as_array());
        let mut items: Vec<(&Value, usize)> = Vec::new();
        for item in lists.flatten() {
            match items.iter_mut().find(|(known, _)| *known == item) {
                Some((_, count)) => *count += 1,
                None => items.push((item, 1)),
            }
        }
        items.retain(|(_, count)| is_most(*count));
        if !items.is_empty() {
            let items = items.into_iter().map(|(item, _)| item.clone());
            shared.insert(name.to_string(), Value::Array(items.collect()));
            continue;
        }
        let mut counts: Vec<(&Value, usize)> = Vec::new();
        for value in siblings.iter().filter_map(|found| found.values.get(*name)) {
            match counts.iter_mut().find(|(known, _)| *known == value) {
                Some((_, count)) => *count += 1,
                None => counts.push((value, 1)),
            }
        }
        let with_any = counts.iter().map(|(_, count)| count).sum();
        let most = counts.into_iter().max_by_key(|(_, count)| *count);
        let most = most.filter(|(value, count)| {
            // Any of their layouts is better than none.
            let enough = if *name == "layout" { with_any } else { *count };
            is_most(enough) && !value.is_array()
        });
        if let Some((value, _)) = most {
            shared.insert(name.to_string(), value.clone());
        }
    }
    // Templates can count on what every entry has, and stop the build without.
    for name in ["description", "excerpt"] {
        let mut all = siblings.iter().map(|found| found.values.get(name));
        if !siblings.is_empty() && all.all(|value| value.is_some_and(Value::is_string)) {
            shared.insert(name.to_string(), "".into());
        }
    }
    // Without a date, it would be the one on which the site is built.
    let dated = siblings
        .iter()
        .filter(|found| found.values.contains_key("date"));
    if is_most(dated.count()) && date_of(name_of(entry.path)).is_none() {
        let today = entry.now.format("%Y-%m-%d").to_string();
        shared.insert("date".into(), today.into());
    }
    let here = for_file(
        collection,
        entry.root,
        &format!("{}/{}", entry.root, entry.path),
    );
    shared.retain(|name, value| {
        let given = here.fields.iter().find(|field| field.name == *name);
        let given = given.and_then(|field| field.options.inherited.as_ref()?.value.clone());
        given.as_ref() != Some(value)
    });
    Ok(shared)
}

/// The start of a file with the entry's own values, then these.
pub(crate) fn starting_with(entry: &NewEntry, more: &Map<String, Value>) -> StartingContent {
    let mut file = ParsedFile::at(entry.path, entry.format);
    let more = more
        .iter()
        .filter(|(name, _)| !entry.values.contains_key(*name));
    for (name, value) in entry.values.iter().chain(more) {
        let path = [name.as_str().into()];
        let kind = if name == "date" { "date" } else { "string" };
        match value {
            Value::String(_) => file.doc.set_field(&path, &field(name, kind), value),
            value => file.doc.set(&path, value, SetOptions::default()),
        }
    }
    StartingContent {
        content: serialize_file(&file),
        ..StartingContent::default()
    }
}
