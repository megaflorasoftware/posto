//! Which entry of a data file is meant, though the file has changed since: a
//! pull, another editor, or an edit of another entry can move it, change it or
//! take it away.
//!
//! An entry goes by its ID. In a list without IDs its place says nothing, so
//! there it goes by all of its content. Whoever holds on to an entry has a
//! [`DataEntryRef`], and looks it up in the file as it is right before writing.
//! It's found wherever it moved to, and never guessed: when it's gone, or
//! another one could be it as well, nothing may be written.

use super::data_document::{entry_id, DataEntryLocator, ParsedDataDocument};
use crate::js::scalar_string;
use crate::types::{DataEntryRef, PathSegment};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// The fields that hold what an entry is called.
pub const NAMES: [&str; 3] = ["title", "name", "label"];

/// What an entry was when it was last seen.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryIdentity {
    /// Entries of this list go by place, so an ID in them is just a value.
    positional: bool,
    /// Its ID, or its key in a map.
    id: Option<String>,
    content: u64,
    /// Another entry had the same ID, or without one the same content.
    shared: bool,
    /// All of the list or map it was in.
    list: u64,
}

impl EntryIdentity {
    /// Whether both are of the same entry, by what each says of it.
    pub fn is_same(&self, other: &Self) -> bool {
        match (&self.id, &other.id) {
            (None, None) => self.content == other.content,
            (one, other) => one == other,
        }
    }
}

/// Why an entry can't be found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryProblem {
    /// It was removed, or changed in a list where only its content told it from
    /// the others.
    Gone,
    /// The file changed, and more than one entry could be it.
    Ambiguous,
}

impl EntryProblem {
    /// `name` is what the user knows the entry by.
    pub fn message(self, name: &str, file: &str) -> String {
        let file = file.rsplit('/').next().unwrap_or(file);
        match self {
            Self::Gone => format!("“{name}” is no longer in {file} as it was."),
            Self::Ambiguous => {
                format!("{file} has changed, and “{name}” could be more than one entry in it.")
            }
        }
    }
}

/// The same for equal values, whatever the order of their keys.
fn fingerprint(value: &Value) -> u64 {
    fn add(value: &Value, hasher: &mut DefaultHasher) {
        match value {
            Value::Null => 0.hash(hasher),
            Value::Bool(value) => (1, value).hash(hasher),
            Value::Number(_) => (2, scalar_string(value)).hash(hasher),
            Value::String(text) => (3, text).hash(hasher),
            Value::Array(items) => {
                (4, items.len()).hash(hasher);
                items.iter().for_each(|item| add(item, hasher));
            }
            Value::Object(map) => {
                (5, map.len()).hash(hasher);
                let mut entries: Vec<_> = map.iter().collect();
                entries.sort_by_key(|(key, _)| *key);
                for (key, item) in entries {
                    key.hash(hasher);
                    add(item, hasher);
                }
            }
        }
    }
    let mut hasher = DefaultHasher::new();
    add(value, &mut hasher);
    hasher.finish()
}

/// The records beside the one at `path`, itself included, by place or key.
fn siblings<'v>(root: &'v Value, path: &[PathSegment]) -> Vec<(PathSegment, &'v Value)> {
    let Some((last, parent)) = path.split_last() else {
        return Vec::new();
    };
    let records: Vec<(PathSegment, &Value)> = match (crate::document::value_at(root, parent), last)
    {
        (Some(Value::Array(items)), PathSegment::Index(_)) => {
            let items = items.iter().enumerate();
            items.map(|(index, item)| (index.into(), item)).collect()
        }
        (Some(Value::Object(map)), PathSegment::Key(_)) => {
            let entries = map.iter().filter(|(key, _)| *key != "$schema");
            entries
                .map(|(key, item)| (key.as_str().into(), item))
                .collect()
        }
        _ => Vec::new(),
    };
    let records = records.into_iter();
    records.filter(|(_, item)| item.is_object()).collect()
}

