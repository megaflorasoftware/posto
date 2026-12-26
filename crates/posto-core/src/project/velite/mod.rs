//! Velite: `velite.config.ts` names the files of each collection and a schema,
//! made with Velite's own zod. What it makes of them is up to the site, and so
//! are the pages.

use crate::body_syntax::{BodySyntax, TemplateSyntax};
use crate::js::ast::Arena;
use crate::js::eval::{Evaluator, Properties, Value};
use crate::js::modules::{Modules, Packages};
use crate::js::JsValue;
use crate::paths::joined;
use crate::project::adapter::{DerivedConfig, InvalidationRule, InvalidationScope};
use crate::project::astro::collections::{entry_extensions, is_markdown};
use crate::project::content_source::{BodyFile, Capabilities, ContentSource, SchemaSources};
use crate::project::data_document::{data_document_format, parse_data_document};
use crate::project::detect::Marker;
use crate::project::entry_ids::STEM_ENTRY_IDS;
use crate::project::schemas::content_config::{CollectionSource, Location};
use crate::project::schemas::fields::report_unread;
use crate::project::schemas::library::{Declared, Library};
use crate::project::schemas::options::{config_option, site_folder, texts};
use crate::project::schemas::{FORM, IMAGE, SCRIPTS};
use crate::types::{MediaEntry, ProjectIo, SiteConfig};
use crate::zod::{self, Framework, Schema, Version, ZodReader};
use serde_json::{json, Value as Json};

const PACKAGE: &str = "velite";
/// In the order that Velite looks for them.
const CONFIGS: [&str; 6] = [
    "velite.config.js",
    "velite.config.ts",
    "velite.config.mjs",
    "velite.config.mts",
    "velite.config.cjs",
    "velite.config.cts",
];
const PACKAGES: Packages = &[(PACKAGE, "export const defineSchema = make => make")];

/// Key of a schema that Velite fills in for a file: from its place or its text
/// always, or from the body of a document that doesn't have the key.
const COMPUTED: &str = "x-computed";

pub struct Velite;

pub static VELITE: Velite = Velite;

/// Velite has a zod of its own, whatever the site's is.
struct VeliteZod;

impl<'a> Framework<'a> for VeliteZod {
    fn version(&self, package: &str) -> Option<Version> {
        [PACKAGE, "zod", "zod/v3", ""]
            .contains(&package)
            .then_some(Version::V3)
    }

    fn schema(&self, evaluator: &Evaluator<'_, 'a>, value: &Value<'a>) -> Option<Schema> {
        let Value::Call(callee, args) = value else {
            return None;
        };
        let [s, name] = callee.path.as_slice() else {
            return None;
        };
        if callee.package != PACKAGE || s != "s" {
            return None;
        }
        let schema = match name.as_str() {
            "slug" => json!({
                "type": "string",
                "minLength": 3,
                "maxLength": 200,
                "pattern": "^[a-zA-Z0-9]+(?:-[a-zA-Z0-9]+)*$",
            }),
            // Any date that JavaScript understands, quoted or not.
            "isodate" => json!({ "anyOf": [
                { "type": "string", "format": "date-time" },
                { "type": "string", "format": "date" },
                { "type": "integer", "format": "unix-time" },
            ] }),
            "unique" | "file" => json!({ "type": "string" }),
            "image" => {
                let options = args.first().map(|options| evaluator.value(options));
                let options = options.and_then(|options| evaluator.properties(&options));
                let mut image = json!({ "type": "string", IMAGE: true });
                // Without it, one with an address stops the entry from being made.
                if !options.is_some_and(|options| options.may_have("absoluteRoot")) {
                    image[FORM] = json!({ "media": MEDIA });
                }
                image
            }
            "path" | "toc" | "metadata" => json!({ COMPUTED: "always" }),
            "markdown" | "mdx" | "raw" => {
                json!({ "type": "string", FORM: { "type": "text" }, COMPUTED: "body" })
            }
            "excerpt" => {
                json!({ "type": "string", FORM: { "type": "text" }, COMPUTED: "optional" })
            }
            _ => return None,
        };
        match schema {
            Json::Object(schema) => Some(schema),
            _ => None,
        }
    }
}

