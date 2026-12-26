//! The site's schemas: what the framework's own collections and `.posto/` say
//! together.

use posto_core::posto::check::{check_posto_collection, check_posto_index};
use posto_core::posto::config::{
    check_posto_names, merge_posto_config, parse_posto_collection, parse_posto_index, PostoConfig,
    POSTO_COLLECTIONS_DIR, POSTO_INDEX_PATH,
};
use posto_core::posto::places::settle_places;
use posto_core::project::adapter::ProjectAdapter;
use posto_core::project::detect::ProjectType;
use posto_core::project::layout::SiteLayout;
use posto_core::schema::matching::index_names;
use posto_core::{ProjectIo, SiteConfig, UNREAD_COLLECTIONS};
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct Schemas {
    root: String,
    project: ProjectType,
    derived: Option<SiteConfig>,
    posto: Option<PostoConfig>,
    /// The framework's collections with `.posto/` merged on top.
    pub config: Arc<SiteConfig>,
    /// What couldn't be read, for the notice above the editor.
    pub error: Option<String>,
}

impl Schemas {
    /// Reads every source. One that can't be read or parsed keeps its value
    /// from `previous`, so an unreadable file doesn't empty the sidebar, but only
    /// if that was the same site and project type.
    pub fn load(
        root: &str,
        adapter: &dyn ProjectAdapter,
        io: &dyn ProjectIo,
        previous: Option<&Schemas>,
    ) -> Schemas {
        let previous =
            previous.filter(|schemas| schemas.root == root && schemas.project == adapter.kind());
        let mut errors = Vec::new();
        let derived = load_derived_config(root, adapter, io).unwrap_or_else(|error| {
            errors.push(error);
            previous.and_then(|schemas| schemas.derived.clone())
        });
        let posto = load_posto_config(root, io).unwrap_or_else(|error| {
            errors.push(error);
            previous.and_then(|schemas| schemas.posto.clone())
        });
        let layout = adapter.layout(root, io);
        let mut config =
            resolve_effective_config(derived.as_ref(), posto.as_ref(), adapter, layout);
        if let Some(posto) = &posto {
            let derived = derived.as_ref().map_or(&[][..], |derived| &derived.content);
            let found = settle_places(root, &mut config, derived, posto, io);
            if !found.is_empty() {
                config.diagnostics.get_or_insert_default().extend(found);
            }
        }
        adapter.settle(root, &mut config, io);
        config.layout.index_names = index_names(&config);
        Schemas {
            root: root.to_string(),
            project: adapter.kind(),
            config: Arc::new(config),
            derived,
            posto,
            error: (!errors.is_empty()).then(|| errors.join(" ")),
        }
    }

    /// Reads every source again. It's the same as before unless they say
    /// something else, which a change to one entry rarely makes them do.
    pub fn reload(
        self: &Arc<Self>,
        root: &str,
        adapter: &dyn ProjectAdapter,
        io: &dyn ProjectIo,
    ) -> Arc<Self> {
        let next = Self::load(root, adapter, io, Some(self));
        match next.config == self.config && next.error == self.error {
            true => self.clone(),
            false => Arc::new(next),
        }
    }

    /// Whether the framework's schemas exist to fall back on.
    pub fn has_derived(&self) -> bool {
        self.derived.is_some()
    }
}