/// Every record beside the one at `path`, with what tells it from the others.
fn identities(
    root: &Value,
    path: &[PathSegment],
    positional: bool,
) -> Vec<(PathSegment, EntryIdentity)> {
    let Some((_, parent)) = path.split_last() else {
        return Vec::new();
    };
    let list = crate::document::value_at(root, parent).map_or(0, fingerprint);
    let mut found: Vec<(PathSegment, EntryIdentity)> = siblings(root, path)
        .into_iter()
        .map(|(place, item)| {
            let id = match &place {
                PathSegment::Key(key) => Some(key.clone()),
                PathSegment::Index(_) if positional => None,
                PathSegment::Index(_) => item.as_object().and_then(entry_id),
            };
            let identity = EntryIdentity {
                positional,
                id,
                content: fingerprint(item),
                shared: false,
                list,
            };
            (place, identity)
        })
        .collect();
    let key = |identity: &EntryIdentity| match &identity.id {
        Some(id) => (Some(id.clone()), 0),
        None => (None, identity.content),
    };
    let mut uses: HashMap<_, usize> = HashMap::new();
    for (_, identity) in &found {
        *uses.entry(key(identity)).or_default() += 1;
    }
    for (_, identity) in &mut found {
        identity.shared = uses[&key(identity)] > 1;
    }
    found
}

/// What tells each of a collection's entries from the others.
pub fn identify(
    parsed: &ParsedDataDocument,
    entries: &[DataEntryLocator],
    positional: bool,
) -> Vec<EntryIdentity> {
    let (Some(root), Some(first)) = (parsed.current_value(), entries.first()) else {
        return Vec::new();
    };
    let known: HashMap<PathSegment, EntryIdentity> = identities(&root, &first.path, positional)
        .into_iter()
        .collect();
    let of = |entry: &DataEntryLocator| {
        let place = entry.path.split_last();
        place.and_then(|(place, _)| known.get(place).cloned())
    };
    entries
        .iter()
        .map(|entry| of(entry).unwrap_or_default())
        .collect()
}

/// The entry at a place of `root`, as a reference to it.
fn refer(root: &Value, entry: &DataEntryRef, place: PathSegment) -> Option<DataEntryRef> {
    let (_, parent) = entry.path.split_last()?;
    let path = [parent, std::slice::from_ref(&place)].concat();
    let mut all = identities(root, &path, entry.identity.positional).into_iter();
    let (_, identity) = all.find(|(at, _)| *at == place)?;
    let id = match (&identity.id, &place) {
        (Some(id), _) => id.clone(),
        (None, PathSegment::Index(index)) if identity.positional => (index + 1).to_string(),
        _ => entry.id.clone(),
    };
    Some(DataEntryRef {
        id,
        path,
        identity,
        ..entry.clone()
    })
}

/// The entry at a place of the list or map that has `entry`.
pub fn entry_at(
    parsed: &ParsedDataDocument,
    entry: &DataEntryRef,
    place: PathSegment,
) -> Option<DataEntryRef> {
    refer(&parsed.current_value()?, entry, place)
}

fn find_in(root: &Value, entry: &DataEntryRef) -> Result<DataEntryRef, EntryProblem> {
    let Some((place, _)) = entry.path.split_last() else {
        // The file is all of it.
        let is_entry = root.is_object().then(|| entry.clone());
        return is_entry.ok_or(EntryProblem::Gone);
    };
    let wanted = &entry.identity;
    let all = identities(root, &entry.path, wanted.positional);
    let unchanged = all.iter().any(|(_, identity)| identity.list == wanted.list);
    if unchanged {
        return refer(root, entry, place.clone()).ok_or(EntryProblem::Gone);
    }
    let mut same = all.iter().filter(|(_, other)| other.is_same(wanted));
    match (same.next(), same.next()) {
        (None, _) => Err(EntryProblem::Gone),
        (Some((place, _)), None) if !wanted.shared => {
            refer(root, entry, place.clone()).ok_or(EntryProblem::Gone)
        }
        _ => Err(EntryProblem::Ambiguous),
    }
}

