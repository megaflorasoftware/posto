//! Fumadocs MDX: folders of pages, with `meta.json` files that order and name
//! those. `source.config.ts` defines them, and from version 15 so can any module of
//! the app. The module that gives them to `loader()` says where the pages are.

use crate::body_syntax::{BodySyntax, TemplateSyntax};
use crate::js::ast::Arena;
use crate::js::eval::{Evaluator, Properties, Value};
use crate::js::modules::{Modules, Packages};
use crate::js::JsValue;
use crate::project::adapter::{DerivedConfig, InvalidationRule, InvalidationScope};
use crate::project::content_source::{BodyFile, Capabilities, ContentSource, SchemaSources};
use crate::project::detect::Marker;
use crate::project::entry_ids::STEM_ENTRY_IDS;
use crate::project::package_json::major_version;
use crate::project::routes::{split_path, FileRoute, SiteFiles};
use crate::project::schemas::content_config::{CollectionSource, Location};
use crate::project::schemas::fields::report_unread;
use crate::project::schemas::library::{entry_routes, page_folder, Declared, Library};
use crate::project::schemas::options::{site_folder, texts};
use crate::project::schemas::SCRIPTS;
use crate::types::{PageFolder, ProjectIo, SiteConfig};
use crate::zod::{self, Framework, Schema, Version, ZodReader};
use regex::Regex;
use serde_json::json;
use std::collections::HashSet;
use std::sync::LazyLock;

const PACKAGE: &str = "fumadocs-mdx";
const MACRO: &str = "fumadocs-mdx/macro";
const CONFIG: &str = "source.config.ts";
/// Where sites have the module with their `loader()`, relative to the site.
/// Fumadocs' own templates use `lib/source.ts`.
const LIBRARIES: [&str; 3] = ["lib", "src/lib", "app/lib"];
const MODULES: [&str; 3] = ["app/source.ts", "src/app/source.ts", "src/source.ts"];
/// How many modules are looked through for collections.
const MAX_MODULES: usize = 200;

pub struct Fumadocs;

pub static FUMADOCS: Fumadocs = Fumadocs;

/// The fields that pages and the files beside them have, without those that only
/// tools write.
const SCHEMA: &str = "
import { z } from 'zod'
const text = () => z.string().optional()
export const pageSchema = z.object({
  title: text(), description: text(), icon: text(), full: z.boolean().optional(),
})
export const metaSchema = z.object({
  title: text(), description: text(), pages: z.array(z.string()).optional(), icon: text(),
  root: z.union([z.boolean(), z.string()]).optional(), defaultOpen: z.boolean().optional(),
})";

