//! Reads a content config without running it. What it can't work out, such as
//! a base from an environment variable or a loader from a package, comes back
//! unresolved with the reason, never as a guess.

use crate::js::ast::{Arena, ExportName};
use crate::js::eval::{Evaluator, Properties, Value};
use crate::js::modules::Modules;
use crate::posto::annotations::media_source_from_description;
use crate::project::astro::config::{major_version, old_ids, OldIds};
use crate::project::astro::content_config::{
    site_path, CollectionSource, ContentConfig, ImageField, Location, ReferenceField,
};
use crate::project::js_config::config_options;
use crate::types::{Collection, ProjectIo};
use crate::zod::{self, Framework, Schema, Version, ZodReader};
use serde_json::{json, Value as Json};
use std::cell::RefCell;
use std::collections::BTreeMap;

const CONTENT: &[&str] = &["astro:content", "astro/content/config"];
const LOADERS: &[&str] = &["astro/loaders"];
const STARLIGHT: &[&str] = &["@astrojs/starlight/loaders"];
/// Where Astro's own `z` comes from, besides [`CONTENT`].
const ASTRO_ZOD: &[&str] = &["astro/zod", "astro:schema"];
/// Keys of the schemas that `reference()` and `image()` make here. Those that
/// Astro generates don't tell them from other schemas.
const REFERENCE: &str = "x-reference";
const IMAGE: &str = "x-image";

/// Astro's own config, in the order Astro looks for it.
pub const ASTRO_CONFIGS: [&str; 6] = [
    "astro.config.mjs",
    "astro.config.js",
    "astro.config.ts",
    "astro.config.mts",
    "astro.config.cjs",
    "astro.config.cts",
];

/// The content config in the site's source folder, in the order Astro looks
/// for it.
pub const CONTENT_CONFIGS: [&str; 8] = [
    "content.config.mjs",
    "content.config.js",
    "content.config.mts",
    "content.config.ts",
    "content/config.mjs",
    "content/config.js",
    "content/config.mts",
    "content/config.ts",
];

/// What the site's content config says. This is where a source that knows
/// more than its text, such as running it, comes first.
pub fn load_content_config(root: &str, io: &dyn ProjectIo) -> Result<ContentConfig, String> {
    let arena = Arena::default();
    let modules = Modules::new(&arena, io);
    let Some(src_dir) = source_folder_of(root, &modules) else {
        return Ok(unread(
            "astro.config sets srcDir in a way Posto can't read".into(),
        ));
    };
    let folder = match src_dir.as_str() {
        "" => root.to_string(),
        src_dir => format!("{root}/{src_dir}"),
    };
    for name in CONTENT_CONFIGS {
        let path = format!("{folder}/{name}");
        // An unreadable file is an error, not a site without a config.
        if io.read_text_file_optional(&path)?.is_some() {
            let reader = Reader {
                root,
                src_dir: &src_dir,
                modules: &modules,
                zod: AstroZod::of(root, io),
                old_ids: old_ids(root, io),
                regex_flags: RefCell::default(),
            };
            return Ok(reader.config(&path));
        }
    }
    Ok(ContentConfig {
        exists: false,
        ..unread("the site has no content config".into())
    })
}

fn unread(problem: String) -> ContentConfig {
    ContentConfig {
        exists: true,
        problem: Some(problem),
        ..ContentConfig::default()
    }
}

/// Astro's `srcDir`, relative to the site; `None` when it's set to something
/// that can't be worked out.
pub fn source_folder(root: &str, io: &dyn ProjectIo) -> Option<String> {
    source_folder_of(root, &Modules::new(&Arena::default(), io))
}

fn source_folder_of(root: &str, modules: &Modules) -> Option<String> {
    let evaluator = Evaluator::new(modules);
    let options = config_options(&evaluator, root, ASTRO_CONFIGS).unwrap_or_default();
    match options.get("srcDir") {
        Some(folder) => site_folder(root, &evaluator, folder)?.ok(),
        None if options.entries.iter().any(|entry| entry.name == "srcDir") => None,
        None => Some("src".to_string()),
    }
}

/// A folder given as text or as a file URL, relative to the site. `Some(Err)`
/// when it's outside.
fn site_folder<'a>(
    root: &str,
    evaluator: &Evaluator<'_, 'a>,
    value: &Value<'a>,
) -> Option<Result<String, ()>> {
    if let Some(text) = evaluator.text(value) {
        return Some(site_path(&text).ok_or(()));
    }
    let path = evaluator.file_url(value)?;
    let inside = path
        .strip_prefix(root)
        .filter(|rest| rest.is_empty() || rest.starts_with('/'));
    Some(inside.and_then(site_path).ok_or(()))
}