fn load_derived_config(
    root: &str,
    adapter: &dyn ProjectAdapter,
    io: &dyn ProjectIo,
) -> Result<Option<SiteConfig>, String> {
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
/// missing, with a diagnostic; unreadable ones are errors.
fn load_posto_config(root: &str, io: &dyn ProjectIo) -> Result<Option<PostoConfig>, String> {
    let mut config = PostoConfig::default();
    if let Some(source) = io.read_text_file_optional(&format!("{root}/{POSTO_INDEX_PATH}"))? {
        let index = parse_posto_index(&source);
        config.collection_order = index.collection_order;
        config.media_sources = index.media_sources;
        config.media_folders = index.media_folders;
        config.frontmatter = index.frontmatter;
        config.diagnostics = check_posto_index(&source);
        config.newer = index.newer;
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
        // Whatever a newer version changed isn't a mistake.
        if !config.newer {
            let found = check_posto_collection(name, &source);
            config.diagnostics.extend(found);
        }
        if let Some(settings) = parse_posto_collection(&source) {
            config.collections.insert(name.to_string(), settings);
        }
    }
    Ok((config != PostoConfig::default()).then_some(config))
}

fn resolve_effective_config(
    derived: Option<&SiteConfig>,
    posto: Option<&PostoConfig>,
    adapter: &dyn ProjectAdapter,
    layout: SiteLayout,
) -> SiteConfig {
    let derived_config = derived.cloned().unwrap_or_default();
    let mut config = merge_posto_config(&derived_config, posto);
    if config.media.is_empty() {
        config.media = layout.media();
    }
    config.layout = layout;
    if let Some(posto) = posto {
        let mut found = posto.diagnostics.clone();
        // While the framework's collections aren't all known, any name may be
        // one of them.
        let unread = config.diagnostics.iter().flatten();
        let known = !unread
            .map(|unread| &unread.code)
            .any(|code| code == UNREAD_COLLECTIONS);
        if known && (derived.is_some() || !adapter.capabilities().derives_collections) {
            found.extend(check_posto_names(&config, posto));
        }
        if !found.is_empty() {
            config.diagnostics.get_or_insert_default().extend(found);
        }
    }
    config
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_core::posto::check::NEWER_VERSION;
    use posto_core::project::registry::project_adapter;
    use posto_core::{Collection, Diagnostic, DirFile, MediaEntry, PathKind};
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

    const POSTS: (&str, Option<&str>) = (
        "/site/.astro/collections/posts.schema.json",
        Some(r#"{"type":"object","properties":{"title":{"type":"string"}}}"#),
    );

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
        let notices: Vec<_> = schemas.config.diagnostics.iter().flatten().collect();
        assert_eq!(notices.len(), 3);
        assert!(notices[0]
            .message
            .contains("index.json: the file isn't valid JSON"));
        assert!(notices[1]
            .message
            .contains("bad.json: the file isn't valid JSON"));
        assert!(notices[2]
            .message
            .contains("good.json: the file has no effect"));
    }

    /// What a later Posto wrote still counts as far as this one reads it, and only
    /// its version is reported, as the rest may be right there.
    #[test]
    fn newer_settings_are_read_and_said_to_be_newer() {
        let posts =
            r#"{"displayName":"Writing","path":"posts","lead":1,"fields":{"a":{"type":"emoji"}}}"#;
        let index = r#"{"version":99,"collections":{"order":["posts","gone"]},"theme":{}}"#;
        let own = r#"{"version":99,"path":"posts","displayName":"Writing","lead":1,"fields":{"a":{"label":"A"}}}"#;
        for files in [
            vec![
                ("/site/.posto/index.json", Some(index)),
                ("/site/.posto/collections/posts.json", Some(posts)),
            ],
            vec![("/site/.posto/collections/posts.json", Some(own))],
        ] {
            let schemas = load(&files, None);
            assert_eq!(names(&schemas), ["posts"]);
            assert_eq!(schemas.config.content[0].label.as_deref(), Some("Writing"));
            let found: Vec<_> = schemas.config.diagnostics.iter().flatten().collect();
            assert_eq!(found.len(), 1, "{found:?}");
            assert_eq!(found[0].code, NEWER_VERSION);
        }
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
    fn settings_wait_for_a_framework_that_has_not_said_its_collections() {
        let settings = (
            "/site/.posto/collections/posts.json",
            Some(r#"{"displayName":"Writing"}"#),
        );
        let schemas = load_at("/site", ProjectType::Astro, &[settings], None);
        assert_eq!(schemas.config.diagnostics, None);
        let schemas = load_at("/site", ProjectType::Astro, &[settings, POSTS], None);
        assert_eq!(schemas.config.content[0].label.as_deref(), Some("Writing"));
    }

    #[test]
    fn media_folders_replace_the_conventional_one() {
        let index = r#"{"media":{"folders":[{"name":"photos","input":"static/photos","output":"/photos"}]}}"#;
        let schemas = load(&[("/site/.posto/index.json", Some(index))], None);
        let photos = media("photos", "static/photos", "/photos", None);
        assert_eq!(schemas.config.media, [photos]);
    }

    #[test]
    fn keeps_the_conventional_media_folder() {
        let schemas = load(&[], None);
        assert_eq!(
            schemas.config.media,
            [media("default", "public", "/", None)]
        );
    }

    #[test]
    fn an_unreadable_schema_keeps_the_last_good_one_for_the_same_site_only() {
        let good = load_at("/site", ProjectType::Astro, &[POSTS], None);
        assert_eq!(names(&good), ["posts"]);

        let broken = [(POSTS.0, None)];
        let schemas = load_at("/site", ProjectType::Astro, &broken, Some(&good));
        assert_eq!(names(&schemas), ["posts"]);
        assert!(schemas.error.is_some());

        let other = load_at(
            "/other",
            ProjectType::Astro,
            &[("/other/.astro/collections/posts.schema.json", None)],
            Some(&good),
        );
        assert!(names(&other).is_empty());
        assert!(other.error.is_some());

        let other = load_at("/site", ProjectType::Generic, &broken, Some(&good));
        assert!(names(&other).is_empty());
    }

    #[test]
    fn deleting_the_schemas_clears_them() {
        let good = load_at("/site", ProjectType::Astro, &[POSTS], None);
        let schemas = load_at("/site", ProjectType::Astro, &[], Some(&good));
        assert!(names(&schemas).is_empty());
        assert_eq!(schemas.error, None);
    }

    #[test]
    fn posto_settings_merge_onto_the_derived_collections() {
        let diagnostic = Diagnostic {
            feature: "derived-config".to_string(),
            collection: None,
            code: "fixture".to_string(),
            message: "Fixture diagnostic".to_string(),
        };
        let entry = |name: &str| Collection {
            name: name.to_string(),
            ..Collection::default()
        };
        let derived = SiteConfig {
            media: vec![media("framework", "public", "/", None)],
            content: vec![entry("posts"), entry("authors")],
            diagnostics: Some(vec![diagnostic]),
            ..SiteConfig::default()
        };
        let posto = PostoConfig {
            collection_order: Some(vec!["authors".to_string(), "posts".to_string()]),
            ..PostoConfig::default()
        };
        let adapter = project_adapter(ProjectType::Generic);
        let config =
            resolve_effective_config(Some(&derived), Some(&posto), adapter, SiteLayout::default());
        assert_eq!(config.media, derived.media);
        let order: Vec<_> = config.content.iter().map(|entry| entry.order).collect();
        assert_eq!(order, [Some(1.), Some(0.)]);
        assert_eq!(config.diagnostics, derived.diagnostics);

        let config = resolve_effective_config(None, None, adapter, SiteLayout::default());
        assert_eq!(
            config,
            SiteConfig {
                media: SiteLayout::default().media(),
                ..SiteConfig::default()
            }
        );
    }
}
