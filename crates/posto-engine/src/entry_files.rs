//! What belongs to an entry besides its own file: the folder it's all of, and
//! the same entry in the site's other languages.

use crate::current_file::FileChanges;
use crate::file_paths::names_for_question;
use crate::new_file::{same_entry, EntryName};
use posto_core::project::adapter::ProjectAdapter;
use posto_core::schema::matching::match_entry;
use posto_core::{FileEntry, FileGroup, Language, SiteConfig};
use std::collections::HashSet;

/// `first`, `.fr` and `.md` of `first.fr.md`, where French is one of the
/// site's languages. The one that needs no name has none.
fn name_parts<'a>(name: &'a str, languages: &[Language]) -> (&'a str, &'a str, &'a str) {
    let (stem, extension) = match name.rfind('.').filter(|dot| *dot > 0) {
        Some(dot) => name.split_at(dot),
        None => (name, ""),
    };
    let language = stem.rfind('.').filter(|dot| {
        let code = &stem[dot + 1..];
        let mut languages = languages.iter();
        *dot > 0 && languages.any(|language| language.code.eq_ignore_ascii_case(code))
    });
    let (stem, language) = stem.split_at(language.unwrap_or(stem.len()));
    (stem, language, extension)
}

/// The language that an entry's file has in its name: `fr` for `first.fr.md`.
pub fn language_in_name<'a>(name: &'a str, languages: &[Language]) -> Option<&'a str> {
    name_parts(name, languages).1.strip_prefix('.')
}

/// `first.md` for `first.fr.md`.
pub fn without_language(name: &str, languages: &[Language]) -> String {
    let (stem, _, extension) = name_parts(name, languages);
    format!("{stem}{extension}")
}

/// What's the same for a file in every language: its path without the
/// language's folder or suffix.
fn untranslated(root: &str, path: &str, languages: &[Language]) -> Option<String> {
    let path = path.strip_prefix(root)?.strip_prefix('/')?;
    let folders = languages
        .iter()
        .filter_map(|language| language.folder.as_deref());
    let inner = folders
        .filter_map(|folder| path.strip_prefix(folder)?.strip_prefix('/'))
        .min_by_key(|inner| inner.len());
    let path = inner.unwrap_or(path);
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    let (stem, _, _) = name_parts(name, languages);
    Some(format!("{folder}/{stem}"))
}

/// The same entry in the site's other languages: `first.fr.md` for `first.md`,
/// and `content/fr/first.md` for `content/en/first.md`.
pub fn translations<'a>(
    root: &str,
    config: &SiteConfig,
    path: &str,
    groups: &'a [FileGroup],
) -> Vec<&'a FileEntry> {
    let languages = &config.languages;
    if languages.len() < 2 {
        return Vec::new();
    }
    let Some(entry) = untranslated(root, path, languages) else {
        return Vec::new();
    };
    let files = groups.iter().filter(|group| group.kind.is_none());
    files
        .flat_map(|group| &group.files)
        .filter(|file| file.path != path)
        .filter(|file| untranslated(root, &file.path, languages).as_ref() == Some(&entry))
        .collect()
}

/// The renames that keep an entry's translations with it, once the entry at
/// `from` has moved to `to`. `groups` are the site's files from before.
/// A translation whose new name is taken stays where it is.
pub fn translation_renames(
    root: &str,
    config: &SiteConfig,
    adapter: &dyn ProjectAdapter,
    from: &str,
    to: &str,
    groups: &[FileGroup],
) -> Vec<(String, String)> {
    let name_of = |path| EntryName::of(root, path, match_entry(config, root, path));
    let (old, new) = (name_of(from), name_of(to));
    let folder = old.folder();
    let taken: HashSet<&str> = groups
        .iter()
        .flat_map(|group| &group.files)
        .map(|file| file.path.as_str())
        .collect();
    translations(root, config, from, groups)
        .into_iter()
        // The folder has taken those with it.
        .filter(|file| folder.is_none() || name_of(&file.path).folder() != folder)
        .filter_map(|file| {
            let translation = name_of(&file.path);
            let name = if translation.is_folder() {
                new.name.to_string()
            } else {
                let (stem, _, _) = name_parts(new.name, &config.languages);
                let (_, language, extension) = name_parts(translation.name, &config.languages);
                format!("{stem}{language}{extension}")
            };
            let target = translation.renamed(&name);
            let others = groups.iter().filter(|group| group.kind.is_none());
            let others = others.flat_map(|group| &group.files);
            let slug = file.frontmatter.as_ref();
            let slug = slug
                .and_then(|values| values.get("slug"))
                .map(String::as_str);
            let (site, from) = ((root, config), Some(file.path.as_str()));
            let same = || same_entry(site, adapter, from, &target, slug, others);
            let free = target != file.path && !taken.contains(target.as_str());
            (free && same().is_none()).then(|| (file.path.clone(), target))
        })
        .collect()
}

