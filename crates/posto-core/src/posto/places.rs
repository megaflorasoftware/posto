//! What `.posto/` says of places in a site, held against the files there: how
//! the entries of a data file are told apart, and what isn't as it says.

use super::check::Report;
use super::config::PostoConfig;
use super::definition::Place;
use crate::project::data_document::{
    collection_entries, data_document_format, goes_by_place, parse_data_document,
};
use crate::project::described::shared_routes;
use crate::project::folders::is_within;
use crate::project::routes::FileRoute;
use crate::project::Project;
use crate::schema::matching::{contested, listed_types, named_folders};
use crate::types::{
    Collection, DataFile, Diagnostic, EntryRoute, EntryType, PathKind, ProjectIo, SiteConfig,
};
use serde_json::Value;
use std::collections::HashMap;

/// Code of the diagnostic for a place that isn't there.
pub const MISSING_PLACE: &str = "missing-place";

/// Settles what depends on the files in the places that `.posto/` names, and
/// says what's wrong with those. `derived` are the framework's collections.
pub fn settle_places(
    root: &str,
    config: &mut SiteConfig,
    derived: &[Collection],
    posto: &PostoConfig,
    io: &dyn ProjectIo,
) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for (name, settings) in &posto.collections {
        let mut content = config.content.iter_mut();
        let collection = content.find(|collection| collection.name == *name);
        let (Some(place), Some(collection)) = (&settings.definition.place, collection) else {
            continue;
        };
        let mut report = Report::collection(name);
        let (path, kind) = match place {
            Place::Folder(path) => (path, PathKind::Directory),
            Place::File(path) => (path, PathKind::File),
            Place::DataFile(file) => (&file.path, PathKind::File),
        };
        let full_path = format!("{root}/{path}");
        // What can't be looked at may be there.
        if io.path_exists(full_path.trim_end_matches('/'), Some(kind)) == Ok(false) {
            let what = match kind {
                PathKind::Directory => "folder",
                PathKind::File => "file",
            };
            let reason = format!("names {path}, and the site has no such {what}");
            report.add(MISSING_PLACE, key_of(place), reason);
        } else if let Place::DataFile(file) = place {
            let of_framework = derived
                .iter()
                .any(|known| known.name == *name && known.guessed != Some(true));
            settle_entries(collection, file, &full_path, of_framework, io, &mut report);
        }
        if posto.knows_format_of(settings) {
            found.append(&mut report.found);
        }
    }
    report_shared_files(root, config, posto, io, &mut found);
    found
}

/// What `.posto/` says of the site that isn't so: folders that aren't there,
/// output that can't be, and routes that no entry can have.
pub fn check_described(
    project: &Project,
    root: &str,
    config: &SiteConfig,
    posto: &PostoConfig,
    io: &dyn ProjectIo,
) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    if !posto.newer {
        let mut report = Report::index();
        posto.site.report_missing(root, io, &mut report);
        let output = project.output_paths(root, io);
        for folder in posto.site.static_folders.iter().flatten() {
            if output.iter().any(|path| is_within(&folder.path, path)) {
                let reason = format!(
                    "names {}, which the site's build writes, so it isn't used",
                    folder.path
                );
                report.add("bad-static-folder", "site.static", reason);
            }
        }
        for (folder, kept) in project.site_output(&posto.site, root, io).refused {
            let name = if folder.is_empty() { "." } else { &folder };
            let reason = format!(
                "names {name}, which {kept}. Posto goes on listing and publishing it, as that \
                 isn't something a build writes"
            );
            report.add("bad-output", "site.output", reason);
        }
        found.append(&mut report.found);
    }
    for (name, settings) in &posto.collections {
        let mut content = config.content.iter();
        let collection = content.find(|collection| collection.name == *name);
        let (Some(EntryRoute::Template(route)), Some(collection)) = (&settings.route, collection)
        else {
            continue;
        };
        let reason = project.mistake_in_route(config, collection, route);
        if let Some(reason) = reason.filter(|_| posto.knows_format_of(settings)) {
            let mut report = Report::collection(name);
            report.add("bad-route", "route", reason);
            found.append(&mut report.found);
        }
    }
    found
}

/// Routes that give several entries one address. `routes` are the site's, by
/// [`Project::file_routes`].
pub fn check_routes(
    root: &str,
    config: &SiteConfig,
    posto: &PostoConfig,
    routes: &[FileRoute],
) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for (name, reason) in shared_routes(config, root, routes) {
        let settings = posto.collections.get(name);
        if settings.is_some_and(|settings| posto.knows_format_of(settings)) {
            let mut report = Report::collection(name);
            report.add("shared-route", "route", reason);
            found.append(&mut report.found);
        }
    }
    found
}

fn key_of(place: &Place) -> &'static str {
    match place {
        Place::Folder(_) => "path",
        Place::DataFile(_) => "dataFile",
        Place::File(_) => "file",
    }
}