/// The folder for images that documents name by their path from there.
const MEDIA: &str = "velite-images";

/// Leaves out what Velite fills in, which files don't have to have.
fn without_computed(schema: &mut Json, has_body: bool) {
    let mut computed = Vec::new();
    if let Some(Json::Object(fields)) = schema.get_mut("properties") {
        fields.retain(|name, field| {
            // It can have a `null` or default around it.
            let mut kind = None;
            zod::walk(field, &mut |place, field| {
                if let (true, Some(Json::String(own))) =
                    (place.path.is_empty(), field.get(COMPUTED))
                {
                    kind = Some(own.clone());
                }
            });
            let Some(kind) = kind else { return true };
            computed.push(name.clone());
            kind == "optional" || (kind == "body" && !has_body)
        });
    }
    if let Some(Json::Array(required)) = schema.get_mut("required") {
        required.retain(|name| !computed.iter().any(|known| name == known));
    }
}

struct Reader<'r, 'm, 'a> {
    site: &'r str,
    /// Velite's own `root`, relative to the site.
    root: Result<String, &'static str>,
    evaluator: Evaluator<'m, 'a>,
    io: &'r dyn ProjectIo,
}

impl<'a> Reader<'_, '_, 'a> {
    fn location(&self, options: &Properties<'a>) -> Result<Location, &'static str> {
        const PATTERN: &str = "its pattern can't be read from the config";
        let patterns = options.get("pattern").ok_or(PATTERN)?;
        let patterns = texts(&self.evaluator, patterns).ok_or(PATTERN)?;
        let (exclude, include): (Vec<_>, Vec<_>) = patterns
            .into_iter()
            .partition(|pattern| pattern.starts_with('!'));
        let exclude = exclude.iter().map(|pattern| pattern[1..].to_string());
        let base = self.root.clone()?;
        let single = options
            .get("single")
            .and_then(|single| self.evaluator.scalar(single));
        if let ([file], false) = (&include[..], single == Some(JsValue::Bool(true))) {
            let path = joined(&base, file.trim_start_matches("./"));
            if self.has_list(&path) {
                return Ok(Location::File { path });
            }
        }
        Ok(Location::Folder {
            base,
            include: include
                .iter()
                .map(|glob| glob.trim_start_matches("./").to_string())
                .collect(),
            exclude: exclude.chain(["**/_*".to_string()]).collect(),
        })
    }

    /// Whether the data file at `path` has several entries.
    fn has_list(&self, path: &str) -> bool {
        let format = data_document_format(path);
        let source = self
            .io
            .read_text_file_optional(&format!("{}/{path}", self.site));
        let (Some(format), Ok(Some(source))) = (format, source) else {
            return false;
        };
        let found = parse_data_document(&source, format).current_value();
        found.is_some_and(|found| found.is_array())
    }

    fn collection(&self, name: &str, value: &Value<'a>, library: &mut Library) {
        let options = match value {
            Value::Call(callee, args) if callee.is(&[PACKAGE], "defineCollection") => {
                args.first().map(|options| self.evaluator.value(options))
            }
            value => Some(value.clone()),
        };
        let options = options.and_then(|options| self.evaluator.properties(&options));
        let Some(options) = options else {
            let reason = "its options can't be read from the config";
            library.collections.push(Declared::unresolved(name, reason));
            return;
        };
        let mut source = match self.location(&options) {
            Ok(location) => CollectionSource::new(location),
            Err(reason) => CollectionSource::unresolved(reason),
        };
        let reader = ZodReader::new(&self.evaluator, &VeliteZod);
        let mut schema = match options.get("schema") {
            Some(schema) => reader.schema(schema),
            None => json!({ zod::UNKNOWN: {} }),
        };
        let has_body = match &source.location {
            Location::Folder { include, .. } => entry_extensions(include)
                .is_none_or(|types| types.iter().any(|extension| is_markdown(extension))),
            _ => false,
        };
        without_computed(&mut schema, has_body);
        library.regex_flags.extend(reader.regex_flags());
        source.set_schema(schema);
        library.collections.push(Declared::at(name, source));
    }
}

/// The site's config, if it has one.
fn config_path(root: &str, io: &dyn ProjectIo) -> Result<Option<String>, String> {
    for name in CONFIGS {
        let path = format!("{root}/{name}");
        // An unreadable file is an error, not a site without a config.
        if io.read_text_file_optional(&path)?.is_some() {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

fn read(site: &str, io: &dyn ProjectIo) -> Result<Option<Library>, String> {
    let Some(path) = config_path(site, io)? else {
        return Ok(None);
    };
    let arena = Arena::default();
    let modules = Modules::with_packages(&arena, io, PACKAGES);
    let evaluator = Evaluator::new(&modules);
    let valid = modules.module(&path).is_some_and(|module| module.valid);
    let option = |name: &str| config_option(&evaluator, &path, "defineConfig", name);
    let list = option("collections").and_then(|list| evaluator.properties(&list));
    let Some(list) = list else {
        return Ok(Some(Library::unread(valid)));
    };
    let root = match option("root") {
        Some(root) => match site_folder(&evaluator, site, &root) {
            Some(Ok(root)) => Ok(root),
            Some(Err(())) => Err("Velite's root is outside the site"),
            None => Err("Velite's root can't be read from the config"),
        },
        None => Ok("content".to_string()),
    };
    let mut library = Library::default();
    if !valid || list.open {
        library.problem = Some("part of the config's list of collections can't be read".into());
    }
    if let Ok(root) = &root {
        library.media.push(MediaEntry {
            name: MEDIA.into(),
            input: root.clone(),
            output: root.clone(),
            relative: Some(true),
            ..MediaEntry::default()
        });
    }
    for entry in &list.entries {
        let reader = Reader {
            site,
            root: root.clone(),
            // Each has its own limits, so one can't use up another's.
            evaluator: Evaluator::new(&modules),
            io,
        };
        reader.collection(&entry.name, &entry.value, &mut library);
    }
    let has_images = library
        .collections
        .iter()
        .any(|declared| !declared.source.images.is_empty());
    if !has_images {
        library.media.clear();
    }
    Ok(Some(library))
}

impl ContentSource for Velite {
    fn name(&self) -> &'static str {
        "velite"
    }

    fn markers(&self) -> Vec<Marker> {
        let configs = CONFIGS.into_iter().map(Marker::Config);
        configs.chain([Marker::Package(PACKAGE)]).collect()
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
            definitions: CONFIGS.map(String::from).to_vec(),
            generated: None,
        })
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            derives_collections: true,
            // What `s.path()` gives.
            entry_ids: Some(&STEM_ENTRY_IDS),
            ..Capabilities::default()
        }
    }

    fn content_invalidations(&self, _config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        vec![InvalidationRule::new(
            InvalidationScope::DerivedConfig,
            SCRIPTS,
        )]
    }

    /// Its data, and copies of the files that entries name.
    fn generated_paths(&self, root: &str, io: &dyn ProjectIo) -> Vec<String> {
        let arena = Arena::default();
        let modules = Modules::with_packages(&arena, io, PACKAGES);
        let evaluator = Evaluator::new(&modules);
        let output = config_path(root, io).ok().flatten().and_then(|path| {
            let output = config_option(&evaluator, &path, "defineConfig", "output")?;
            evaluator.properties(&output)
        });
        let folder = |name: &str, usual: &str| match &output {
            Some(output) if output.may_have(name) => {
                site_folder(&evaluator, root, output.get(name)?)?.ok()
            }
            _ => Some(usual.to_string()),
        };
        let data = folder("data", ".velite").filter(|path| !path.is_empty());
        // One at the top is where the site has its own files too.
        let assets = folder("assets", "public/static").filter(|path| path.contains('/'));
        data.into_iter().chain(assets).collect()
    }
}
