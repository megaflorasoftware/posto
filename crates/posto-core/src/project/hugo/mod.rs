//! The adapter for Hugo. A site is usable without any `.posto/` files: its
//! sections are collections, and their fields what its pages have.

pub(crate) mod archetype;
mod cascade;
pub(crate) mod config;
mod content;
mod layout;
mod permalinks;
mod routes;
mod shortcodes;

use crate::body_syntax::{BodySyntax, TemplateSyntax};
use crate::paths::{extension, joined, name_of};
use crate::project::adapter::{DerivedConfig, InvalidationRule, InvalidationScope, ProjectAdapter};
use crate::project::content_source::{
    BodyFile, Capabilities, ContentSource, NewEntry, StartingContent,
};
use crate::project::data_document::data_document_format;
use crate::project::detect::{FoundConfig, Marker, ProjectType};
use crate::project::dev_server::{FrameworkServer, Tool};
use crate::project::entry_ids::{EntryFile, EntryIdSource};
use crate::project::layout::SiteLayout;
use crate::project::page_names::PageNames;
use crate::project::routes::{FileRoute, PageList, SiteFiles};
use crate::project::settings::{base_path, folder_or, toml_settings, with_output};
use crate::types::{IdScheme, ProjectIo, SiteConfig};
use archetype::{render, Archetype, Page, BUILT_IN};
use config::{split_language, HugoConfig, CONFIGS, DEVELOPMENT, OLD_CONFIGS, PRODUCTION};
use layout::hugo_layout;
use regex::Regex;
use routes::{hugo_page_list, hugo_routes};
use serde_json::{Map, Value};
use shortcodes::HUGO_SHORTCODES;
use std::sync::{Arc, LazyLock};

static HUGO: Tool = Tool {
    program: "hugo",
    label: "Hugo",
    // It has no --version.
    version_argument: "version",
    missing: "Not found. Install it as described at gohugo.io/installation \
              (on a Mac: brew install hugo), then retry.",
    packages: None,
};

pub struct HugoAdapter;

pub static HUGO_ADAPTER: HugoAdapter = HugoAdapter;

/// A file's name without its extension, and the language at the end of it:
/// `first` and `fr` of `first.fr.md`, for a site with French.
fn name_and_language<'n>(name: &'n str, languages: &[String]) -> (&'n str, String) {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let is_known = |code: &str| languages.iter().any(|known| known == code);
    split_language(stem, is_known).unwrap_or((stem, String::new()))
}

fn languages_of<'a>(entry: &EntryFile<'a>) -> &'a [String] {
    entry.site.map_or(&[], |(config, _)| &config.name_languages)
}

/// Hugo knows a page by its place in the content, and a term by its name,
/// which is also that of the folder with its page.
#[derive(Debug)]
struct HugoEntryIds;

impl EntryIdSource for HugoEntryIds {
    fn derive(&self, entry: &EntryFile) -> String {
        let (folder, name) = entry.path.rsplit_once('/').unwrap_or(("", entry.path));
        match name_and_language(name, languages_of(entry)).0 {
            "index" | "_index" => folder.to_string(),
            name if folder.is_empty() => name.to_string(),
            name => format!("{folder}/{name}"),
        }
    }

    /// `first.fr.md` is another page than `first.md`, and `first.html` isn't.
    fn unique(&self, entry: &EntryFile) -> String {
        let (_, language) = name_and_language(name_of(entry.path), languages_of(entry));
        format!("{}.{language}", self.derive(entry))
    }
}

/// What `ref` and `relref` can call the page with this file in the content.
fn names_of(path: &str, languages: &[String]) -> Vec<String> {
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    let (stem, _) = name_and_language(name, languages);
    let with_all = |page: &str, ends: &[&str]| {
        let short = name_of(page);
        let names = ends.iter().flat_map(|end| {
            [
                format!("/{page}{end}"),
                format!("{page}{end}"),
                format!("{short}{end}"),
            ]
        });
        names.collect()
    };
    match stem {
        "index" | "_index" if !folder.is_empty() => {
            with_all(folder, &["", "/", &format!("/{name}"), &format!("/{stem}")])
        }
        _ => with_all(
            &joined(folder, stem),
            &["", &format!(".{}", extension(name).unwrap_or("md"))],
        ),
    }
}