/// The entry in the file as it is now, wherever it moved to.
pub fn find_entry(
    parsed: &ParsedDataDocument,
    entry: &DataEntryRef,
) -> Result<DataEntryRef, EntryProblem> {
    find_in(&parsed.current_value().unwrap_or_default(), entry)
}

/// An entry of a list without IDs that was edited in place, such as by a
/// rename of the images in all of them. Being at the same place isn't enough,
/// as another could have taken it: it also has to have the name it had. Without
/// one, it has to have something else that none of the others did, and nothing
/// that one of them had.
fn kept_its_place(before: &Value, after: &Value, entry: &DataEntryRef) -> bool {
    let (old, new) = (siblings(before, &entry.path), siblings(after, &entry.path));
    let Some((place, _)) = entry
        .path
        .split_last()
        .filter(|_| entry.identity.positional)
    else {
        return false;
    };
    if !old
        .iter()
        .map(|(at, _)| at)
        .eq(new.iter().map(|(at, _)| at))
    {
        return false;
    }
    let texts = |all: &[(PathSegment, &Value)]| -> Option<Map<String, Value>> {
        let (_, own) = all.iter().find(|(at, _)| at == place)?;
        let mut texts = own.as_object()?.clone();
        texts.retain(|key, value| {
            let others = all.iter().filter(|(at, _)| at != place);
            value.as_str().is_some_and(|text| !text.is_empty())
                && !others
                    .clone()
                    .any(|(_, other)| other.get(key) == Some(value))
        });
        Some(texts)
    };
    let (Some(had), Some(has)) = (texts(&old), texts(&new)) else {
        return false;
    };
    let named = |key: &&str| {
        let mut own = old.iter().filter(|(at, _)| at == place);
        own.any(|(_, own)| own[*key].as_str().is_some_and(|name| !name.is_empty()))
    };
    if let Some(name) = NAMES.into_iter().find(named) {
        return had.contains_key(name) && had.get(name) == has.get(name);
    }
    let elsewhere = |texts: &Map<String, Value>, all: &[(PathSegment, &Value)]| {
        texts.iter().any(|(key, value)| {
            let mut others = all.iter().filter(|(at, _)| at != place);
            others.any(|(_, other)| other.get(key) == Some(value))
        })
    };
    !elsewhere(&had, &new)
        && !elsewhere(&has, &old)
        && had.iter().any(|(key, value)| has.get(key) == Some(value))
}

fn follow_in(
    before: &Value,
    after: &Value,
    entry: &DataEntryRef,
) -> Result<DataEntryRef, EntryProblem> {
    let Some((place, _)) = entry.path.split_last() else {
        return find_in(after, entry);
    };
    let known = refer(before, entry, place.clone()).ok_or(EntryProblem::Gone)?;
    match find_in(after, &known) {
        Err(EntryProblem::Gone) if kept_its_place(before, after, &known) => {
            refer(after, &known, place.clone()).ok_or(EntryProblem::Gone)
        }
        found => found,
    }
}

/// The entry at `entry`'s place in one version of a file, in the next one, which
/// someone else can have written.
pub fn follow_entry(
    before: &ParsedDataDocument,
    after: &ParsedDataDocument,
    entry: &DataEntryRef,
) -> Result<DataEntryRef, EntryProblem> {
    let value = |parsed: &ParsedDataDocument| parsed.current_value().unwrap_or_default();
    follow_in(&value(before), &value(after), entry)
}

