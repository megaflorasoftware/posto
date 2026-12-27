//! Content Collections: `content-collections.ts` defines a folder and a schema
//! for each collection. What it makes of the entries is up to the site's own
//! `transform`, and so are the pages.

use crate::body_syntax::{BodySyntax, TemplateSyntax};
use crate::js::ast::Arena;
use crate::js::eval::{Evaluator, External, Properties, Value};
use crate::js::modules::{Modules, Packages};
use crate::project::adapter::{DerivedConfig, InvalidationRule, InvalidationScope};
use crate::project::content_source::{BodyFile, Capabilities, ContentSource, SchemaSources};
use crate::project::detect::Marker;
use crate::project::entry_ids::STEM_ENTRY_IDS;
use crate::project::package_json::major_version;
use crate::project::schemas::content_config::{CollectionSource, Location};
use crate::project::schemas::fields::report_unread;
use crate::project::schemas::library::{Declared, Library};
use crate::project::schemas::options::{config_option, site_folder, texts};
use crate::project::schemas::SCRIPTS;
use crate::types::{ProjectIo, SiteConfig};
use crate::zod::{self, Framework, Schema, Version, ZodReader};
use serde_json::{json, Value as Json};

const PACKAGE: &str = "@content-collections/core";
const CONFIG: &str = "content-collections.ts";
/// The schemas that Fumadocs has for these.
const FUMADOCS: &str = r#"
import { z } from 'zod'
const text = () => z.string().optional()
const page = { title: z.string(), description: text(), icon: text(), full: z.boolean().optional() }
const meta = {
  title: text(), description: text(), pages: z.array(z.string()).optional(), icon: text(),
  root: z.boolean().optional(), defaultOpen: z.boolean().optional(),
}
export const createDocSchema = () => page
export const createMetaSchema = () => meta
export const frontmatterSchema = z.object(page)
export const metaSchema = z.object(meta)
"#;
const PACKAGES: Packages = &[
    ("@fumadocs/content-collections/configuration", FUMADOCS),
    ("@fumadocs/content-collections", FUMADOCS),
];

pub struct ContentCollections;

pub static CONTENT_COLLECTIONS: ContentCollections = ContentCollections;

struct SiteZod(Version);

impl<'a> Framework<'a> for SiteZod {
    fn version(&self, package: &str) -> Option<Version> {
        match package {
            "zod" | "" => Some(self.0),
            "zod/v3" => Some(Version::V3),
            "zod/v4" => Some(Version::V4),
            // The `z` that a schema's function was given before version 0.12.
            PACKAGE => Some(Version::V3),
            _ => None,
        }
    }

    fn schema(&self, _: &Evaluator<'_, 'a>, _: &Value<'a>) -> Option<Schema> {
        None
    }
}

struct Reader<'r, 'm, 'a> {
    root: &'r str,
    evaluator: Evaluator<'m, 'a>,
    zod: &'r SiteZod,
}

