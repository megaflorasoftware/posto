//! Merging two versions of a data file by entry. Entries have lines alike, so
//! merging lines can put an edit in the one after. Here an edit goes to the
//! entry it was made in, wherever that is by now, and changes nothing else.

use super::data_document::ParsedDataDocument;
use super::entry_identity::{follow_in, refer};
use crate::document::value_at;
use crate::types::{DataEntryRef, PathSegment, ValuePath};
use serde_json::{Map, Value};

/// What to do about a value that was changed here and elsewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Both {
    Ask,
    KeepOurs,
}

/// The edits that made one version of a file from another, as they apply to a
/// third.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EntryEdits {
    /// Each edited value: where it is in ours, and where it goes in theirs.
    edits: Vec<(ValuePath, ValuePath)>,
    /// An entry that was edited isn't there any more, and stays that way.
    pub gone: bool,
}

/// The edits that made `ours` of `base`, for `theirs`. `None` when there's
/// something to ask, or when ours doesn't have the same entries, which only
/// happens to a file edited as text.
pub fn entry_edits(
    [base, ours, theirs]: [&ParsedDataDocument; 3],
    entry: &DataEntryRef,
    both: Both,
) -> Option<EntryEdits> {
    let base = base.current_value()?;
    let (ours, theirs) = (ours.current_value()?, theirs.current_value()?);
    let mut found = EntryEdits::default();
    let mut around = [base.clone(), ours.clone(), theirs.clone()];
    if let Some((place, container)) = entry.path.split_last() {
        let lists = [&base, &ours, &theirs].map(|root| value_at(root, container));
        for (at, old, new) in changed(lists[0]?, lists[1]?, place)? {
            let from = [container, std::slice::from_ref(&at)].concat();
            // Something else beside the entries.
            if let (PathSegment::Key(_), false) = (&at, old.is_object()) {
                let there = value_at(&theirs, &from);
                found.compare([Some(old), Some(new), there], from.clone(), from, both)?;
                continue;
            }
            let to = refer(&base, entry, at)
                .ok_or(())
                .and_then(|edited| follow_in(&base, &theirs, &edited).map_err(|_| ()));
            match (to, both) {
                (Ok(to), _) => {
                    let there = value_at(&theirs, &to.path);
                    found.compare([Some(old), Some(new), there], from, to.path, both)?;
                }
                (Err(()), Both::KeepOurs) => found.gone = true,
                (Err(()), Both::Ask) => return None,
            }
        }
        around.iter_mut().for_each(|root| clear(root, container));
    }
    let [base, ours, theirs] = &around;
    let sides = [Some(base), Some(ours), Some(theirs)];
    found.compare(sides, Vec::new(), Vec::new(), both)?;
    Some(found)
}

type Changed<'v> = Vec<(PathSegment, &'v Value, &'v Value)>;

/// The entries that differ. `None` if there are others in one than in the other.
fn changed<'v>(old: &'v Value, new: &'v Value, place: &PathSegment) -> Option<Changed<'v>> {
    let all: Changed = match (old, new, place) {
        (Value::Array(old), Value::Array(new), PathSegment::Index(_)) => {
            let all = old.iter().zip(new).enumerate();
            let all = all.map(|(index, (old, new))| (index.into(), old, new));
            (old.len() == new.len()).then(|| all.collect())?
        }
        (Value::Object(old), Value::Object(new), PathSegment::Key(_)) => {
            let entry =
                |(key, old)| Some((PathSegment::Key(String::clone(key)), old, new.get(key)?));
            let all: Option<Changed> = old.iter().map(entry).collect();
            all.filter(|_| old.len() == new.len())?
        }
        _ => return None,
    };
    Some(all.into_iter().filter(|(_, old, new)| old != new).collect())
}

/// Leaves only what's around the entries.
fn clear(root: &mut Value, container: &[PathSegment]) {
    let value = container
        .iter()
        .try_fold(root, |value, segment| match segment {
            PathSegment::Key(key) => value.get_mut(key.as_str()),
            PathSegment::Index(index) => value.get_mut(*index),
        });
    if let Some(value) = value {
        *value = Value::Null;
    }
}