/// What moves when an entry does, from where and to where: its file, or the
/// folder that is all of it.
pub fn moves_with<'a>(from: &'a str, to: &'a str) -> (&'a str, &'a str) {
    match from.rsplit_once('/').zip(to.rsplit_once('/')) {
        Some(((from, name), (to, new))) if name == new && from != to => (from, to),
        _ => (from, to),
    }
}

/// Moves an entry, with the folder that is all of it. Blocks.
pub fn rename_entry(from: &str, to: &str) -> Result<(), String> {
    let (from, to) = moves_with(from, to);
    posto_backend::fs::rename_file(from.to_string(), to.to_string())
}

/// Moves entries until one can't be. Says which files are elsewhere. Blocks.
pub fn rename_entries(renames: &[(String, String)]) -> (Result<(), String>, FileChanges) {
    let mut changes = FileChanges::default();
    let result = renames.iter().try_for_each(|(from, to)| {
        rename_entry(from, to)?;
        let (from, to) = moves_with(from, to);
        changes.moved.push((from.to_string(), to.to_string()));
        Ok(())
    });
    (result, changes)
}

/// What deleting an entry takes with it.
#[derive(Clone, Debug, PartialEq)]
pub struct Deletion {
    /// The entry, whose `folder` is set if all of that goes.
    pub file: FileEntry,
    /// The other files in the folder, by their path in it.
    pub others: Vec<String>,
    /// The files, relative to the site, that link or refer to it.
    pub linked_from: Vec<String>,
}

impl Deletion {
    /// What to ask, for an entry with more than its own file, or that others
    /// refer to.
    pub fn question(&self) -> Option<(String, String)> {
        if self.others.is_empty() && self.linked_from.is_empty() {
            return None;
        }
        let place = self.file.folder.as_ref().unwrap_or(&self.file.path);
        let name = match &self.file.data_entry {
            Some(entry) => &entry.id,
            None => place.rsplit('/').next().unwrap_or(place),
        };
        let mut told = Vec::new();
        if !self.others.is_empty() {
            let count = match self.others.len() {
                1 => "another file".to_string(),
                count => format!("{count} other files"),
            };
            let names = names_for_question(&self.others);
            told.push(format!(
                "Its folder has {count}, which will be deleted too: {names}."
            ));
        }
        if !self.linked_from.is_empty() {
            let names = names_for_question(&self.linked_from);
            told.push(format!(
                "It's linked or referred to in {names}. The site may not build until you change \
                 that."
            ));
        }
        told.push("This can't be undone.".into());
        Some((format!("Delete {name}?"), told.join(" ")))
    }
}