impl<'a> Reader<'_, '_, 'a> {
    /// The folder and file names of a collection, or the file of a singleton.
    fn location(&self, options: &Properties<'a>, is_one: bool) -> Result<Location, &'static str> {
        const PLACE: &str = "its folder can't be read from the content config";
        const OUTSIDE: &str = "its folder is outside the site";
        let place = |option: &str| match options.get(option) {
            Some(path) => match site_folder(&self.evaluator, self.root, path) {
                Some(path) => path.map_err(|()| OUTSIDE),
                None => Err(PLACE),
            },
            None => Err(PLACE),
        };
        if is_one {
            return Ok(Location::Folder {
                base: String::new(),
                include: vec![place("filePath")?],
                exclude: Vec::new(),
            });
        }
        let base = place("directory")?;
        let globs = |option: &str| match options.get(option) {
            Some(globs) => texts(&self.evaluator, globs),
            None => (!options.may_have(option)).then(Vec::new),
        };
        const GLOBS: &str = "the names of its files can't be read from the content config";
        let include = globs("include")
            .filter(|globs| !globs.is_empty())
            .ok_or(GLOBS)?;
        Ok(Location::Folder {
            base,
            include,
            exclude: globs("exclude").ok_or(GLOBS)?,
        })
    }

    fn collection(&self, value: &Value<'a>, library: &mut Library) -> Option<()> {
        let Value::Call(callee, args) = value else {
            return None;
        };
        let is_one = callee.is(&[PACKAGE], "defineSingleton");
        if !is_one && !callee.is(&[PACKAGE], "defineCollection") {
            return None;
        }
        let options = self.evaluator.value(args.first()?);
        let options = self.evaluator.properties(&options)?;
        let name = self.evaluator.text(options.get("name")?)?;
        let mut source = match self.location(&options, is_one) {
            Ok(location) => CollectionSource::new(location),
            Err(reason) => CollectionSource::unresolved(reason),
        };
        let reader = ZodReader::new(&self.evaluator, self.zod);
        let mut schema = match options.get("schema") {
            // Before version 0.12 it could be the fields, by a function of `z`.
            Some(Value::Function(function)) => {
                let z = Value::External(External {
                    package: PACKAGE.into(),
                    path: vec!["z".into()],
                });
                reader.object(&self.evaluator.apply(function, vec![z]))
            }
            Some(schema) => reader.schema(schema),
            None => json!({ zod::UNKNOWN: {} }),
        };
        // The document's body.
        if let Some(Json::Object(fields)) = schema.get_mut("properties") {
            fields.shift_remove("content");
        }
        library.regex_flags.extend(reader.regex_flags());
        source.set_schema(schema);
        library.collections.push(Declared::at(&name, source));
        Some(())
    }
}

fn read(root: &str, io: &dyn ProjectIo) -> Result<Option<Library>, String> {
    let path = format!("{root}/{CONFIG}");
    // An unreadable file is an error, not a site without a config.
    if io.read_text_file_optional(&path)?.is_none() {
        return Ok(None);
    }
    let arena = Arena::default();
    let modules = Modules::with_packages(&arena, io, PACKAGES);
    let evaluator = Evaluator::new(&modules);
    let valid = modules.module(&path).is_some_and(|module| module.valid);
    let list = |option: &str| {
        let list = config_option(&evaluator, &path, "defineConfig", option)?;
        evaluator.list(&list)
    };
    // It was called `collections` before version 0.14.
    let Some(list) = list("content").or_else(|| list("collections")) else {
        return Ok(Some(Library::unread(valid)));
    };
    let zod = SiteZod(match major_version(root, io, "zod") {
        Some(..4) => Version::V3,
        _ => Version::V4,
    });
    let mut library = Library::default();
    for collection in &list {
        let reader = Reader {
            root,
            // Each has its own limits, so one can't use up another's.
            evaluator: Evaluator::new(&modules),
            zod: &zod,
        };
        if reader.collection(collection, &mut library).is_none() {
            library.problem = Some("one of them is defined in a way Posto can't read".into());
        }
    }
    if !valid {
        library.problem = Library::unread(valid).problem;
    }
    Ok(Some(library))
}

impl ContentSource for ContentCollections {
    fn name(&self) -> &'static str {
        "content-collections"
    }

    fn markers(&self) -> Vec<Marker> {
        vec![Marker::Config(CONFIG), Marker::Package(PACKAGE)]
    }

    fn load_derived_config(
        &self,
        root: &str,
        io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String> {
        read(root, io).map(|library| library.map(Library::into_config))
    }

    fn settle(&self, _root: &str, config: &mut SiteConfig, _io: &dyn ProjectIo) {
        report_unread(config, None);
    }

    fn body_syntax(&self, file: &BodyFile) -> BodySyntax {
        BodySyntax::for_markdown(file.path, TemplateSyntax::NONE, None)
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
            // `_meta.path`, by which documents are joined.
            entry_ids: Some(&STEM_ENTRY_IDS),
            ..Capabilities::default()
        }
    }

    fn content_invalidations(&self, _config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let paths = SCRIPTS.iter().chain(&["package.json"]).copied();
        vec![InvalidationRule::new(
            InvalidationScope::DerivedConfig,
            paths,
        )]
    }

    fn generated_paths(&self, _root: &str, _io: &dyn ProjectIo) -> Vec<String> {
        vec![".content-collections".into()]
    }
}