/// `fumadocs` in what these give tells a collection from other objects.
macro_rules! define {
    ($usual:literal) => {
        concat!(
            "
import { z } from 'zod'
import * as schemas from 'fumadocs-core/source/schema'
export const metaSchema = schemas.metaSchema
export const pageSchema = schemas.pageSchema
export const frontmatterSchema = schemas.pageSchema.extend({ title: z.string() })
export const defineCollections = options => ({ ...options, fumadocs: true })
export const defineDocs = (options = {}) => {
  const dir = options.dir ?? 'content/docs'
  const docs = { type: 'doc', dir, schema: ",
            $usual,
            ", ...options.docs, fumadocs: true }
  const meta = { type: 'meta', dir, schema: metaSchema, ...options.meta, fumadocs: true }
  return { docs, meta, fumadocs: true }
}"
        )
    };
}

const PACKAGES: Packages = &[
    ("fumadocs-core/source/schema", SCHEMA),
    ("fumadocs-mdx/config", define!("pageSchema")),
    (MACRO, define!("pageSchema")),
];
/// Before version 15, every page needed a title.
const OLD_PACKAGES: Packages = &[
    ("fumadocs-core/source/schema", SCHEMA),
    ("fumadocs-mdx/config", define!("frontmatterSchema")),
    ("fumadocs-mdx/config/zod-3", define!("frontmatterSchema")),
];

struct SiteZod(Version);

impl<'a> Framework<'a> for SiteZod {
    fn version(&self, package: &str) -> Option<Version> {
        match package {
            "zod" | "" => Some(self.0),
            "zod/v3" => Some(Version::V3),
            "zod/v4" => Some(Version::V4),
            _ => None,
        }
    }

    fn schema(&self, _: &Evaluator<'_, 'a>, _: &Value<'a>) -> Option<Schema> {
        None
    }
}

/// The files of a collection that doesn't say which it has.
const PAGES: &str = "**/*.{mdx,md}";
const META: &str = "**/*.{json,yaml}";

/// Leaves out the collections of `meta.json` files, which order and name the pages
/// of the folder they're in. As entries they would all be called the same. One
/// with a folder of its own has the site's data.
fn without_settings(library: &mut Library) {
    let folder = |declared: &Declared| match &declared.source.location {
        Location::Folder { base, .. } => Some(base.clone()),
        _ => None,
    };
    let is_pages = |declared: &&Declared| declared.extension.is_some();
    let pages: Vec<String> = library
        .collections
        .iter()
        .filter(is_pages)
        .filter_map(folder)
        .collect();
    library.collections.retain(|declared| {
        is_pages(&declared) || folder(declared).is_none_or(|own| !pages.contains(&own))
    });
}

struct Reader<'r, 'm, 'a> {
    root: &'r str,
    evaluator: Evaluator<'m, 'a>,
    zod: &'r SiteZod,
}