/// What deleting an entry in the sidebar takes with it: the whole folder, for
/// one that is a folder. A translation is only its own file, as long as there
/// are others. Blocks.
pub fn deletion(root: &str, config: &SiteConfig, file: &FileEntry) -> Deletion {
    let entry = match_entry(config, root, &file.path);
    let name = EntryName::of(root, &file.path, entry);
    let own = file.path.rsplit('/').next().unwrap_or(&file.path);
    let mut found = Deletion {
        file: FileEntry {
            folder: None,
            ..file.clone()
        },
        others: Vec::new(),
        linked_from: Vec::new(),
    };
    let Some(folder) = name.folder().filter(|_| file.data_entry.is_none()) else {
        return found;
    };
    let is_other_page =
        |name: &String| entry.is_some_and(|entry| entry.is_index(name)) && name != own;
    if language_in_name(own, &config.languages).is_some()
        && posto_backend::fs::names_in(&folder)
            .iter()
            .any(is_other_page)
    {
        return found;
    }
    found.others = posto_backend::fs::everything_in(&folder);
    found.others.retain(|path| path != own);
    found.file.folder = Some(folder);
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_backend::paths::PathExt as _;
    use posto_core::project::generic::GENERIC_ADAPTER;
    use serde_json::json;

    fn config(languages: serde_json::Value) -> SiteConfig {
        serde_json::from_value(json!({
            "content": [{ "name": "posts", "path": "content", "layout": "mixed" }],
            "languages": languages,
        }))
        .expect("config")
    }

    fn groups(paths: &[&str]) -> Vec<FileGroup> {
        let files = paths.iter().map(|path| FileEntry {
            name: path.rsplit('/').next().unwrap_or(path).into(),
            path: format!("/site/{path}"),
            ..FileEntry::default()
        });
        vec![FileGroup {
            files: files.collect(),
            ..FileGroup::default()
        }]
    }

    fn renames(config: &SiteConfig, from: &str, to: &str, files: &[&str]) -> Vec<String> {
        let (from, to) = (format!("/site/{from}"), format!("/site/{to}"));
        let renames = translation_renames(
            "/site",
            config,
            &GENERIC_ADAPTER,
            &from,
            &to,
            &groups(files),
        );
        let short = |path: &str| path.trim_start_matches("/site/").to_string();
        renames
            .iter()
            .map(|(from, to)| format!("{} -> {}", short(from), short(to)))
            .collect()
    }

    #[test]
    fn translations_with_a_suffix_follow_their_entry() {
        let config = config(json!([{ "code": "en" }, { "code": "fr" }, { "code": "pt-br" }]));
        let files = [
            "content/a.md",
            "content/a.fr.md",
            "content/a.pt-br.md",
            "content/a.v2.md",
            "content/b.fr.md",
            "content/trip/index.md",
            "content/trip/index.fr.md",
        ];
        assert_eq!(
            renames(&config, "content/a.md", "content/c.md", &files),
            [
                "content/a.fr.md -> content/c.fr.md",
                "content/a.pt-br.md -> content/c.pt-br.md"
            ]
        );
        assert_eq!(
            renames(&config, "content/a.fr.md", "content/b.fr.md", &files),
            [
                "content/a.md -> content/b.md",
                "content/a.pt-br.md -> content/b.pt-br.md"
            ]
        );
        // They're in the folder that moved.
        let (from, to) = ("content/trip/index.md", "content/tour/index.md");
        assert_eq!(renames(&config, from, to, &files), [""; 0]);
    }

    #[test]
    fn translations_in_a_folder_per_language_follow_their_entry() {
        let config = config(json!([
            { "code": "en", "folder": "content/en" },
            { "code": "fr", "folder": "content/fr" }
        ]));
        let files = [
            "content/en/posts/a.md",
            "content/fr/posts/a.md",
            "content/fr/a.md",
            "content/en/posts/trip/index.md",
            "content/fr/posts/trip/index.md",
        ];
        assert_eq!(
            renames(
                &config,
                "content/en/posts/a.md",
                "content/en/posts/b.md",
                &files
            ),
            ["content/fr/posts/a.md -> content/fr/posts/b.md"]
        );
        let (from, to) = (
            "content/en/posts/trip/index.md",
            "content/en/posts/tour/index.md",
        );
        assert_eq!(
            renames(&config, from, to, &files),
            ["content/fr/posts/trip/index.md -> content/fr/posts/tour/index.md"]
        );
    }

    #[test]
    fn an_entry_that_is_a_folder_goes_with_all_of_it() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().to_text();
        let write = |path: &str| {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
            std::fs::write(path, "---\ntitle: A\n---\n").expect("file");
        };
        for path in ["index.md", "index.fr.md", "cover.jpg", "more/b.jpg"] {
            write(&format!("content/trip/{path}"));
        }
        write("content/single.md");
        let config = config(json!([{ "code": "en" }, { "code": "fr" }]));
        let file = |path: &str| FileEntry {
            path: format!("{root}/{path}"),
            ..FileEntry::default()
        };

        let trip = deletion(&root, &config, &file("content/trip/index.md"));
        assert_eq!(
            trip.file.folder.as_deref(),
            Some(&*format!("{root}/content/trip"))
        );
        assert_eq!(trip.others, ["cover.jpg", "index.fr.md", "more/b.jpg"]);
        let (title, question) = trip.question().expect("a question");
        assert_eq!(title, "Delete trip?");
        assert_eq!(
            question,
            "Its folder has 3 other files, which will be deleted too: cover.jpg, index.fr.md, more/b.jpg. This can't be undone."
        );

        let french = deletion(&root, &config, &file("content/trip/index.fr.md"));
        assert_eq!(
            (french.file.folder.as_ref(), french.question()),
            (None, None)
        );
        let single = deletion(&root, &config, &file("content/single.md"));
        assert_eq!(single.file.folder, None);

        rename_entry(
            &format!("{root}/content/trip/index.md"),
            &format!("{root}/content/tour/index.md"),
        )
        .expect("renamed");
        assert!(dir.path().join("content/tour/more/b.jpg").exists());
        assert!(!dir.path().join("content/trip").exists());
    }
}