/// What Astro leaves out of a collection without a loader.
const UNDERSCORED: [&str; 2] = ["**/_*", "**/_*/**"];

fn content_folder(src_dir: &str, name: &str) -> String {
    match src_dir {
        "" => format!("content/{name}"),
        src_dir => format!("{src_dir}/content/{name}"),
    }
}

/// Whether a collection is one without a loader.
pub(crate) fn has_no_loader(collection: &Collection, src_dir: &str) -> bool {
    let exclude = collection.exclude.iter().flatten().map(String::as_str);
    collection.path == content_folder(src_dir, &collection.name) && exclude.eq(UNDERSCORED)
}

struct Reader<'m, 'a> {
    root: &'m str,
    src_dir: &'m str,
    modules: &'m Modules<'a>,
    zod: AstroZod,
    old_ids: Option<OldIds>,
    regex_flags: RefCell<BTreeMap<String, String>>,
}

impl<'a> Reader<'_, 'a> {
    fn config(self, path: &str) -> ContentConfig {
        let evaluator = Evaluator::new(self.modules);
        let valid = self.modules.module(path).is_some_and(|module| module.valid);
        let exported = match evaluator.export(path, &ExportName::Named("collections".into())) {
            Some(Value::Node(object)) => evaluator.object(&object),
            _ => None,
        };
        let Some(exported) = exported else {
            return unread(match valid {
                true => {
                    "the content config doesn't list the collections in a way Posto can read".into()
                }
                false => "the content config has a syntax error".into(),
            });
        };
        let collections = exported
            .entries
            .into_iter()
            .map(|entry| {
                let collection = CollectionReader {
                    config: &self,
                    // Each has its own limits, so one can't use up another's.
                    evaluator: Evaluator::new(self.modules),
                }
                .collection(&entry.name, &entry.value);
                (entry.name, collection)
            })
            .collect();
        let complete = valid && !exported.open;
        ContentConfig {
            exists: true,
            collections,
            complete,
            problem: (!complete).then(|| {
                "part of the content config's list of collections can't be read".to_string()
            }),
            regex_flags: self.regex_flags.into_inner(),
        }
    }
}

/// The zod that a site's schemas are made with.
struct AstroZod {
    /// Astro's own, which `z` is unless the site imports another.
    astro: Version,
    /// The site's `zod` package.
    package: Version,
}

impl AstroZod {
    /// Astro 6 was the first with zod 4. A version that isn't known counts as
    /// new, as most sites that Posto opens first are.
    fn of(root: &str, io: &dyn ProjectIo) -> Self {
        let major = |package: &str| major_version(root, io, package);
        let astro = match major("astro") {
            Some(..6) => Version::V3,
            _ => Version::V4,
        };
        let package = match major("zod") {
            Some(..4) => Version::V3,
            Some(_) => Version::V4,
            None => astro,
        };
        Self { astro, package }
    }
}

impl<'a> Framework<'a> for AstroZod {
    fn version(&self, package: &str) -> Option<Version> {
        match package {
            "zod" => Some(self.package),
            "zod/v3" => Some(Version::V3),
            "zod/v4" => Some(Version::V4),
            "" => Some(self.astro),
            package => {
                let known = CONTENT.contains(&package) || ASTRO_ZOD.contains(&package);
                known.then_some(self.astro)
            }
        }
    }

    fn schema(&self, evaluator: &Evaluator<'_, 'a>, value: &Value<'a>) -> Option<Schema> {
        let schema = match value {
            // `image()`, which the schema's function is given.
            Value::GivenCall => json!({ "type": "string", IMAGE: true }),
            Value::Call(callee, args) if callee.is(CONTENT, "reference") => {
                let target = args.first().map(|target| evaluator.value(target));
                let target = target.and_then(|target| evaluator.text(&target));
                let named = |key: &str| {
                    json!({
                        "type": "object",
                        "properties": { key: { "type": "string" }, "collection": { "type": "string" } },
                        "required": [key, "collection"],
                    })
                };
                json!({
                    "anyOf": [{ "type": "string" }, named("id"), named("slug")],
                    REFERENCE: target,
                })
            }
            _ => return None,
        };
        match schema {
            Json::Object(schema) => Some(schema),
            _ => None,
        }
    }
}

