//! A site's data files as collections: `_data/authors.yml` in Jekyll and
//! Eleventy, `data/authors.toml` in Hugo. A list or a map of similar records
//! has an entry for each of them, and any other record is one entry itself. A
//! folder with a file for each of several records is one collection.

use crate::frontmatter::FrontMatter;
use crate::paths::{capitalized, extension, joined};
use crate::posto::definition::data_format;
use crate::project::data_document::{
    data_document_entries, data_document_format, goes_by_place, parse_data_document,
    ParsedDataDocument,
};
use crate::schema::usage::{sample, FieldUsage};
use crate::types::{Collection, DataFile, DirFile, EntryType, ProjectIo};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

pub const DATA_EXTENSIONS: [&str; 4] = ["yml", "yaml", "json", "toml"];

/// A folder in the data folder with more files than this has too many for a
/// collection each to say anything.
const FILES_TO_NAME: usize = 12;

/// How many files alike a folder needs to be one collection. Two can be alike
/// by chance, such as a header and a footer.
const FILES_ALIKE: usize = 3;

/// A collection for each data file in `folder`, which is relative to the site.
/// Their fields are left to be inferred.
pub fn data_collections(
    root: &str,
    folder: &str,
    io: &dyn ProjectIo,
) -> Result<Vec<Collection>, String> {
    let base = format!("{root}/{folder}");
    let base = base.trim_end_matches('/');
    let listed = io.list_dir_files_optional(base, &DATA_EXTENSIONS)?;
    let mut files: Vec<(DirFile, String)> = listed
        .into_iter()
        .flatten()
        .filter_map(|file| {
            let inside = file.path.strip_prefix(base)?.strip_prefix('/')?;
            let inside = inside.to_string();
            Some((file, inside))
        })
        .collect();
    files.sort_by(|(_, a), (_, b)| a.cmp(b));
    let mut in_folder: HashMap<String, usize> = HashMap::new();
    let folder_of = |inside: &str| {
        inside
            .rsplit_once('/')
            .map(|(folder, _)| folder.to_string())
    };
    for folder in files.iter().filter_map(|(_, inside)| folder_of(inside)) {
        *in_folder.entry(folder).or_default() += 1;
    }
    let mut names = HashSet::new();
    let mut collections = Vec::new();
    let mut whole: Vec<&String> = in_folder.keys().collect();
    whole.sort();
    let mut folders = Vec::new();
    for inside in whole {
        let is_in = |file: &&(DirFile, String)| folder_of(&file.1).as_ref() == Some(inside);
        let taken = files.iter().any(|(_, path)| {
            let stem = path.rsplit_once('.').map(|(stem, _)| stem);
            stem == Some(inside.as_str())
        });
        if inside.contains('/') || taken {
            continue;
        }
        let own: Vec<_> = files.iter().filter(is_in).map(|(file, _)| file).collect();
        let path = joined(folder, inside);
        if let Some(collection) = folder_collection(&path, &own, io)? {
            names.insert(inside.clone());
            folders.push(inside.clone());
            collections.push(Collection {
                name: inside.clone(),
                label: Some(capitalized(inside)),
                ..collection
            });
        }
    }
    for (file, inside) in &files {
        if folder_of(inside).is_some_and(|folder| folders.contains(&folder)) {
            continue;
        }
        let siblings = folder_of(inside).map_or(0, |folder| in_folder[&folder]);
        // Deeper down are records that something else keeps, such as comments.
        if siblings > FILES_TO_NAME || inside.matches('/').count() > 1 {
            continue;
        }
        let Some(source) = io.read_text_file_optional(&file.path)? else {
            continue;
        };
        let path = file.path.strip_prefix(root).unwrap_or(&file.path);
        let Some(mut collection) = data_collection(path.trim_start_matches('/'), &source) else {
            continue;
        };
        let (stem, extension) = inside.rsplit_once('.').unwrap_or((inside, ""));
        let name = stem.replace('/', "-");
        // `nav.json` beside `nav.yml`.
        collection.name = match names.contains(&name) {
            true => format!("{name}-{extension}"),
            false => name,
        };
        names.insert(collection.name.clone());
        collection.label = Some(capitalized(stem));
        collections.push(collection);
    }
    collections.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(collections)
}

