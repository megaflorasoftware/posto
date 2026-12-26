//! Reads `content.config.ts` without running it: which files each collection
//! has, where its pages are, and its schema.

use super::PACKAGE;
use crate::js::ast::{Arena, ExportName};
use crate::js::eval::{Evaluator, Node, Properties, Value};
use crate::js::modules::{Modules, Packages};
use crate::js::JsValue;
use crate::paths::joined;
use crate::project::js_config::JsConfig;
use crate::project::package_json::major_version;
use crate::project::schemas::content_config::{site_path, CollectionSource, Location};
use crate::project::schemas::fields::derived_diagnostic;
use crate::project::schemas::folders::site_folder;
use crate::project::schemas::library::{Declared, Library};
use crate::project::schemas::{FORM, IMAGE};
use crate::types::{Diagnostic, PageFolder, ProjectIo, UNREAD_COLLECTIONS};
use crate::zod::{self, Framework, Schema, Version, ZodReader};
use serde_json::{json, Map, Value as Json};

/// In the order that Nuxt Content looks for them.
pub(super) const CONFIGS: [&str; 6] = [
    "content.config.js",
    "content.config.ts",
    "content.config.mjs",
    "content.config.cjs",
    "content.config.mts",
    "content.config.cts",
];
pub(super) const NUXT_CONFIGS: [&str; 3] = ["nuxt.config.ts", "nuxt.config.js", "nuxt.config.mjs"];
const CONTENT: &str = "content";

/// The schemas of Nuxt SEO's modules, which they export for collections. The
/// older `as…Collection()` add theirs to what they're given.
const SEO: &str = r#"
import { z } from 'zod'
const text = () => z.string().optional()
export const defineRobotsSchema = () => z.union([z.string(), z.boolean()]).optional()
export const defineOgImageSchema = () => z.object({
  url: text(), component: text(), props: z.record(z.string(), z.any()).optional(),
}).optional()
export const defineSchemaOrgSchema = () => z.union([
  z.record(z.string(), z.any()), z.array(z.record(z.string(), z.any())),
]).optional()
export const defineSitemapSchema = () => z.object({
  loc: text(),
  lastmod: z.date().optional(),
  changefreq: z.enum(['always', 'hourly', 'daily', 'weekly', 'monthly', 'yearly', 'never']).optional(),
  priority: z.number().optional(),
  images: z.array(z.object({
    loc: z.string(), caption: text(), geo_location: text(), title: text(), license: text(),
  })).optional(),
  videos: z.array(z.object({
    content_loc: z.string(), player_loc: text(), duration: text(),
    expiration_date: z.date().optional(), rating: z.number().optional(),
    view_count: z.number().optional(), publication_date: z.date().optional(),
    family_friendly: z.boolean().optional(), tag: text(), category: text(),
    restriction: z.object({ relationship: z.literal('allow').optional(), value: text() }).optional(),
    gallery_loc: text(), price: text(), requires_subscription: z.boolean().optional(), uploader: text(),
  })).optional(),
}).optional()
export const ogImageSchema = defineOgImageSchema()
export const schemaOrgSchema = defineSchemaOrgSchema()
export const asRobotsCollection = c => ({ ...c, addsRobots: z.object({ robots: defineRobotsSchema() }) })
export const asSitemapCollection = c => ({ ...c, addsSitemap: z.object({ sitemap: defineSitemapSchema() }) })
export const asOgImageCollection = c => ({ ...c, addsOgImage: z.object({ ogImage: ogImageSchema }) })
export const asSchemaOrgCollection = c => ({ ...c, addsSchemaOrg: z.object({ schemaOrg: schemaOrgSchema }) })
export const asSeoCollection = c => asSitemapCollection(asRobotsCollection(asSchemaOrgCollection(asOgImageCollection(c))))
"#;

const PACKAGES: Packages = &[
    ("@nuxtjs/seo/content", SEO),
    ("@nuxtjs/sitemap/content", SEO),
    ("@nuxtjs/robots/content", SEO),
    ("nuxt-og-image/content", SEO),
    ("nuxt-schema-org/content", SEO),
];