impl<'a> Reader<'_, '_, 'a> {
    fn location(&self, options: &Properties<'a>, is_meta: bool) -> Result<Location, &'static str> {
        let base = options.get("dir");
        let base = base.and_then(|dir| site_folder(&self.evaluator, self.root, dir));
        let base = base
            .ok_or("its folder can't be read from the config")?
            .map_err(|()| "its folder is outside the site")?;
        let files = match options.get("files") {
            Some(files) => texts(&self.evaluator, files),
            None if options.may_have("files") => None,
            None => Some(vec![if is_meta { META } else { PAGES }.to_string()]),
        };
        let files = files.ok_or("the names of its files can't be read from the config")?;
        let (exclude, include): (Vec<_>, Vec<_>) =
            files.into_iter().partition(|glob| glob.starts_with('!'));
        Ok(Location::Folder {
            base,
            include,
            exclude: exclude.iter().map(|glob| glob[1..].to_string()).collect(),
        })
    }

    fn is_meta(&self, options: &Properties<'a>) -> bool {
        let kind = options.get("type");
        let kind = kind.and_then(|kind| self.evaluator.text(kind));
        kind.as_deref() == Some("meta")
    }

    fn collection(&self, name: &str, options: &Properties<'a>, library: &mut Library) {
        let is_meta = self.is_meta(options);
        let source = match self.location(options, is_meta) {
            Ok(location) => CollectionSource::new(location),
            Err(reason) => CollectionSource::unresolved(reason),
        };
        let mut declared = Declared::at(name, source);
        declared.extension = (!is_meta).then_some("mdx");
        let reader = ZodReader::new(&self.evaluator, self.zod);
        let schema = match options.get("schema") {
            // One for each file, by its path.
            Some(Value::Function(function)) => {
                Some(reader.schema(&self.evaluator.apply(function, vec![Value::Given])))
            }
            Some(schema) => Some(reader.schema(schema)),
            None if options.may_have("schema") => Some(json!({ zod::UNKNOWN: {} })),
            None => None,
        };
        library.regex_flags.extend(reader.regex_flags());
        if let Some(schema) = schema {
            declared.source.set_schema(schema);
        }
        library.collections.push(declared);
    }

    /// Adds what a name in a module stands for, if that's a collection.
    fn declaration(&self, name: &str, value: &Value<'a>, library: &mut Library) {
        let is_known = |name: &str| library.collections.iter().any(|known| known.name == name);
        if is_known(name) {
            return;
        }
        let Some(options) = self.evaluator.properties(value) else {
            return;
        };
        let marked = options.get("fumadocs");
        let marked = marked.and_then(|marked| self.evaluator.scalar(marked));
        if marked != Some(JsValue::Bool(true)) {
            return;
        }
        let part = |part: &str| self.evaluator.properties(options.get(part)?);
        match (part("docs"), part("meta")) {
            // Its `meta.json` files are settings of the folders with the pages.
            (Some(docs), Some(_)) => self.collection(name, &docs, library),
            _ => self.collection(name, &options, library),
        }
    }
}

/// The modules besides the config that can define collections, or give them to
/// `loader()`.
fn app_modules(root: &str, io: &dyn ProjectIo) -> Vec<String> {
    let found = LIBRARIES.iter().flat_map(|folder| {
        let listed = io.list_dir_files_optional(&format!("{root}/{folder}"), &["ts", "tsx"]);
        listed.ok().flatten().into_iter().flatten()
    });
    let modules = MODULES.iter().map(|path| format!("{root}/{path}"));
    let found = modules.chain(found.map(|file| file.path));
    let mut found: Vec<_> = found
        .take(MAX_MODULES)
        .filter(|path| {
            let source = io.read_text_file_optional(path).ok().flatten();
            source.is_some_and(|source| {
                [MACRO, "fumadocs-core/source"]
                    .iter()
                    .any(|package| source.contains(package))
            })
        })
        .collect();
    found.sort();
    found
}

/// The collections that a module gives to `loader()`, and the address that their
/// pages are under. Only where Fumadocs makes the rest of it.
fn loaders<'a>(evaluator: &Evaluator<'_, 'a>, module: &str) -> Vec<(String, String)> {
    static NAMES: LazyLock<[Regex; 2]> = LazyLock::new(|| {
        [
            r"\b(\w+)\s*\.\s*toFumadocsSource\(",
            r"\b(?:createMDXSource|toFumadocsSource)\(\s*(\w+)",
        ]
        .map(|names| Regex::new(names).expect("sources"))
    });
    let mut found = Vec::new();
    for value in evaluator.variables(module) {
        let Value::Call(callee, args) = &value else {
            continue;
        };
        if !callee.is(&["fumadocs-core/source"], "loader") {
            continue;
        }
        let mut given = args.iter();
        let options = given.find_map(|arg| {
            let options = evaluator.properties(&evaluator.value(arg))?;
            options.may_have("baseUrl").then_some(options)
        });
        let Some(options) = options else { continue };
        let has_own = ["url", "slugs", "i18n"].iter();
        let base = options.get("baseUrl");
        let base = base.and_then(|base| evaluator.text(base));
        let Some(base) = base.filter(|_| !has_own.clone().any(|name| options.may_have(name)))
        else {
            continue;
        };
        for arg in args {
            let written = evaluator.written(arg);
            for names in NAMES.iter() {
                let names = names.captures_iter(written);
                found.extend(names.map(|name| (name[1].to_string(), base.clone())));
            }
        }
    }
    found
}

