//! A content library that doesn't exist, to try what one can be. Its config has
//! a line for each collection: its name and folder, and the collection that
//! `related` refers to.

use posto_core::body_syntax::{TemplateSyntax, UnknownSyntax};
use posto_core::project::adapter::{DerivedConfig, InvalidationRule, InvalidationScope};
use posto_core::project::content_source::{
    BodyFile, Capabilities, ContentSource, NewEntry, SchemaSources, StartingContent,
};
use posto_core::project::detect::Marker;
use posto_core::project::entry_ids::{EntryFile, EntryIdSource};
use posto_core::project::routes::{FileRoute, SiteFiles};
use posto_core::schema::matching::match_entry;
use posto_core::{
    BodySyntax, Collection, Diagnostic, Field, FieldOptions, IdScheme, ProjectIo, SiteConfig,
};
use regex::Regex;
use std::sync::LazyLock;

const CONFIG: &str = "notes.config";

pub struct Notes;

pub static NOTES: Notes = Notes;

/// The syntax of MDC, which Vue's components have in Markdown.
pub static MDC: UnknownSyntax = UnknownSyntax {
    blocks: &[r"(:{2,})[a-zA-Z][\w-]*(?:\{.*\})?\s*$"],
    inline: &[r":[a-zA-Z][\w-]*(?:\[[^\]\n]*\](?:\{[^}\n]*\})?|\{[^}\n]*\})"],
};

/// `notes:` and the number that a file starts with, or its `key`.
#[derive(Debug)]
struct NoteIds;

impl EntryIdSource for NoteIds {
    fn derive(&self, entry: &EntryFile) -> String {
        let own = entry
            .site
            .map(|(config, collection)| config.own_name(&collection.name));
        let name = entry.path.split('.').next().unwrap_or(entry.path);
        format!(
            "{}:{}",
            own.unwrap_or("?"),
            entry.field("key").unwrap_or(name)
        )
    }

    fn calls(&self) -> &[Regex] {
        static CALLS: LazyLock<[Regex; 1]> = LazyLock::new(|| {
            [Regex::new(r#"note\("(?P<collection>[^"]+)", "(?P<id>[^"]+)"\)"#).unwrap()]
        });
        &*CALLS
    }
}

impl ContentSource for Notes {
    fn name(&self) -> &'static str {
        "notes"
    }

    fn markers(&self) -> Vec<Marker> {
        vec![Marker::Config(CONFIG)]
    }

    fn load_derived_config(
        &self,
        root: &str,
        io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String> {
        let Some(source) = io.read_text_file_optional(&format!("{root}/{CONFIG}"))? else {
            return Ok(None);
        };
        let content = source.lines().map(|line| {
            let mut words = line.split(' ').map(str::to_string);
            let mut next = || words.next().unwrap_or_default();
            let (name, path, related) = (next(), next(), next());
            let field = |name: &str, kind: &str, options: FieldOptions| Field {
                name: name.into(),
                kind: kind.into(),
                options,
                ..Field::default()
            };
            let to = FieldOptions {
                collection: Some(related),
                id_scheme: Some(IdScheme::Framework),
                ..FieldOptions::default()
            };
            Collection {
                name,
                path,
                fields: vec![
                    field("title", "string", FieldOptions::default()),
                    field("related", "reference", to),
                ],
                ..Collection::default()
            }
        });
        let content: Vec<_> = content.collect();
        let diagnostics = content.iter().map(|collection| Diagnostic {
            feature: "collections".into(),
            collection: Some(collection.name.clone()),
            code: "test".into(),
            message: format!("Write .posto/collections/{}.json.", collection.name),
        });
        Ok(Some(DerivedConfig {
            diagnostics: diagnostics.collect(),
            config: SiteConfig {
                content,
                ..SiteConfig::default()
            },
        }))
    }

    /// Goes over every collection on purpose, though only its own are to change.
    fn settle(&self, _root: &str, config: &mut SiteConfig, _io: &dyn ProjectIo) {
        for collection in &mut config.content {
            collection.filename_fallback = Some("{primary}.note.md".into());
        }
    }

    fn body_syntax(&self, file: &BodyFile) -> BodySyntax {
        let templates = TemplateSyntax {
            output: true,
            ..TemplateSyntax::NONE
        };
        // What it is can depend on the site's files.
        let plain = file
            .io
            .read_text_file_optional(&format!("{}/plain", file.root));
        BodySyntax {
            unknown: plain.is_ok_and(|plain| plain.is_none()).then_some(&MDC),
            ..BodySyntax::for_markdown(file.path, templates, None)
        }
    }

    fn schema_sources(&self, _root: &str, _io: &dyn ProjectIo) -> Option<SchemaSources> {
        Some(SchemaSources {
            definitions: vec![CONFIG.into()],
            generated: None,
        })
    }

    fn starting_content(
        &self,
        _entry: &NewEntry,
        _io: &dyn ProjectIo,
    ) -> Result<Option<StartingContent>, String> {
        Ok(Some(StartingContent {
            content: "---\nkind: note\n---\n".into(),
            ..StartingContent::default()
        }))
    }

    fn entry_name(&self, _path: &str, wanted: &str) -> String {
        format!("1.{wanted}")
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            derives_collections: true,
            entry_ids: Some(&NoteIds),
            ..Capabilities::default()
        }
    }

    fn entry_routes(&self, site: &SiteFiles) -> Vec<FileRoute> {
        let files = site.groups.iter().flat_map(|group| &group.files);
        let own = files.filter(|file| {
            let entry = match_entry(site.config, site.root, &file.path);
            let origin = entry.and_then(|entry| site.config.sources.get(&entry.name));
            origin.is_some_and(|origin| origin.source == self.name())
        });
        let page = |path: &str| path.replacen(site.root, "", 1);
        own.map(|file| FileRoute::new(file.key(), &page(&file.path), false))
            .collect()
    }

    fn content_invalidations(&self, _config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        vec![InvalidationRule::new(
            InvalidationScope::DerivedConfig,
            [CONFIG],
        )]
    }

    fn generated_paths(&self, _root: &str, _io: &dyn ProjectIo) -> Vec<String> {
        vec![".notes".into(), "public/notes".into()]
    }
}
