//! The site's schemas: what `.pages.yml`, the framework's own collections and
//! `.posto/` say together.

use posto_core::pagescms::config::parse_pages_config;
use posto_core::posto::config::{
    merge_posto_config, parse_posto_collection, parse_posto_index, PostoConfig,
    POSTO_COLLECTIONS_DIR, POSTO_INDEX_PATH,
};
use posto_core::project::adapter::ProjectAdapter;
use posto_core::project::detect::ProjectType;
use posto_core::{MediaEntry, PagesConfig, ProjectIo};
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct Schemas {
    root: String,
    project: ProjectType,
    pages: Option<PagesConfig>,
    derived: Option<PagesConfig>,
    posto: Option<PostoConfig>,
    /// `.pages.yml` entries first, since they say more (labels, media, widget
    /// types), then the framework's collections as a fallback.
    pub config: Arc<PagesConfig>,
    /// What couldn't be read, for the notice above the editor.
    pub error: Option<String>,
}

impl Schemas {
    /// Reads every source. One that can't be read or parsed keeps its value
    /// from `previous`, so a half-typed config doesn't empty the sidebar, but
    /// only if that was the same site and project type.
    pub fn load(
        root: &str,
        adapter: &dyn ProjectAdapter,
        io: &dyn ProjectIo,
        previous: Option<&Schemas>,
    ) -> Schemas {
        let previous =
            previous.filter(|schemas| schemas.root == root && schemas.project == adapter.kind());
        let mut errors = Vec::new();
        let pages = load_pages_config(root, io).unwrap_or_else(|error| {
            errors.push(error);
            previous.and_then(|schemas| schemas.pages.clone())
        });
        let derived = load_derived_config(root, adapter, io).unwrap_or_else(|error| {
            errors.push(error);
            previous.and_then(|schemas| schemas.derived.clone())
        });
        let posto = load_posto_config(root, io).unwrap_or_else(|error| {
            errors.push(error);
            previous.and_then(|schemas| schemas.posto.clone())
        });
        let config = resolve_effective_config(
            pages.as_ref(),
            derived.as_ref(),
            posto.as_ref(),
            &adapter.default_media(),
        );
        Schemas {
            root: root.to_string(),
            project: adapter.kind(),
            config: Arc::new(config),
            pages,
            derived,
            posto,
            error: (!errors.is_empty()).then(|| errors.join(" ")),
        }
    }

    /// Entries `.pages.yml` defines, which win over the framework's.
    pub fn pages(&self) -> Option<&PagesConfig> {
        self.pages.as_ref()
    }

    /// Whether the framework's schemas exist to fall back on.
    pub fn has_derived(&self) -> bool {
        self.derived.is_some()
    }
}

fn load_pages_config(root: &str, io: &dyn ProjectIo) -> Result<Option<PagesConfig>, String> {
    io.read_text_file_optional(&format!("{root}/.pages.yml"))?
        .map(|source| parse_pages_config(&source))
        .transpose()
}

fn load_derived_config(
    root: &str,
    adapter: &dyn ProjectAdapter,
    io: &dyn ProjectIo,
) -> Result<Option<PagesConfig>, String> {
    let Some(loaded) = adapter.load_derived_config(root, io)? else {
        return Ok(None);
    };
    let mut config = loaded.config;
    let mut seen = HashSet::new();
    let diagnostics: Vec<_> = config
        .diagnostics
        .take()
        .into_iter()
        .flatten()
        .chain(loaded.diagnostics)
        .filter(|diagnostic| {
            seen.insert((
                diagnostic.feature.clone(),
                diagnostic.collection.clone().unwrap_or_default(),
                diagnostic.code.clone(),
                diagnostic.message.clone(),
            ))
        })
        .collect();
    config.diagnostics = (!diagnostics.is_empty()).then_some(diagnostics);
    Ok(Some(config))
}

/// Preferences in `.posto/`: `index.json` for the site and
/// `collections/<name>.json` for each collection. Malformed files count as
/// missing; unreadable ones are errors.
fn load_posto_config(root: &str, io: &dyn ProjectIo) -> Result<Option<PostoConfig>, String> {
    let mut config = PostoConfig::default();
    if let Some(source) = io.read_text_file_optional(&format!("{root}/{POSTO_INDEX_PATH}"))? {
        let index = parse_posto_index(&source);
        config.collection_order = index.collection_order;
        config.media_sources = index.media_sources;
    }
    let directory = format!("{root}/{POSTO_COLLECTIONS_DIR}");
    for file in io
        .list_dir_files_optional(&directory, &["json"])?
        .unwrap_or_default()
    {
        let Some(name) = file.name.strip_suffix(".json") else {
            continue;
        };
        let Some(source) = io.read_text_file_optional(&file.path)? else {
            continue;
        };
        if let Some(settings) = parse_posto_collection(&source) {
            config.collections.insert(name.to_string(), settings);
        }
    }
    let empty = config.collection_order.is_none()
        && config.media_sources.is_none()
        && config.collections.is_empty();
    Ok((!empty).then_some(config))
}