struct CollectionReader<'r, 'm, 'a> {
    config: &'r Reader<'m, 'a>,
    evaluator: Evaluator<'m, 'a>,
}

impl<'a> CollectionReader<'_, '_, 'a> {
    fn collection(&self, name: &str, value: &Value<'a>) -> CollectionSource {
        const OPTIONS: &str = "its options can't be read from the content config";
        if let Some(helper) = packaged(value) {
            return CollectionSource::unresolved(format!(
                "it's made by {helper}, whose code Posto doesn't read"
            ));
        }
        let options = match value {
            Value::Call(callee, args) if callee.is(CONTENT, "defineCollection") => {
                args.first().map(|options| self.evaluator.value(options))
            }
            _ => {
                return CollectionSource::unresolved(
                    "the content config defines it in a way Posto can't read",
                )
            }
        };
        let Some(Value::Node(options)) = options else {
            return CollectionSource::unresolved(OPTIONS);
        };
        let Some(options) = self.evaluator.object(&options) else {
            return CollectionSource::unresolved(OPTIONS);
        };
        let mut source = match options.get("loader") {
            Some(loader) => self.loader(loader),
            None if options.may_have("loader") => CollectionSource::unresolved(OPTIONS),
            None => self.without_loader(name, &options),
        };
        if let Some(schema) = options.get("schema") {
            let schema = match schema {
                Value::Function(function) => self.evaluator.apply(function, vec![Value::Given]),
                schema => schema.clone(),
            };
            let reader = ZodReader::new(&self.evaluator, &self.config.zod);
            let schema = reader.schema(&schema);
            let mut flags = self.config.regex_flags.borrow_mut();
            flags.extend(reader.regex_flags());
            add_places(&schema, &mut source);
            source.schema = Some(schema);
        } else if options.may_have("schema") {
            source.schema = Some(json!({ zod::UNKNOWN: {} }));
        }
        source
    }

    /// Astro's rule for a collection without a loader: its folder in the
    /// source folder's `content`, apart from names starting with an
    /// underscore.
    fn without_loader(&self, name: &str, options: &Properties<'a>) -> CollectionSource {
        let kind = options.get("type");
        let data = kind.and_then(|kind| self.evaluator.text(kind)).as_deref() == Some("data");
        let include = if data {
            vec!["**/*.{json,yaml,yml,toml}".to_string()]
        } else {
            Vec::new()
        };
        CollectionSource {
            custom_ids: !data && self.config.old_ids == Some(OldIds::Instead),
            plain_ids: data,
            ..CollectionSource::new(Location::Folder {
                base: self.content_folder(name),
                include,
                exclude: UNDERSCORED.map(String::from).to_vec(),
            })
        }
    }

    fn content_folder(&self, name: &str) -> String {
        content_folder(self.config.src_dir, name)
    }

    fn loader(&self, loader: &Value<'a>) -> CollectionSource {
        let unknown = || match packaged(loader) {
            Some(loader) => CollectionSource::unresolved(format!(
                "its loader is {loader}, which isn't one Posto knows"
            )),
            None if matches!(loader, Value::Function(_)) => {
                CollectionSource::unresolved("its entries come from the site's own code")
            }
            None => CollectionSource::unresolved("its loader isn't one Posto knows"),
        };
        let Value::Call(callee, args) = loader else {
            return unknown();
        };
        let args: Vec<Value> = args.iter().map(|arg| self.evaluator.value(arg)).collect();
        // Starlight's loaders are globs over fixed folders.
        let starlight = |name: &str, extensions: &str| CollectionSource {
            custom_ids: !args.is_empty(),
            ..CollectionSource::new(Location::Folder {
                base: self.content_folder(name),
                include: vec![format!("**/[^_]*.{{{extensions}}}")],
                exclude: Vec::new(),
            })
        };
        if callee.is(LOADERS, "glob") {
            self.glob(args.first())
        } else if callee.is(LOADERS, "file") {
            self.file(&args)
        } else if callee.is(STARLIGHT, "docsLoader") {
            starlight("docs", "markdown,mdown,mkdn,mkd,mdwn,md,mdx")
        } else if callee.is(STARLIGHT, "i18nLoader") {
            starlight("i18n", "json,yml,yaml")
        } else {
            unknown()
        }
    }