/// The same after an edit made in this window while the entry was open. If only
/// that one differs, it's the one that was edited.
pub fn follow_edit(
    before: &ParsedDataDocument,
    after: &ParsedDataDocument,
    entry: &DataEntryRef,
) -> Result<DataEntryRef, EntryProblem> {
    let value = |parsed: &ParsedDataDocument| parsed.current_value().unwrap_or_default();
    let (before, after) = (value(before), value(after));
    if let Some((place, _)) = entry.path.split_last() {
        let (old, new) = (
            siblings(&before, &entry.path),
            siblings(&after, &entry.path),
        );
        let others_stay = old.len() == new.len()
            && old
                .iter()
                .zip(&new)
                .all(|(old, new)| old.0 == new.0 && (old.0 == *place || old.1 == new.1));
        if others_stay && old.iter().any(|(at, _)| at == place) {
            return refer(&after, entry, place.clone()).ok_or(EntryProblem::Gone);
        }
    }
    follow_in(&before, &after, entry)
}

/// What a value becomes when both sides changed it. `None` is a missing key.
fn three_way(
    base: Option<&Value>,
    ours: Option<&Value>,
    theirs: Option<&Value>,
) -> Result<Option<Value>, ()> {
    if ours == base || ours == theirs {
        return Ok(theirs.cloned());
    }
    if theirs == base {
        return Ok(ours.cloned());
    }
    let (Some(Value::Object(base)), Some(Value::Object(ours)), Some(Value::Object(theirs))) =
        (base, ours, theirs)
    else {
        return Err(());
    };
    let mut merged = Map::new();
    for key in theirs.keys().chain(ours.keys()) {
        if !merged.contains_key(key) {
            let value = three_way(base.get(key), ours.get(key), theirs.get(key))?;
            merged.extend(value.map(|value| (key.clone(), value)));
        }
    }
    Ok(Some(Value::Object(merged)))
}

/// Whether `merged` has the edits that made `ours` of `base`, in the same
/// entries, and otherwise what `theirs` has. Merging lines can't know: entries
/// have lines alike, so an edit can end up in the one after.
pub fn merged_rightly(
    base: &ParsedDataDocument,
    ours: &ParsedDataDocument,
    theirs: &ParsedDataDocument,
    merged: &ParsedDataDocument,
    entry: &DataEntryRef,
) -> bool {
    let values = [base, ours, theirs, merged].map(ParsedDataDocument::current_value);
    let [Some(base), Some(ours), Some(theirs), Some(merged)] = values else {
        return false;
    };
    let expected = match entry.path.split_last() {
        Some((PathSegment::Index(_), list)) => merge_lists(&base, &ours, &theirs, entry, list),
        _ => three_way(Some(&base), Some(&ours), Some(&theirs)),
    };
    expected == Ok(Some(merged))
}

fn merge_lists(
    base: &Value,
    ours: &Value,
    theirs: &Value,
    entry: &DataEntryRef,
    list: &[PathSegment],
) -> Result<Option<Value>, ()> {
    let items = |root: &Value| match crate::document::value_at(root, list) {
        Some(Value::Array(items)) => Ok(items.clone()),
        _ => Err(()),
    };
    let (old, new, mut next) = (items(base)?, items(ours)?, items(theirs)?);
    if old.len() != new.len() {
        return Err(());
    }
    for (index, (old, new)) in old.iter().zip(&new).enumerate() {
        if old == new {
            continue;
        }
        let edited = refer(base, entry, index.into()).ok_or(())?;
        let found = follow_in(base, theirs, &edited).map_err(|_| ())?;
        let Some((PathSegment::Index(at), _)) = found.path.split_last() else {
            return Err(());
        };
        let value = three_way(Some(old), Some(new), next.get(*at))?;
        next[*at] = value.ok_or(())?;
    }
    // What's around the list.
    let without = |root: &Value| with_list(root, list, Value::Null);
    let around = three_way(
        Some(&without(base)),
        Some(&without(ours)),
        Some(&without(theirs)),
    )?;
    Ok(around.map(|root| with_list(&root, list, Value::Array(next))))
}