/// Whether the entries of a data file go by an ID or by their place is up to
/// the file.
fn settle_entries(
    collection: &mut Collection,
    file: &DataFile,
    full_path: &str,
    of_framework: bool,
    io: &dyn ProjectIo,
    report: &mut Report,
) {
    let path = &file.path;
    let source = match io.read_text_file_optional(full_path) {
        Ok(Some(source)) => source,
        Ok(None) => return,
        Err(error) => {
            let reason = format!("names {path}, which can't be read: {error}");
            return report.add("unreadable-place", "dataFile", reason);
        }
    };
    let Some(format) = data_document_format(path) else {
        return;
    };
    let parsed = parse_data_document(&source, format);
    if let Some(error) = &parsed.error {
        let reason = format!("names {path}, which has a mistake in it: {error}");
        return report.add("unreadable-place", "dataFile", reason);
    }
    let has_id_field = || {
        let mut fields = collection.fields.iter();
        fields.any(|field| field.name == "id" || field.name == "slug")
    };
    // An empty list doesn't tell. A framework that has data files needs an ID.
    let told = goes_by_place(&parsed);
    let by_place = told.unwrap_or_else(|| !of_framework && !has_id_field());
    if let Some(data_file) = &mut collection.data_file {
        data_file.positional = by_place.then_some(true);
    }
    let is_empty = match parsed.current_value().unwrap_or_default() {
        Value::Null => true,
        Value::Array(items) => items.is_empty(),
        Value::Object(map) => map.keys().all(|key| key == "$schema"),
        _ => false,
    };
    let lists_none = told.is_some() && !is_empty;
    if lists_none && collection_entries(collection, &parsed).is_empty() {
        let reason = format!(
            "names {path}, which has no list or map of entries. To edit it as one entry, use \
             \"file\""
        );
        report.add("no-entries", "dataFile", reason);
    }
}

/// Two collections in `.posto/` for the same files, where only the order of
/// their names says which of them has those.
fn report_shared_files(
    root: &str,
    config: &SiteConfig,
    posto: &PostoConfig,
    io: &dyn ProjectIo,
    found: &mut Vec<Diagnostic>,
) {
    let placed: Vec<(&Collection, &Place)> = config
        .content
        .iter()
        .filter_map(|collection| {
            let settings = posto.collections.get(&collection.name);
            let settings = settings.filter(|settings| posto.knows_format_of(settings))?;
            Some((collection, settings.definition.place.as_ref()?))
        })
        .collect();
    // Few collections share a folder, and only theirs is listed, by their names.
    let mut listed: HashMap<&str, Vec<String>> = HashMap::new();
    for (index, (second, place)) in placed.iter().enumerate() {
        for (first, _) in &placed[..index] {
            if first.path != second.path {
                continue;
            }
            let mut report = Report::collection(&second.name);
            if is_one_file(first) || is_one_file(second) {
                if is_one_file(first) && is_one_file(second) {
                    let reason = format!(
                        "names the same file as the collection \"{}\", which has it",
                        first.name
                    );
                    report.add("shared-files", key_of(place), reason);
                }
            } else if let Some(example) = shared_file(first, second, root, io, &mut listed) {
                let reason = format!(
                    "has the same files as the collection \"{}\"{example}, and neither is more \
                     specific, so those are in \"{0}\". Tell them apart with \"include\" or \
                     \"exclude\"",
                    first.name
                );
                report.add("shared-files", key_of(place), reason);
            }
            if !report.found.is_empty() {
                found.append(&mut report.found);
                break;
            }
        }
    }
}

fn is_one_file(collection: &Collection) -> bool {
    collection.kind == EntryType::File || collection.data_file.is_some()
}

/// How to name a file that both have, if there is one. New files come first,
/// as most collections for the same files would both take those.
fn shared_file<'a>(
    first: &'a Collection,
    second: &Collection,
    root: &str,
    io: &dyn ProjectIo,
    listed: &mut HashMap<&'a str, Vec<String>>,
) -> Option<String> {
    let (ours, theirs) = (named_folders(first), named_folders(second));
    // The site itself, whose path is empty, has every folder in it.
    let holds = |outer: &String, inner: &String| outer.is_empty() || is_within(inner, outer);
    let meet = |one: &String| {
        let mut others = theirs.iter();
        others.any(|other| holds(one, other) || holds(other, one))
    };
    let apart = !ours.is_empty() && !theirs.is_empty() && !ours.iter().any(meet);
    if apart {
        return None;
    }
    if contested(first, second, None).is_some() {
        return Some(String::new());
    }
    let files = listed.entry(&first.name).or_insert_with(|| {
        let base = format!("{root}/{}", first.path);
        let types = listed_types(first);
        let types: Vec<&str> = types.iter().map(String::as_str).collect();
        let files = io.list_dir_files_optional(base.trim_end_matches('/'), &types);
        let files = files.ok().flatten().unwrap_or_default().into_iter();
        let prefix = format!("{root}/");
        files
            .filter_map(|file| Some(file.path.strip_prefix(&prefix)?.to_string()))
            .collect()
    });
    contested(first, second, Some(files)).map(|path| format!(", such as {path}"))
}