fn read(root: &str, io: &dyn ProjectIo) -> Result<Library, String> {
    let mut library = Library::default();
    let version = major_version(root, io, PACKAGE);
    let packages = match version {
        Some(..15) => OLD_PACKAGES,
        _ => PACKAGES,
    };
    let zod = SiteZod(match major_version(root, io, "zod") {
        Some(..4) => Version::V3,
        _ => Version::V4,
    });
    let arena = Arena::default();
    let modules = Modules::with_packages(&arena, io, packages);
    let evaluator = Evaluator::new(&modules);
    let config = format!("{root}/{CONFIG}");
    // An unreadable file is an error, not a site without a config.
    let has_config = io.read_text_file_optional(&config)?.is_some();
    let others = app_modules(root, io);
    let is_valid = |path: &str| modules.module(path).is_none_or(|module| module.valid);
    for path in has_config.then_some(&config).into_iter().chain(&others) {
        for (name, value) in evaluator.declarations(path) {
            let reader = Reader {
                root,
                // Each has its own limits, so one can't use up another's.
                evaluator: Evaluator::new(&modules),
                zod: &zod,
            };
            reader.declaration(&name, &value, &mut library);
        }
    }
    let is_defined = !library.collections.is_empty();
    without_settings(&mut library);
    for path in &others {
        for (name, url) in loaders(&evaluator, path) {
            let mut known = library.collections.iter_mut();
            let known = known.find(|known| known.name == name && known.pages.is_empty());
            let Some(known) = known else { continue };
            if let Location::Folder { base, .. } = &known.source.location {
                known.pages.push(PageFolder {
                    path: match base.as_str() {
                        "" => String::new(),
                        base => format!("{base}/"),
                    },
                    url,
                });
            }
        }
    }
    if has_config && !is_valid(&config) {
        library.problem = Library::unread(false).problem;
    } else if !is_defined {
        library.problem = Some(format!(
            "it finds none in {CONFIG}, or in the modules in lib and src/lib"
        ));
    }
    Ok(library)
}

/// The path of a page, whose folders in parentheses only group others.
fn page_path(folder: &PageFolder, inside: &str) -> String {
    let (folders, name, _) = split_path(inside);
    let is_group = |name: &&str| name.len() > 2 && name.starts_with('(') && name.ends_with(')');
    let base = folder.url.split('/');
    let parts = base.chain(folders.split('/').filter(|name| !is_group(name)));
    let parts = parts.chain((name != "index").then_some(name));
    let parts: Vec<_> = parts.filter(|part| !part.is_empty()).collect();
    format!("/{}", parts.join("/"))
}

impl ContentSource for Fumadocs {
    fn name(&self) -> &'static str {
        "fumadocs"
    }

    fn markers(&self) -> Vec<Marker> {
        vec![Marker::Package(PACKAGE)]
    }

    fn load_derived_config(
        &self,
        root: &str,
        io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String> {
        read(root, io).map(|library| Some(library.into_config()))
    }

    fn settle(&self, _root: &str, config: &mut SiteConfig, _io: &dyn ProjectIo) {
        report_unread(config, None);
    }

    fn body_syntax(&self, file: &BodyFile) -> BodySyntax {
        BodySyntax::for_markdown(file.path, TemplateSyntax::NONE, None)
    }

    /// An image is imported by its place in the static folder, so with the base in
    /// it the file isn't found, and the page can't be built.
    fn adds_base(&self) -> bool {
        true
    }

    fn schema_sources(&self, _root: &str, _io: &dyn ProjectIo) -> Option<SchemaSources> {
        Some(SchemaSources {
            definitions: vec![CONFIG.into()],
            generated: None,
        })
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            derives_collections: true,
            entry_ids: Some(&STEM_ENTRY_IDS),
            ..Capabilities::default()
        }
    }

    fn entry_routes(&self, site: &SiteFiles) -> Vec<FileRoute> {
        let mut routes = entry_routes(site, self.name(), &|collection, path| {
            let (folder, inside) = page_folder(&collection.pages, path)?;
            Some(page_path(folder, inside))
        });
        // `guide/index.mdx` makes way for `guide.mdx`.
        let is_index = |route: &FileRoute| split_path(&route.file).1 == "index";
        let others = routes.iter().filter(|route| !is_index(route));
        let taken: HashSet<String> = others.map(|route| route.route.clone()).collect();
        for route in routes.iter_mut().filter(|route| is_index(route)) {
            if taken.contains(&route.route) {
                route.route.push_str("/index");
            }
        }
        routes
    }

    fn content_invalidations(&self, _config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let paths = SCRIPTS.iter().chain(&["package.json"]).copied();
        vec![InvalidationRule::new(
            InvalidationScope::DerivedConfig,
            paths,
        )]
    }

    fn generated_paths(&self, _root: &str, _io: &dyn ProjectIo) -> Vec<String> {
        vec![".source".into()]
    }
}