pub fn resolve_effective_config(
    pages: Option<&PagesConfig>,
    derived: Option<&PagesConfig>,
    posto: Option<&PostoConfig>,
    default_media: &[MediaEntry],
) -> PagesConfig {
    let derived_media = derived.map_or(&[][..], |config| &config.media);
    let configured: &[MediaEntry] = match pages {
        Some(config) if !config.media.is_empty() => &config.media,
        _ if !derived_media.is_empty() => derived_media,
        _ => default_media,
    };
    // Media stored relative to the document stays available beside whatever is
    // configured, unless the configuration already covers it.
    let candidates: Vec<&MediaEntry> = derived_media.iter().chain(default_media).collect();
    let same = |a: &MediaEntry, b: &MediaEntry| a.name == b.name || a.input == b.input;
    let relative = candidates
        .iter()
        .enumerate()
        .filter(|(index, candidate)| {
            candidate.relative == Some(true)
                && !configured
                    .iter()
                    .any(|entry| entry.relative == Some(true) && same(entry, candidate))
                && candidates.iter().position(|other| same(other, candidate)) == Some(*index)
        })
        .map(|(_, candidate)| *candidate);
    let content = |config: Option<&PagesConfig>| {
        config.map_or_else(Vec::new, |config| config.content.clone())
    };
    let config = PagesConfig {
        media: relative.chain(configured).cloned().collect(),
        content: [content(pages), content(derived)].concat(),
        collection_schemas: derived.and_then(|config| config.collection_schemas.clone()),
        media_libraries: derived.and_then(|config| config.media_libraries.clone()),
        diagnostics: derived.and_then(|config| config.diagnostics.clone()),
        cdn_sources: None,
    };
    merge_posto_config(&config, posto)
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_core::project::registry::project_adapter;
    use posto_core::{ContentEntry, Diagnostic, DirFile, PathKind};
    use std::collections::BTreeMap;

    /// Files in memory. One whose content is `None` can't be read.
    struct Files(BTreeMap<&'static str, Option<&'static str>>);

    impl ProjectIo for Files {
        fn path_exists(&self, path: &str, _: Option<PathKind>) -> Result<bool, String> {
            Ok(self.0.contains_key(path))
        }

        fn read_text_file_optional(&self, path: &str) -> Result<Option<String>, String> {
            match self.0.get(path) {
                None => Ok(None),
                Some(Some(content)) => Ok(Some(content.to_string())),
                Some(None) => Err(format!("cannot read {path}")),
            }
        }

        fn list_dir_files_optional(
            &self,
            dir: &str,
            _: &[&str],
        ) -> Result<Option<Vec<DirFile>>, String> {
            let files: Vec<_> = self
                .0
                .keys()
                .filter_map(|path| {
                    let name = path.strip_prefix(dir)?.strip_prefix('/')?;
                    Some(DirFile {
                        name: name.to_string(),
                        path: path.to_string(),
                    })
                })
                .collect();
            Ok((!files.is_empty()).then_some(files))
        }
    }

    fn load(files: &[(&'static str, Option<&'static str>)], previous: Option<&Schemas>) -> Schemas {
        load_at("/site", ProjectType::Generic, files, previous)
    }

    fn load_at(
        root: &str,
        kind: ProjectType,
        files: &[(&'static str, Option<&'static str>)],
        previous: Option<&Schemas>,
    ) -> Schemas {
        let io = Files(files.iter().copied().collect());
        Schemas::load(root, project_adapter(kind), &io, previous)
    }

    fn names(schemas: &Schemas) -> Vec<&str> {
        schemas
            .config
            .content
            .iter()
            .map(|entry| entry.name.as_str())
            .collect()
    }

    fn media(name: &str, input: &str, output: &str, relative: Option<bool>) -> MediaEntry {
        MediaEntry {
            name: name.to_string(),
            input: input.to_string(),
            output: output.to_string(),
            relative,
            ..MediaEntry::default()
        }
    }

    fn entry(name: &str, label: Option<&str>) -> ContentEntry {
        ContentEntry {
            name: name.to_string(),
            label: label.map(str::to_string),
            path: format!("src/content/{name}"),
            ..ContentEntry::default()
        }
    }

    const POSTS: &str =
        "content:\n  - name: posts\n    path: posts\n    type: collection\n    fields: []\n";

    #[test]
    fn skips_malformed_preferences_and_keeps_valid_ones() {
        let schemas = load(
            &[
                ("/site/.posto/index.json", Some("{ invalid")),
                ("/site/.posto/collections/bad.json", Some("{ invalid")),
                (
                    "/site/.posto/collections/good.json",
                    Some(r#"{"displayName":"Good"}"#),
                ),
            ],
            None,
        );
        let posto = schemas.posto.expect("the valid file counts");
        assert_eq!(posto.collections.keys().collect::<Vec<_>>(), ["good"]);
        assert_eq!(schemas.error, None);
    }

    #[test]
    fn cdn_sources_alone_reach_the_config() {
        let index = r#"{"media":{"sources":[{"name":"cdn","provider":"bunny","bucket":"site-media","publicUrl":"https://media.example.com"}]}}"#;
        let schemas = load(&[("/site/.posto/index.json", Some(index))], None);
        assert_eq!(
            schemas
                .config
                .cdn_sources
                .as_ref()
                .map(|sources| sources[0].name.as_str()),
            Some("cdn")
        );
    }

    #[test]
    fn keeps_the_conventional_media_folder() {
        let schemas = load(&[("/site/.pages.yml", Some("content: []\n"))], None);
        assert_eq!(
            schemas.config.media,
            [media("default", "public", "/", None)]
        );
    }

    #[test]
    fn a_broken_config_keeps_the_last_good_one_for_the_same_site_only() {
        let good = load(&[("/site/.pages.yml", Some(POSTS))], None);
        assert_eq!(names(&good), ["posts"]);

        for broken in [Some("content: ["), None] {
            let schemas = load(&[("/site/.pages.yml", broken)], Some(&good));
            assert_eq!(names(&schemas), ["posts"]);
            assert!(schemas.error.is_some());
        }

        let other = load_at(
            "/other",
            ProjectType::Generic,
            &[("/other/.pages.yml", Some("content: ["))],
            Some(&good),
        );
        assert!(names(&other).is_empty());
        assert!(other.error.is_some());

        let other = load_at(
            "/site",
            ProjectType::Hugo,
            &[("/site/.pages.yml", None)],
            Some(&good),
        );
        assert!(names(&other).is_empty());
    }

    #[test]
    fn deleting_a_config_clears_it() {
        let good = load(&[("/site/.pages.yml", Some(POSTS))], None);
        let schemas = load(&[], Some(&good));
        assert!(names(&schemas).is_empty());
        assert_eq!(schemas.error, None);
    }

    #[test]
    fn pages_config_wins_and_derived_collections_follow() {
        let diagnostic = Diagnostic {
            feature: "derived-config".to_string(),
            collection: None,
            code: "fixture".to_string(),
            message: "Fixture diagnostic".to_string(),
        };
        let pages = PagesConfig {
            media: vec![media("pages", "static/uploads", "/uploads", None)],
            content: vec![entry("posts", Some("Pages posts"))],
            ..PagesConfig::default()
        };
        let derived = PagesConfig {
            media: vec![media("framework", "public", "/", None)],
            content: vec![
                entry("posts", Some("Derived posts")),
                entry("authors", None),
            ],
            diagnostics: Some(vec![diagnostic]),
            ..PagesConfig::default()
        };
        let posto = PostoConfig {
            collection_order: Some(vec!["authors".to_string(), "posts".to_string()]),
            ..PostoConfig::default()
        };
        let default = [media("default", "public", "/", None)];
        let config = resolve_effective_config(Some(&pages), Some(&derived), Some(&posto), &default);
        assert_eq!(config.media, pages.media);
        let order: Vec<_> = config
            .content
            .iter()
            .map(|entry| (entry.label.as_deref(), entry.order))
            .collect();
        let expected = [
            (Some("Pages posts"), Some(1.)),
            (Some("Derived posts"), Some(1.)),
            (None, Some(0.)),
        ];
        assert_eq!(order, expected);
        assert_eq!(config.diagnostics, derived.diagnostics);

        let without_media = PagesConfig {
            media: vec![],
            ..pages.clone()
        };
        let config = resolve_effective_config(Some(&without_media), Some(&derived), None, &[]);
        assert_eq!(config.media, derived.media);

        let relative = media("src", "src", "src", Some(true));
        let derived = PagesConfig {
            media: vec![relative.clone()],
            ..derived
        };
        let config = resolve_effective_config(
            Some(&pages),
            Some(&derived),
            None,
            std::slice::from_ref(&relative),
        );
        assert_eq!(config.media, [relative, pages.media[0].clone()]);

        let config = resolve_effective_config(None, None, None, &default);
        assert_eq!(
            config,
            PagesConfig {
                media: default.to_vec(),
                ..PagesConfig::default()
            }
        );
    }
}