impl EntryEdits {
    /// Collects what differs between the first two. What's in an object is
    /// compared by key, and a list is one value.
    fn compare(
        &mut self,
        [base, ours, theirs]: [Option<&Value>; 3],
        from: ValuePath,
        to: ValuePath,
        both: Both,
    ) -> Option<()> {
        if ours == base || ours == theirs {
            return Some(());
        }
        let objects: Vec<&Map<String, Value>> = [base, ours, theirs]
            .into_iter()
            .filter_map(|side| side?.as_object())
            .collect();
        if let [base, ours, theirs] = objects[..] {
            let removed = base.keys().filter(|key| !ours.contains_key(*key));
            for key in ours.keys().chain(removed) {
                let sides = [base, ours, theirs].map(|side| side.get(key));
                let below = |path: &ValuePath| [path.as_slice(), &[key.as_str().into()]].concat();
                self.compare(sides, below(&from), below(&to), both)?;
            }
            return Some(());
        }
        if theirs != base && both == Both::Ask {
            return None;
        }
        self.edits.push((from, to));
        Some(())
    }

    /// Makes the edits in `theirs`. `None` if its format can't have one of them.
    pub fn apply(
        &self,
        ours: &ParsedDataDocument,
        theirs: &ParsedDataDocument,
    ) -> Option<ParsedDataDocument> {
        let mut merged = theirs.clone();
        for (from, to) in &self.edits {
            merged.doc.copy_value(to, &ours.doc, from);
            if merged.doc.get(to) != ours.doc.get(from) {
                return None;
            }
        }
        Some(merged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::data_document::{
        parse_data_document, serialize_data_document, DataEntryLocator, DocumentFormat,
    };
    use crate::project::entry_identity::identify;
    use crate::types::DataFormat;

    fn merged(texts: [&str; 3], path: ValuePath, both: Both) -> Option<(String, bool)> {
        let [base, ours, theirs] =
            texts.map(|text| parse_data_document(text, DocumentFormat::Yaml));
        let locator = DataEntryLocator {
            id: "?".into(),
            path: path.clone(),
        };
        let entry = DataEntryRef {
            collection: "nav".into(),
            id: "?".into(),
            path,
            format: DataFormat::Yaml,
            identity: identify(&base, &[locator], true).remove(0),
        };
        let edits = entry_edits([&base, &ours, &theirs], &entry, both)?;
        let text = serialize_data_document(&edits.apply(&ours, &theirs)?);
        Some((text, edits.gone))
    }

    const LIST: &str =
        "- draft: true\n  name: a\n- draft: true\n  name: b # b\n- draft: true\n  name: c\n";

    #[test]
    fn edits_go_to_the_entry_they_were_made_in() {
        let ours = LIST.replacen("true\n  name: b", "false\n  name: b", 1);
        let theirs = LIST.replace("- draft: true\n  name: a\n", "");
        let expected = theirs.replacen("true", "false", 1);
        for both in [Both::Ask, Both::KeepOurs] {
            let found = merged([LIST, &ours, &theirs], vec![1.into()], both);
            assert_eq!(found, Some((expected.clone(), false)));
        }
    }

    #[test]
    fn an_entry_that_is_gone_stays_gone() {
        let ours = LIST
            .replace("name: b", "name: B")
            .replace("name: c", "name: C");
        let theirs = LIST.replace("- draft: true\n  name: b # b\n", "") + "- name: d\n";
        let found = |both| merged([LIST, &ours, &theirs], vec![1.into()], both);
        assert_eq!(found(Both::Ask), None);
        let expected = theirs.replace("name: c", "name: \"C\"");
        assert_eq!(found(Both::KeepOurs), Some((expected, true)));

        let map = "a:\n  n: 1\nb:\n  n: 1\n";
        let ours = map.replace("b:\n  n: 1", "b:\n  n: 2");
        let found = merged(
            [map, &ours, "a:\n  n: 1\n"],
            vec!["b".into()],
            Both::KeepOurs,
        );
        assert_eq!(found, Some(("a:\n  n: 1\n".into(), true)));
    }

    #[test]
    fn a_value_changed_on_both_sides_is_asked_about_or_kept() {
        // Under its name, so it's known to be the same entry.
        let base = "- name: a\n  url: /a\n  on: 2024-01-01\n  tags: [x]\n";
        let ours = "- name: a\n  url: /ours\n  on: 2024-02-02\n  tags: [x]\n";
        let theirs = "- name: a\n  url: /theirs # new\n  on: 2024-01-01\n  tags: [x, y]\n";
        let found = |both| merged([base, ours, theirs], vec![0.into()], both);
        assert_eq!(found(Both::Ask), None);
        let expected = "- name: a\n  url: \"/ours\" # new\n  on: 2024-02-02\n  tags: [x, y]\n";
        assert_eq!(found(Both::KeepOurs), Some((expected.into(), false)));
    }

    #[test]
    fn a_file_edited_as_text_can_have_other_entries() {
        let ours = format!("{LIST}- name: d\n");
        let theirs = LIST.replace("name: a", "name: A");
        let found = merged([LIST, &ours, &theirs], vec![1.into()], Both::KeepOurs);
        assert_eq!(found, None);
    }
}