    fn file(&self, args: &[Value<'a>]) -> CollectionSource {
        let path = args.first().and_then(|path| self.evaluator.text(path));
        let source = match path.map(|path| site_path(&path)) {
            Some(Some(path)) if self.has_parser(args.get(1)) => {
                CollectionSource::new(Location::Parsed { path })
            }
            Some(Some(path)) => CollectionSource::new(Location::File { path }),
            Some(None) => CollectionSource::unresolved("its file is outside the site"),
            None => CollectionSource::unresolved(
                "its file's path can't be read from the content config",
            ),
        };
        CollectionSource {
            one_file: true,
            ..source
        }
    }

    /// Whether the options of `file()` have, or may have, a parser.
    fn has_parser(&self, options: Option<&Value<'a>>) -> bool {
        match options {
            None | Some(Value::Undefined) => false,
            Some(options) => match self.evaluator.properties(options) {
                Some(options) => options.may_have("parser"),
                None => true,
            },
        }
    }

    fn glob(&self, options: Option<&Value<'a>>) -> CollectionSource {
        let options = match options {
            Some(Value::Node(options)) => self.evaluator.object(options),
            _ => None,
        };
        let Some(options) = options else {
            return CollectionSource::unresolved(
                "its glob's options can't be read from the content config",
            );
        };
        let base = match options.get("base") {
            Some(base) => site_folder(self.config.root, &self.evaluator, base),
            None if options.may_have("base") => None,
            // Without a base, patterns start at the site's own folder.
            None => Some(Ok(String::new())),
        };
        let base = match base {
            Some(Ok(base)) => base,
            Some(Err(())) => return CollectionSource::unresolved("its folder is outside the site"),
            None => {
                return CollectionSource::unresolved(
                    "its glob's base can't be read from the content config",
                )
            }
        };
        let patterns = options
            .get("pattern")
            .and_then(|pattern| self.patterns(pattern));
        let Some(patterns) = patterns else {
            return CollectionSource::unresolved(
                "its glob's pattern can't be read from the content config",
            );
        };
        let (mut include, mut exclude) = (Vec::new(), Vec::new());
        for pattern in patterns {
            let (list, pattern) = match pattern.strip_prefix('!') {
                Some(negated) => (&mut exclude, negated),
                None => (&mut include, pattern.as_str()),
            };
            list.push(pattern.strip_prefix("./").unwrap_or(pattern).to_string());
        }
        CollectionSource {
            custom_ids: options.may_have("generateId"),
            ..CollectionSource::new(Location::Folder {
                base,
                include,
                exclude,
            })
        }
    }

    fn patterns(&self, value: &Value<'a>) -> Option<Vec<String>> {
        if let Some(pattern) = self.evaluator.text(value) {
            return Some(vec![pattern]);
        }
        let Value::Node(node) = value else {
            return None;
        };
        let items = self.evaluator.items(node)?;
        items.iter().map(|item| self.evaluator.text(item)).collect()
    }
}

/// How a user knows something that a package gives the config: its name there,
/// and the package.
fn packaged(value: &Value) -> Option<String> {
    let (Value::Call(external, _) | Value::External(external)) = value else {
        return None;
    };
    let package = external.package.as_str();
    let own = [CONTENT, LOADERS, STARLIGHT]
        .iter()
        .any(|known| known.contains(&package));
    if own || package.is_empty() {
        return None;
    }
    let path = external.path.iter().filter(|name| *name != "default");
    let name = path.cloned().collect::<Vec<_>>().join(".");
    let place = match package.starts_with(['.', '/']) {
        true => package.to_string(),
        false => format!("the package {package}"),
    };
    Some(match name.is_empty() {
        true => place,
        false => format!("{name} from {place}"),
    })
}

/// Records where a schema has references and images.
fn add_places(schema: &Json, source: &mut CollectionSource) {
    zod::walk(schema, &mut |place, schema| {
        if let Some(Json::String(collection)) = schema.get(REFERENCE) {
            source.references.push(ReferenceField {
                path: place.path.clone(),
                collection: collection.clone(),
            });
        }
        if schema.contains_key(IMAGE) && !place.path.is_empty() {
            let mut descriptions = place.descriptions.iter();
            source.images.push(ImageField {
                path: place.path.clone(),
                writable: !place.in_list,
                media_source: descriptions.find_map(|text| media_source_from_description(text)),
            });
        }
    });
}