/// The zod that a site's schemas are made with, and what Nuxt Content adds.
struct NuxtZod {
    /// The site's `zod` package.
    package: Version,
}

/// The `z` that Nuxt Content still exports, and the `zod` a site gets with it.
const OWN: Version = Version::V3;

impl<'a> Framework<'a> for NuxtZod {
    fn version(&self, package: &str) -> Option<Version> {
        match package {
            "zod" => Some(self.package),
            "zod/v3" => Some(Version::V3),
            "zod/v4" => Some(Version::V4),
            "" | PACKAGE => Some(OWN),
            _ => None,
        }
    }

    fn schema(&self, _: &Evaluator<'_, 'a>, _: &Value<'a>) -> Option<Schema> {
        None
    }

    /// `property(z.string())` is that schema with `.editor()` and `.inherit()`.
    fn passes_on(&self, value: &Value<'a>) -> Option<Node<'a>> {
        match value {
            Value::Call(callee, args) if callee.is(&[PACKAGE], "property") => args.first().cloned(),
            _ => None,
        }
    }

    fn method(
        &self,
        evaluator: &Evaluator<'_, 'a>,
        schema: &mut Schema,
        name: &str,
        args: &[Node<'a>],
    ) -> bool {
        match name {
            "editor" => {
                let options = args.first().map(|options| evaluator.value(options));
                if let Some(options) = options.and_then(|options| evaluator.properties(&options)) {
                    add_editor(evaluator, schema, &options);
                }
            }
            // The props of a Vue component, whose source isn't read.
            "inherit" => {
                schema.insert(zod::UNKNOWN.into(), json!({}));
            }
            _ => return false,
        }
        true
    }
}

/// What `.editor()` says of a field to Nuxt Studio, which is for forms too.
fn add_editor<'a>(evaluator: &Evaluator<'_, 'a>, schema: &mut Schema, options: &Properties<'a>) {
    let mut note = match schema.remove(FORM) {
        Some(Json::Object(note)) => note,
        _ => Map::new(),
    };
    let text = |name: &str| evaluator.text(options.get(name)?);
    let description = text("description").or_else(|| text("tooltip"));
    for (name, value) in [("label", text("label")), ("description", description)] {
        note.extend(value.map(|value| (name.to_string(), value.into())));
    }
    let hidden = options
        .get("hidden")
        .and_then(|hidden| evaluator.scalar(hidden));
    if hidden == Some(JsValue::Bool(true)) {
        note.insert("hidden".into(), true.into());
    }
    match text("input").as_deref() {
        Some("media") => {
            schema.insert(IMAGE.into(), true.into());
        }
        Some("textarea") => {
            note.insert("type".into(), "text".into());
        }
        _ => {}
    }
    schema.insert(FORM.into(), note.into());
}

/// What Nuxt Content works out for a file itself.
const COMPUTED: [&str; 6] = ["id", "stem", "extension", "meta", "body", "rawbody"];
/// The same for those that a file can also have.
const FILLED: [&str; 4] = ["title", "description", "path", "seo"];

fn text_field() -> Json {
    json!({ "type": "string" })
}

/// The schema of what a file has, with the fields that every page has.
fn entry_schema(schema: Option<Json>, adds: Vec<Json>, is_page: bool) -> Option<Json> {
    if schema.is_none() && !is_page {
        return None;
    }
    let mut schema = match schema {
        Some(Json::Object(schema)) => schema,
        _ => Map::from_iter([("type".to_string(), "object".into())]),
    };
    let mut properties = match schema.shift_remove("properties") {
        Some(Json::Object(properties)) => properties,
        _ => Map::new(),
    };
    for more in adds.iter().filter(|_| is_page) {
        for (name, field) in more["properties"].as_object().into_iter().flatten() {
            if !properties.contains_key(name) {
                properties.insert(name.clone(), field.clone());
            }
        }
    }
    if is_page {
        // Of a schema that can't be read, these are still known.
        if schema.shift_remove(zod::UNKNOWN).is_some() {
            schema.insert(zod::UNREAD.into(), true.into());
            schema.insert("type".into(), "object".into());
        }
        let mut own = Map::new();
        for name in ["title", "description"] {
            let site = properties.shift_remove(name);
            own.insert(name.into(), site.unwrap_or_else(text_field));
        }
        own.extend(properties);
        // It can also be an object, with a title and an icon.
        own.entry("navigation").or_insert_with(
            || json!({ "type": "boolean", "default": true, FORM: { "inferred": true } }),
        );
        own.entry("seo").or_insert_with(|| {
            json!({
                "type": "object",
                "properties": { "title": text_field(), "description": text_field() },
            })
        });
        properties = own;
    }
    properties.retain(|name, _| !COMPUTED.contains(&name.as_str()));
    if let Some(Json::Array(required)) = schema.get_mut("required") {
        required.retain(|name| {
            let is = |names: &[&str]| names.iter().any(|known| name == known);
            !is(&COMPUTED) && !is(&FILLED)
        });
    }
    if !schema.contains_key(zod::UNKNOWN) {
        schema.insert("properties".into(), properties.into());
    }
    Some(schema.into())
}

/// One of a collection's sources, with its folder relative to the site.
struct Files {
    folder: String,
    include: String,
    exclude: Vec<String>,
    /// Which can't be read.
    leaves_out_others: bool,
    prefix: Option<String>,
}

impl Files {
    /// What of the glob is before its first star. Nuxt Content leaves that out
    /// of its pages' paths, and puts the prefix there.
    fn fixed(&self) -> &str {
        match self.include.split_once('*') {
            Some((fixed, _)) => fixed,
            None => "",
        }
    }