/// The collection of a folder whose files are one record each, all of a kind.
/// `None` when they aren't, or when that can't be told.
fn folder_collection(
    path: &str,
    files: &[&DirFile],
    io: &dyn ProjectIo,
) -> Result<Option<Collection>, String> {
    if files.len() < FILES_ALIKE {
        return Ok(None);
    }
    let mut records = Vec::new();
    for file in sample(files, |_| None) {
        let Some(source) = io.read_text_file_optional(&file.path)? else {
            return Ok(None);
        };
        let found = data_collection(&file.path, &source);
        let is_record = found.is_some_and(|found| found.kind == EntryType::File);
        let front = FrontMatter::read_entry(&file.path, &source).filter(|_| is_record);
        let Some(front) = front else {
            return Ok(None);
        };
        records.push(front.values);
    }
    if !are_alike(&records.iter().collect::<Vec<_>>()) {
        return Ok(None);
    }
    let mut usage = FieldUsage::default();
    records.iter().for_each(|record| usage.add(record));
    let mut types: BTreeMap<&str, usize> = BTreeMap::new();
    for file in files {
        let extension = extension(&file.path).unwrap_or_default();
        *types.entry(extension).or_default() += 1;
    }
    let most = types.iter().rev().max_by_key(|(_, count)| **count);
    let most = most.map_or("yml", |(name, _)| *name);
    Ok(Some(Collection {
        path: path.to_string(),
        include: Some(types.keys().map(|name| format!("*.{name}")).collect()),
        filename_fallback: Some(format!("{{primary}}.{most}")),
        fields: usage.fields(&|_| None),
        ..Collection::default()
    }))
}

/// `None` for a document that has no records, or can't be read.
fn data_collection(path: &str, source: &str) -> Option<Collection> {
    let parsed = parse_data_document(source, data_document_format(path)?);
    let value = parsed.current_value()?;
    let (kind, positional) = match &value {
        Value::Array(items) => {
            let records = items.iter().filter(|item| item.is_object()).count();
            if records == 0 || records < items.len() {
                return None;
            }
            // Those with an ID go by that, if they all have one of their own.
            (EntryType::Collection, goes_by_place(&parsed) == Some(true))
        }
        Value::Object(map) if map.is_empty() => return None,
        Value::Object(map) if are_similar(map) || holds_one_list(map, &parsed) => {
            (EntryType::Collection, false)
        }
        Value::Object(_) => (EntryType::File, false),
        _ => return None,
    };
    Some(Collection {
        kind,
        path: path.to_string(),
        data_file: Some(DataFile {
            format: data_format(path)?,
            path: path.to_string(),
            positional: positional.then_some(true),
        }),
        ..Collection::default()
    })
}

/// Whether a map's values are records of one kind, as authors by their name
/// are. The parts of a site's settings are records too, but have little in
/// common.
fn are_similar(map: &Map<String, Value>) -> bool {
    let records: Option<Vec<&Map<String, Value>>> = map.values().map(Value::as_object).collect();
    records.is_some_and(|records| records.len() > 1 && are_alike(&records))
}

/// Whether records have a key in common, and most of the others with some.
fn are_alike(records: &[&Map<String, Value>]) -> bool {
    let mut uses: HashMap<&str, usize> = HashMap::new();
    for key in records.iter().flat_map(|record| record.keys()) {
        *uses.entry(key).or_default() += 1;
    }
    let everywhere = uses.values().any(|count| *count == records.len());
    everywhere
        && records.iter().all(|record| {
            let shared = record.keys().filter(|key| uses[key.as_str()] > 1).count();
            shared * 2 >= record.len()
        })
}

/// Whether there's only a list in it, with an ID for every item.
fn holds_one_list(map: &Map<String, Value>, parsed: &ParsedDataDocument) -> bool {
    let mut values = map.values();
    let (Some(Value::Array(items)), None) = (values.next(), values.next()) else {
        return false;
    };
    let entries = data_document_entries(parsed);
    let ids: HashSet<&str> = entries.iter().map(|entry| entry.id.as_str()).collect();
    !items.is_empty() && ids.len() == items.len()
}

/// The site's own config as one entry, to edit its title and other settings.
pub(crate) fn settings_file(
    root: &str,
    path: &str,
    io: &dyn ProjectIo,
) -> Result<Vec<Collection>, String> {
    let Some(source) = io.read_text_file_optional(&format!("{root}/{path}"))? else {
        return Ok(Vec::new());
    };
    let collection = data_collection(path, &source).map(|collection| Collection {
        name: "settings".into(),
        label: Some("Site settings".into()),
        kind: EntryType::File,
        ..collection
    });
    Ok(collection.into_iter().collect())
}