/// `root` with another value in place of the list.
fn with_list(root: &Value, list: &[PathSegment], value: Value) -> Value {
    let Some((PathSegment::Key(key), rest)) = list.split_first() else {
        return value;
    };
    let mut root = root.clone();
    if let Some(inner) = root.get_mut(key.as_str()) {
        *inner = with_list(inner, rest, value);
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::DocumentFormat;
    use crate::project::data_document::parse_data_document;
    use crate::types::DataFormat;
    use serde_json::json;

    fn doc(value: &Value) -> ParsedDataDocument {
        parse_data_document(&value.to_string(), DocumentFormat::Json)
    }

    fn at(root: &Value, path: Vec<PathSegment>, positional: bool) -> DataEntryRef {
        let locator = DataEntryLocator {
            id: "?".into(),
            path: path.clone(),
        };
        let identity = identify(&doc(root), &[locator], positional).remove(0);
        DataEntryRef {
            collection: "nav".into(),
            id: "?".into(),
            path,
            format: DataFormat::Json,
            identity,
        }
    }

    /// Where the entry at `index` is found in the next version of a list.
    fn found(before: &Value, index: usize, after: &Value) -> Result<usize, EntryProblem> {
        let positional = before[0].get("id").is_none();
        let entry = at(before, vec![index.into()], positional);
        find_entry(&doc(after), &entry).map(|entry| place(&entry))
    }

    fn followed(before: &Value, index: usize, after: &Value) -> Result<usize, EntryProblem> {
        let positional = before[0].get("id").is_none();
        let entry = at(before, vec![index.into()], positional);
        follow_entry(&doc(before), &doc(after), &entry).map(|entry| place(&entry))
    }

    fn place(entry: &DataEntryRef) -> usize {
        match entry.path.last() {
            Some(PathSegment::Index(index)) => *index,
            other => panic!("not in a list: {other:?}"),
        }
    }

    use EntryProblem::{Ambiguous, Gone};

    #[test]
    fn an_entry_without_an_id_is_found_by_its_content() {
        let [a, b, c] = ["a", "b", "c"].map(|name| json!({"label": name, "url": name}));
        let list = json!([a, b, c]);
        assert_eq!(found(&list, 1, &list), Ok(1));
        assert_eq!(found(&list, 1, &json!([b, c])), Ok(0));
        assert_eq!(found(&list, 1, &json!([c, a, {"new": 1}, b])), Ok(3));
        // The order of its keys isn't content.
        assert_eq!(found(&list, 1, &json!([{"url": "b", "label": "b"}])), Ok(0));
        assert_eq!(found(&list, 1, &json!([a, c])), Err(Gone));
        assert_eq!(
            found(&list, 1, &json!([a, {"label": "B", "url": "b"}, c])),
            Err(Gone)
        );
        assert_eq!(found(&list, 1, &json!([a, b, c, b])), Err(Ambiguous));
        assert_eq!(found(&list, 1, &json!({"list": "no more"})), Err(Gone));
    }

    #[test]
    fn of_two_alike_neither_is_found_once_the_list_changed() {
        let list = json!([{"label": "a"}, {"label": "a"}, {"label": "b"}]);
        assert_eq!(found(&list, 1, &list), Ok(1));
        // Either could have been the one that went.
        assert_eq!(
            found(&list, 1, &json!([{"label": "a"}, {"label": "b"}])),
            Err(Ambiguous)
        );
        assert_eq!(
            found(&list, 2, &json!([{"label": "a"}, {"label": "b"}])),
            Ok(1)
        );
    }

    #[test]
    fn an_entry_with_an_id_is_found_by_that_alone() {
        let list = json!([{"id": "a", "n": 1}, {"id": "b", "n": 1}, {"n": 3}]);
        assert_eq!(
            found(&list, 1, &json!([{"id": "b", "n": 2}, {"id": "a"}])),
            Ok(0)
        );
        assert_eq!(
            found(&list, 1, &json!([{"id": "a", "n": 1}, {"id": "c", "n": 1}])),
            Err(Gone)
        );
        assert_eq!(
            found(&list, 1, &json!([{"id": "b"}, {"id": "b", "n": 1}])),
            Err(Ambiguous)
        );
        // One that lacks it is like any without.
        assert_eq!(found(&list, 2, &json!([{"n": 3}])), Ok(0));

        let map = json!({"$schema": "x", "a": {"n": 1}, "b": {"n": 1}});
        let entry = at(&map, vec!["b".into()], false);
        let next = |value: Value| find_entry(&doc(&value), &entry).map(|entry| entry.path);
        assert_eq!(next(json!({"b": {"n": 5}, "a": {}})), Ok(vec!["b".into()]));
        assert_eq!(next(json!({"a": {"n": 1}})), Err(Gone));
        assert_eq!(next(json!([{"id": "b"}])), Err(Gone));
    }

    #[test]
    fn an_open_entry_is_followed_through_an_edit_in_its_place() {
        let list = json!([
            {"label": "a", "url": "/a", "kind": "x"}, {"label": "b", "url": "/b", "kind": "x"}
        ]);
        // All of them were edited at once, as by moving an image.
        let edited = json!([
            {"label": "a", "url": "/en/a", "kind": "x"}, {"label": "b", "url": "/en/b", "kind": "x"}
        ]);
        assert_eq!(followed(&list, 1, &edited), Ok(1));
        // Another one took its place, with only common things in common.
        let replaced = json!([list[0], {"label": "c", "url": "/c", "kind": "x"}]);
        assert_eq!(followed(&list, 1, &replaced), Err(Gone));
        // Both moved and edited.
        let swapped = json!([
            {"label": "b", "url": "/en/b", "kind": "x"}, {"label": "a", "url": "/en/a", "kind": "x"}
        ]);
        assert_eq!(followed(&list, 1, &swapped), Err(Gone));
        let renamed = json!([list[0], {"label": "B", "url": "/b", "kind": "x"}]);
        assert_eq!(followed(&list, 1, &renamed), Err(Gone));

        // Without a name, by what only it had.
        let list = json!([{"src": "/a.png", "alt": "A"}, {"src": "/b.png", "alt": "B"}]);
        let moved = json!([{"src": "/x/a.png", "alt": "A"}, {"src": "/x/b.png", "alt": "B"}]);
        assert_eq!(followed(&list, 1, &moved), Ok(1));
        let mixed = json!([{"src": "/a.png", "alt": "B"}, {"src": "/b.png", "alt": "A"}]);
        assert_eq!(followed(&list, 1, &mixed), Err(Gone));
    }

    #[test]
    fn a_merge_has_to_put_edits_where_they_were_made() {
        let [a, b, c] = ["a", "b", "c"].map(|name| json!({"draft": true, "name": name}));
        let edited = |entry: &Value| {
            let mut entry = entry.clone();
            entry["draft"] = false.into();
            entry
        };
        let base = json!([a, b, c]);
        let entry = at(&base, vec![0.into()], true);
        let check = |ours: Value, theirs: Value, merged: Value| {
            let [base, ours, theirs, merged] = [&base, &ours, &theirs, &merged].map(doc);
            merged_rightly(&base, &ours, &theirs, &merged, &entry)
        };
        let ours = json!([a, edited(&b), c]);
        assert!(check(ours.clone(), json!([b, c]), json!([edited(&b), c])));
        assert!(!check(ours.clone(), json!([b, c]), json!([b, edited(&c)])));
        assert!(!check(ours.clone(), json!([a, c]), json!([a, edited(&c)])));
        // Both changed the same one, in other values.
        let mut theirs = b.clone();
        theirs["url"] = "/b".into();
        let both = edited(&theirs);
        assert!(check(ours, json!([a, theirs, c]), json!([a, both, c])));
    }
}