    /// Nothing where Nuxt Content finds no files itself, as it takes what's
    /// before the star for a folder.
    fn pages(&self) -> Option<PageFolder> {
        let fixed = self.fixed();
        let is_folder = fixed.is_empty() || fixed.ends_with('/');
        (is_folder && !fixed.contains(['{', '?', '[', '('])).then(|| {
            let folder = match self.folder.as_str() {
                "" => String::new(),
                folder => format!("{folder}/"),
            };
            PageFolder {
                path: format!("{folder}{fixed}"),
                url: self.prefix.clone().unwrap_or_else(|| fixed.to_string()),
            }
        })
    }

    /// The files it takes, of the types that Nuxt Content reads.
    fn glob(&self) -> String {
        let (folders, name) = match self.include.rsplit_once('/') {
            Some((folders, name)) => (format!("{folders}/"), name),
            None => (String::new(), self.include.as_str()),
        };
        match name {
            "**" => format!("{folders}**/*.{TYPES}"),
            name if name.ends_with('*') && !name.contains('.') => {
                format!("{folders}{name}.{TYPES}")
            }
            _ => self.include.clone(),
        }
    }
}

/// Files of any other type stop with a warning, apart from tables.
const TYPES: &str = "{md,yml,yaml,json}";

/// Where a collection's files are. Several sources can have a folder each.
fn location(sources: &[Files]) -> Location {
    let mut folders = sources.iter().map(|files| files.folder.split('/'));
    let mut base: Vec<&str> = folders.next().map(Iterator::collect).unwrap_or_default();
    for folder in folders {
        let shared = base.iter().zip(folder).take_while(|(a, b)| *a == b);
        base.truncate(shared.count());
    }
    let base = base.join("/");
    let inside = |files: &Files, glob: &str| {
        let folder = files.folder.strip_prefix(&base).unwrap_or(&files.folder);
        joined(folder.trim_start_matches('/'), glob)
    };
    let mut exclude = Vec::new();
    for files in sources {
        for glob in &files.exclude {
            // It's only about this source's files.
            let glob = match glob.strip_prefix("**/") {
                Some(rest) if sources.len() > 1 && files.pages().is_some() => {
                    format!("{}**/{rest}", files.fixed())
                }
                _ => glob.clone(),
            };
            exclude.push(inside(files, &glob));
        }
    }
    Location::Folder {
        include: sources
            .iter()
            .map(|files| inside(files, &files.glob()))
            .collect(),
        exclude,
        base,
    }
}

const OPTIONS: &str = "its options can't be read from the content config";
const SOURCE: &str = "its source can't be read from the content config";

struct Reader<'r, 'm, 'a> {
    /// The folder of the site, and that of the layer whose config it is.
    root: &'r str,
    layer: &'r str,
    evaluator: Evaluator<'m, 'a>,
    zod: &'r NuxtZod,
}