fn read_config(root: &str, io: &dyn ProjectIo) -> HugoConfig {
    HugoConfig::read(root, DEVELOPMENT, io)
}

impl ProjectAdapter for HugoAdapter {
    fn kind(&self) -> ProjectType {
        ProjectType::Hugo
    }

    fn content(&self) -> Option<&'static dyn ContentSource> {
        Some(&HUGO_ADAPTER)
    }

    fn markers(&self) -> Vec<Marker> {
        let configs = CONFIGS.into_iter().map(Marker::Config);
        // Others have a config by its old names. Zola's has a `base_url`.
        let is_own = |found: &FoundConfig| {
            let has_layout = found.has_folder("content") || found.has_folder("archetypes");
            let base_url = |settings: &Map<String, Value>| settings.contains_key("base_url");
            has_layout && !toml_settings(found.source).as_ref().is_some_and(base_url)
        };
        let old = OLD_CONFIGS.map(|path| Marker::SharedConfig(path, is_own));
        configs
            .chain([Marker::ConfigFolder("config/_default")])
            .chain(old)
            .chain(["content", "archetypes"].map(Marker::Nearby))
            .collect()
    }

    /// Its config can be split over folders, and a theme has a config of its
    /// own, and often an example site.
    fn own_folders(&self) -> &'static [&'static str] {
        &["themes", "config"]
    }

    fn layout(&self, root: &str, io: &dyn ProjectIo) -> SiteLayout {
        let base = self.dev_server(root, io).map(|server| server.base_path);
        hugo_layout(
            root,
            &read_config(root, io),
            base.unwrap_or_default(),
            io,
            &self.output_paths(root, io),
        )
    }

    fn invalidations(&self, config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let rule = |refresh, paths: &[&str]| {
            let settings = CONFIGS.iter().chain(&["config.*", "config/**"]);
            InvalidationRule::new(refresh, settings.chain(paths).copied())
        };
        // The fields of a collection are what its entries have, and a new
        // folder can be a section.
        let described = ["content/**", "**archetypes/**", "data/**"];
        let mut derived = rule(InvalidationScope::DerivedConfig, &described);
        if let Some(config) = config {
            let places = config.content.iter().map(|entry| {
                let file = entry.data_file.as_ref();
                file.map_or(&entry.path, |file| &file.path)
            });
            let places = places.filter(|place| !place.is_empty());
            derived
                .paths
                .extend(places.map(|place| format!("{place}**")));
            let folders = config.languages.iter();
            let folders = folders.filter_map(|language| language.folder.as_ref());
            derived
                .paths
                .extend(folders.map(|path| format!("{path}/**")));
        }
        vec![
            rule(InvalidationScope::SiteUrl, &["package.json", "**CNAME"]),
            derived,
            // Pages count too, but only when their fields change. Listing the
            // files finds that out.
            rule(InvalidationScope::Routes, &["**.html"]),
            // The config says which themes have more shortcodes.
            rule(
                InvalidationScope::ComponentSchemas,
                &["**shortcodes/**", "_vendor/modules.txt"],
            ),
        ]
    }

    fn file_routes(&self, site: &SiteFiles) -> Vec<FileRoute> {
        hugo_routes(site, &read_config(site.root, site.io))
    }

    fn page_list(&self, root: &str, io: &dyn ProjectIo) -> Option<PageList> {
        Some(hugo_page_list(root, io))
    }

    fn site_address(&self, root: &str, io: &dyn ProjectIo) -> Option<String> {
        HugoConfig::read(root, PRODUCTION, io).text("baseURL")
    }

    fn dev_server(&self, root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
        Ok(FrameworkServer {
            // From memory, or it would leave pages that link to localhost in
            // public/.
            command: Some(
                "hugo server --port {port} --renderToMemory --buildDrafts --buildFuture".into(),
            ),
            plain_files: false,
            tool: Some(&HUGO),
            single: None,
            base_path: base_path(read_config(root, io).text("baseURL")),
        })
    }

    fn output_paths(&self, root: &str, io: &dyn ProjectIo) -> Vec<String> {
        with_output(
            folder_or(read_config(root, io).text("publishDir"), "public"),
            &["resources", ".hugo_build.lock"],
        )
    }

    fn package_folders(&self, root: &str, io: &dyn ProjectIo) -> Vec<String> {
        vec![read_config(root, io).themes_folder()]
    }
}