impl<'a> Reader<'_, '_, 'a> {
    fn folder(&self, options: &Properties<'a>) -> Result<String, &'static str> {
        let own = self.layer.strip_prefix(self.root).unwrap_or_default();
        let own = own.trim_start_matches('/');
        let Some(cwd) = options.get("cwd") else {
            return match options.may_have("cwd") {
                true => Err("its folder can't be read from the content config"),
                false => Ok(joined(own, CONTENT)),
            };
        };
        if let Some(inside) = self.evaluator.text(cwd) {
            if let Some(inside) = inside.strip_prefix("~~/") {
                return site_path(inside)
                    .map(|path| joined(own, &path))
                    .ok_or("its folder is outside the site");
            }
        }
        match site_folder(&self.evaluator, self.root, cwd) {
            Some(Ok(folder)) => Ok(folder),
            Some(Err(())) => Err("its folder is outside the site"),
            None => Err("its folder can't be read from the content config"),
        }
    }

    fn files(&self, source: &Value<'a>) -> Result<Files, &'static str> {
        let options = match self.evaluator.text(source) {
            Some(include) => {
                let mut options = Properties::default();
                options.set("include".into(), Value::Data(JsValue::String(include)));
                options
            }
            None => match source {
                Value::Call(callee, _) if callee.is(&[PACKAGE], "defineCollectionSource") => {
                    return Err("its entries come from the site's own code");
                }
                source => self.evaluator.properties(source).ok_or(SOURCE)?,
            },
        };
        if options.get("repository").is_some() {
            return Err("its files are in another repository");
        }
        let include = options.get("include");
        let include = include.and_then(|include| self.evaluator.text(include));
        let mut include = include.ok_or(SOURCE)?;
        if include.starts_with("./") || include.starts_with("../") {
            include = include.trim_start_matches(['.', '/']).to_string();
        }
        let exclude = options.get("exclude").and_then(|globs| {
            let globs = self.evaluator.list(globs)?;
            globs.iter().map(|glob| self.evaluator.text(glob)).collect()
        });
        let prefix = match options.get("prefix") {
            Some(prefix) => Some(self.evaluator.text(prefix).ok_or(SOURCE)?),
            None => None,
        };
        Ok(Files {
            folder: self.folder(&options)?,
            include,
            leaves_out_others: exclude.is_none() && options.may_have("exclude"),
            exclude: exclude.unwrap_or_default(),
            prefix,
        })
    }

    /// The sources that are files of this site.
    fn sources(&self, options: &Properties<'a>) -> Result<Vec<Files>, &'static str> {
        let Some(source) = options.get("source") else {
            return Err(match options.may_have("source") {
                true => SOURCE,
                false => "it has no source",
            });
        };
        let Some(list) = self.evaluator.list(source) else {
            return self.files(source).map(|files| vec![files]);
        };
        let read: Vec<_> = list.iter().map(|source| self.files(source)).collect();
        // One that can't be read may be of this site too, so it's all or none.
        let problem = read.iter().filter_map(|files| files.as_ref().err());
        let mut problem = problem.filter(|problem| **problem == SOURCE);
        if let Some(problem) = problem.next() {
            return Err(problem);
        }
        let other = read.iter().find_map(|files| files.as_ref().err().copied());
        let known: Vec<_> = read.into_iter().flatten().collect();
        match (known.is_empty(), other) {
            (true, other) => Err(other.unwrap_or("it has no source")),
            _ => Ok(known),
        }
    }

    fn collection(&self, name: &str, value: &Value<'a>, library: &mut Library) {
        let unresolved = |reason: &str| Declared {
            name: name.to_string(),
            source: CollectionSource::unresolved(reason),
            pages: Vec::new(),
        };
        let options = match value {
            Value::Call(callee, args) if callee.is(&[PACKAGE], "defineCollection") => {
                args.first().map(|options| self.evaluator.value(options))
            }
            _ => {
                library.collections.push(unresolved(
                    "the content config defines it in a way Posto can't read",
                ));
                return;
            }
        };
        let options = options.and_then(|options| self.evaluator.properties(&options));
        let Some(options) = options else {
            library.collections.push(unresolved(OPTIONS));
            return;
        };
        let sources = self.sources(&options);
        if let Ok([Files { include, .. }]) = sources.as_deref() {
            if include.ends_with(".csv") {
                library.diagnostics.push(derived_diagnostic(
                    name,
                    "unsupported-data",
                    format!("Posto doesn't show {name}, whose entries are the rows of {CONTENT}/{include}. It doesn't edit tables."),
                ));
                return;
            }
        }
        let kind = options
            .get("type")
            .and_then(|kind| self.evaluator.text(kind));
        let is_page = kind.as_deref() == Some("page");
        let reader = ZodReader::new(&self.evaluator, self.zod);
        let schema = match options.get("schema") {
            Some(schema) => Some(reader.schema(schema)),
            None if options.may_have("schema") => Some(json!({ zod::UNKNOWN: {} })),
            None => None,
        };
        let adds = options.entries.iter();
        let adds = adds.filter(|entry| entry.name.starts_with("adds"));
        let adds = adds.map(|entry| reader.schema(&entry.value)).collect();
        let schema = entry_schema(schema, adds, is_page);
        library.regex_flags.extend(reader.regex_flags());

        let mut declared = match &sources {
            Ok(sources) => Declared {
                source: CollectionSource::new(location(sources)),
                ..unresolved("")
            },
            Err(reason) => unresolved(reason),
        };
        if let Some(schema) = schema {
            declared.source.set_schema(schema);
        }
        let mut known = sources.iter().flatten();
        if known.any(|files| files.leaves_out_others) {
            library.diagnostics.push(derived_diagnostic(
                name,
                "unread-exclude",
                format!("Posto can't read from the content config which files {name} leaves out, so it lists those too. To leave them out, set \"exclude\" in .posto/collections/{name}.json."),
            ));
        }
        if let (true, Ok(sources)) = (is_page, &sources) {
            declared.pages = sources.iter().filter_map(Files::pages).collect();
        }
        library.collections.push(declared);
    }
}

/// What Nuxt Content has for a site without a config: every file is a page.
fn usual_collection() -> Declared {
    let files = Files {
        folder: CONTENT.into(),
        include: "**/*".into(),
        exclude: Vec::new(),
        leaves_out_others: false,
        prefix: None,
    };
    let mut source = CollectionSource::new(location(std::slice::from_ref(&files)));
    source
        .schema
        .clone_from(&entry_schema(None, Vec::new(), true));
    Declared {
        name: CONTENT.into(),
        source,
        pages: files.pages().into_iter().collect(),
    }
}

/// The folders of the layers that a site is made of, the one that counts most
/// last, and the names of those that aren't in the site.
fn layers(root: &str, nuxt: &JsConfig, io: &dyn ProjectIo) -> (Vec<String>, Vec<String>) {
    let (mut folders, mut packages) = (vec![root.to_string()], Vec::new());
    let extends = match nuxt.get(&["extends"]) {
        JsValue::Array(layers) => layers.clone(),
        JsValue::Undefined => Vec::new(),
        layer => vec![layer.clone()],
    };
    for layer in extends {
        // One can have options with it.
        let layer = match layer {
            JsValue::Array(with_options) => with_options.into_iter().next(),
            layer => Some(layer),
        };
        match layer {
            Some(JsValue::String(path)) if path.starts_with('.') => {
                let path = site_path(&path);
                folders.extend(path.map(|path| format!("{root}/{path}")));
            }
            Some(JsValue::String(name)) => packages.push(name),
            _ => packages.push("a layer that can't be read".into()),
        }
    }
    let own = io.list_dir_files_optional(&format!("{root}/layers"), &["ts", "js", "mjs"]);
    let own = own.ok().flatten().into_iter().flatten();
    let mut own: Vec<_> = own
        .filter(|file| CONFIGS.contains(&file.name.as_str()))
        .filter_map(|file| Some(file.path.rsplit_once('/')?.0.to_string()))
        .filter(|folder| folder.matches('/').count() == root.matches('/').count() + 2)
        .collect();
    own.sort();
    folders.extend(own);
    folders.reverse();
    (folders, packages)
}

pub(super) fn read(root: &str, io: &dyn ProjectIo) -> Result<Library, String> {
    let mut library = Library::default();
    if let Some(version @ ..3) = major_version(root, io, PACKAGE) {
        library.diagnostics.push(Diagnostic {
            collection: None,
            ..derived_diagnostic(
                "",
                UNREAD_COLLECTIONS,
                format!("This site has Nuxt Content {version}, and Posto reads the collections of version 3. Describe them in .posto/collections, or update {PACKAGE}."),
            )
        });
        return Ok(library);
    }
    let nuxt = JsConfig::read(root, NUXT_CONFIGS, io);
    let (folders, packages) = layers(root, &nuxt, io);
    let zod = NuxtZod {
        package: match major_version(root, io, "zod") {
            Some(4..) => Version::V4,
            _ => OWN,
        },
    };
    let arena = Arena::default();
    let modules = Modules::with_packages(&arena, io, PACKAGES);
    if !packages.is_empty() {
        let names = packages.join(" and ");
        library.problem = Some(format!(
            "it extends {names}, whose content config Posto doesn't read"
        ));
    }
    for layer in &folders {
        read_layer(root, layer, &modules, &zod, io, &mut library)?;
    }
    let is_empty = library.collections.is_empty() && library.diagnostics.is_empty();
    if is_empty && library.problem.is_none() {
        library.collections.push(usual_collection());
    }
    // Then addresses are made in another way.
    if nuxt.has(&["content", "build", "pathMeta"]) {
        for collection in &mut library.collections {
            collection.pages.clear();
        }
    }
    Ok(library)
}

/// Adds the collections of a layer's config, over those of the same name.
fn read_layer(
    root: &str,
    layer: &str,
    modules: &Modules,
    zod: &NuxtZod,
    io: &dyn ProjectIo,
    library: &mut Library,
) -> Result<(), String> {
    for name in CONFIGS {
        let path = format!("{layer}/{name}");
        // An unreadable file is an error, not a site without a config.
        if io.read_text_file_optional(&path)?.is_none() {
            continue;
        }
        let evaluator = Evaluator::new(modules);
        let valid = modules.module(&path).is_some_and(|module| module.valid);
        let exported = match evaluator.export(&path, &ExportName::Default) {
            Some(Value::Call(callee, args)) if callee.is(&[PACKAGE], "defineContentConfig") => {
                args.first().map(|options| evaluator.value(options))
            }
            exported => exported,
        };
        let list = match exported {
            Some(exported) => {
                let options = evaluator.properties(&exported);
                options.and_then(|options| options.get("collections").cloned())
            }
            // Without a default export, the module itself is the config.
            None => evaluator.export(&path, &ExportName::Named("collections".into())),
        };
        let list = list.and_then(|list| evaluator.properties(&list));
        let Some(list) = list else {
            library.problem = Some(match valid {
                true => "the content config lists them in a way Posto can't read".into(),
                false => "the content config has a syntax error".into(),
            });
            return Ok(());
        };
        if !valid || list.open {
            library.problem =
                Some("part of the content config's list of collections can't be read".into());
        }
        for entry in &list.entries {
            let name = &entry.name;
            library.collections.retain(|known| known.name != *name);
            let mut letters = name.bytes();
            let starts = letters
                .next()
                .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_');
            if !starts || !letters.all(|c| c.is_ascii_alphanumeric() || c == b'_') {
                library.diagnostics.push(derived_diagnostic(
                    name,
                    "invalid-name",
                    format!("Nuxt Content leaves out {name}, because a collection's name can only have letters, digits and underscores."),
                ));
                continue;
            }
            Reader {
                root,
                layer,
                // Each has its own limits, so one can't use up another's.
                evaluator: Evaluator::new(modules),
                zod,
            }
            .collection(name, &entry.value, library);
        }
        return Ok(());
    }
    Ok(())
}