impl ContentSource for HugoAdapter {
    fn name(&self) -> &'static str {
        self.kind().as_str()
    }

    fn load_derived_config(
        &self,
        root: &str,
        io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String> {
        content::derived_config(root, &read_config(root, io), io).map(Some)
    }

    fn body_syntax(&self, file: &BodyFile) -> BodySyntax {
        BodySyntax::for_markdown(file.path, TemplateSyntax::HUGO, Some(file.shortcodes))
    }

    fn starting_content(
        &self,
        entry: &NewEntry,
        io: &dyn ProjectIo,
    ) -> Result<Option<StartingContent>, String> {
        // It isn't a page.
        if data_document_format(entry.path).is_some() {
            return Ok(None);
        }
        let config = read_config(entry.root, io);
        let folders = config.content_folders();
        let found = folders.iter().find_map(|folder| {
            let inside = entry.path.strip_prefix(&folder.path)?;
            let inside = inside.strip_prefix('/')?;
            Some(match folder.section.as_str() {
                "" => inside.to_string(),
                section => format!("{section}/{inside}"),
            })
        });
        let Some(path) = found else {
            return Ok(None);
        };
        let section = path.split_once('/').map_or("", |(section, _)| section);
        let folder = entry.path.rsplit_once('/').map_or("", |(folder, _)| folder);
        let is_folder = entry
            .path
            .rsplit('/')
            .next()
            .is_some_and(|name| name.starts_with("index."));
        // A page at the top that's a folder has no section either.
        let section = match is_folder && path.matches('/').count() == 1 {
            true => "",
            false => section,
        };
        let found = Archetype::find(entry.root, &config, section, is_folder, io);
        let (source, files) = match found {
            Some(archetype) => (archetype.source, archetype.files),
            None => (BUILT_IN.to_string(), Vec::new()),
        };
        let rendered = render(
            &source,
            &Page {
                config: &config,
                path: &path,
                now: entry.now,
            },
        );
        let prefix = format!("{}/", entry.root);
        let notices = (!rendered.left_out.is_empty()).then(|| {
            format!(
                "Posto left out of the new file what it can't work out from the site's \
                 archetype: {}.",
                rendered.left_out.join(", ")
            )
        });
        Ok(Some(StartingContent {
            content: rendered.content,
            files: files
                .into_iter()
                .map(|(from, inside)| {
                    let from = from.strip_prefix(&prefix).unwrap_or(&from).to_string();
                    (from, format!("{folder}/{inside}"))
                })
                .collect(),
            notices: notices.into_iter().collect(),
        }))
    }

    /// An entry's path means nothing to Hugo, which has names for them.
    fn settle(&self, _root: &str, config: &mut SiteConfig, _io: &dyn ProjectIo) {
        config.for_each_field(&mut |field| {
            if field.kind == "reference" && field.options.value.is_none() {
                field.options.id_scheme = Some(IdScheme::Framework);
            }
        });
    }

    fn page_names(&self, root: &str, io: &dyn ProjectIo) -> Option<PageNames> {
        static LINKS: LazyLock<Regex> = LazyLock::new(|| {
            let shortcode = r#"\{\{[<%]\s*(?:rel)?ref\s+(?:path\s*=\s*)?["`]"#;
            let function = r#"\b(?:(?:[Rr]el)?[Rr]ef\s+\S+|GetPage)\s+["`]"#;
            Regex::new(&format!(r#"(?:{shortcode}|{function})(?P<page>[^"`\n]+)"#)).expect("refs")
        });
        let config = read_config(root, io);
        let folders = config.content_folders().into_iter();
        let languages = config.name_languages();
        Some(PageNames {
            folders: folders.map(|folder| folder.path).collect(),
            links: &LINKS,
            of: Arc::new(move |path| names_of(path, &languages)),
        })
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            derives_collections: true,
            component_blocks: Some(&HUGO_SHORTCODES),
            entry_ids: Some(&HugoEntryIds),
        }
    }
}
