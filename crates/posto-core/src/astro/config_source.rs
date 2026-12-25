//! Reads a content config without running it. What it can't work out, such as
//! a base from an environment variable or a loader from a package, comes back
//! unresolved with the reason, never as a guess.

use crate::astro::content_config::{
    site_path, CollectionSource, ContentConfig, FieldPath, ImageField, Location, ReferenceField,
};
use crate::js::ast::{Arena, ExportName};
use crate::js::eval::{Evaluator, External, Node, Properties, Value};
use crate::js::modules::Modules;
use crate::posto::annotations::media_source_from_description;
use crate::types::ProjectIo;
use std::cell::RefCell;
use std::collections::BTreeMap;

const CONTENT: &[&str] = &["astro:content", "astro/content/config"];
const LOADERS: &[&str] = &["astro/loaders"];
const STARLIGHT: &[&str] = &["@astrojs/starlight/loaders"];
/// Where `z` comes from.
const ZOD: &[&str] = &["astro/zod", "astro:schema", "zod", "zod/v3", "zod/v4"];

/// Astro's own config, in the order Astro looks for it.
pub const ASTRO_CONFIGS: [&str; 6] = [
    "astro.config.mjs",
    "astro.config.js",
    "astro.config.ts",
    "astro.config.mts",
    "astro.config.cjs",
    "astro.config.cts",
];

/// The content config, in the order Astro looks for it. `src` stands for the
/// site's own source folder.
pub static CONTENT_CONFIGS: [&str; 8] = [
    "src/content.config.mjs",
    "src/content.config.js",
    "src/content.config.mts",
    "src/content.config.ts",
    "src/content/config.mjs",
    "src/content/config.js",
    "src/content/config.mts",
    "src/content/config.ts",
];

/// What the site's content config says. This is where a source that knows
/// more than its text, such as running it, comes first.
pub fn load_content_config(root: &str, io: &dyn ProjectIo) -> Result<ContentConfig, String> {
    let arena = Arena::default();
    let modules = Modules::new(&arena, io);
    let Some(src_dir) = source_folder(root, &modules) else {
        return Ok(unread(
            "astro.config sets srcDir in a way Posto can't read".into(),
        ));
    };
    let folder = match src_dir.as_str() {
        "" => root.to_string(),
        src_dir => format!("{root}/{src_dir}"),
    };
    for name in CONTENT_CONFIGS {
        let path = format!("{folder}/{}", name.trim_start_matches("src/"));
        // An unreadable file is an error, not a site without a config.
        if io.read_text_file_optional(&path)?.is_some() {
            let reader = Reader {
                root,
                src_dir: &src_dir,
                modules: &modules,
                regex_flags: RefCell::default(),
            };
            return Ok(reader.config(&path));
        }
    }
    Ok(unread("the site has no content config".into()))
}

fn unread(problem: String) -> ContentConfig {
    ContentConfig {
        problem: Some(problem),
        ..ContentConfig::default()
    }
}

/// Astro's `srcDir`, relative to the site; `None` when it's set to something
/// that can't be worked out.
fn source_folder(root: &str, modules: &Modules) -> Option<String> {
    let default = || Some("src".to_string());
    let evaluator = Evaluator::new(modules);
    let config = ASTRO_CONFIGS
        .iter()
        .find_map(|name| evaluator.export(&format!("{root}/{name}"), &ExportName::Default));
    let options = match config {
        Some(Value::Call(callee, args)) if callee.is(&["astro/config"], "defineConfig") => {
            args.first().map(|options| evaluator.value(options))
        }
        config => config,
    };
    let Some(Value::Node(options)) = options else {
        return default();
    };
    let Some(options) = evaluator.object(&options) else {
        return default();
    };
    match options.get("srcDir") {
        Some(folder) => site_folder(root, &evaluator, folder)?.ok(),
        None if options.entries.iter().any(|entry| entry.name == "srcDir") => None,
        None => default(),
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

struct Reader<'m, 'a> {
    root: &'m str,
    src_dir: &'m str,
    modules: &'m Modules<'a>,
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
                let collection = SchemaReader {
                    config: &self,
                    // Each has its own limits, so one can't use up another's.
                    evaluator: Evaluator::new(self.modules),
                    within: RefCell::default(),
                }
                .collection(&entry.name, &entry.value);
                (entry.name, collection)
            })
            .collect();
        let complete = valid && !exported.open;
        ContentConfig {
            collections,
            complete,
            problem: (!complete).then(|| {
                "part of the content config's list of collections can't be read".to_string()
            }),
            regex_flags: self.regex_flags.into_inner(),
        }
    }
}

/// Where a schema expression's values go.
#[derive(Clone, Default)]
struct Place {
    path: FieldPath,
    in_list: bool,
    /// The CDN source a description around the expression names.
    media_source: Option<String>,
}

struct SchemaReader<'r, 'm, 'a> {
    config: &'r Reader<'m, 'a>,
    evaluator: Evaluator<'m, 'a>,
    /// The expressions being read, to notice schemas that contain themselves.
    within: RefCell<Vec<*const ()>>,
}

/// The function of zod's an external name is, such as `object`.
fn zod_function(external: &External) -> Option<&str> {
    let package = external.package.as_str();
    match external.path.as_slice() {
        [z, name] if z == "z" || z == "default" => {
            let known = package.is_empty() || ZOD.contains(&package) || CONTENT.contains(&package);
            known.then_some(name)
        }
        // `import * as z` and `import { object }`.
        [name] => ZOD.contains(&package).then_some(name),
        _ => None,
    }
}

impl<'a> SchemaReader<'_, '_, 'a> {
    fn collection(&self, name: &str, value: &Value<'a>) -> CollectionSource {
        const OPTIONS: &str = "its options can't be read from the content config";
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
            source.has_schema = true;
            let schema = match schema {
                Value::Function(function) => self.evaluator.apply(function, vec![Value::Given]),
                schema => schema.clone(),
            };
            self.schema(&schema, Place::default(), &mut source);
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
            custom_ids: data,
            ..CollectionSource::new(Location::Folder {
                base: self.content_folder(name),
                include,
                exclude: vec!["**/_*".into(), "**/_*/**".into()],
            })
        }
    }

    fn content_folder(&self, name: &str) -> String {
        match self.config.src_dir {
            "" => format!("content/{name}"),
            src_dir => format!("{src_dir}/content/{name}"),
        }
    }

    fn loader(&self, loader: &Value<'a>) -> CollectionSource {
        let Value::Call(callee, args) = loader else {
            return CollectionSource::unresolved("its loader isn't one Posto knows");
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
            CollectionSource::unresolved("its loader isn't one Posto knows")
        }
    }

    fn file(&self, args: &[Value<'a>]) -> CollectionSource {
        if args.len() > 1 {
            return CollectionSource::unresolved(
                "its file is read with options of its own, such as a parser",
            );
        }
        let path = args.first().and_then(|path| self.evaluator.text(path));
        match path.map(|path| site_path(&path)) {
            Some(Some(path)) => CollectionSource::new(Location::File { path }),
            Some(None) => CollectionSource::unresolved("its file is outside the site"),
            None => CollectionSource::unresolved(
                "its file's path can't be read from the content config",
            ),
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

    /// Records the references, images and patterns in a schema.
    fn schema(&self, value: &Value<'a>, place: Place, out: &mut CollectionSource) {
        // Where it's written tells an expression apart from every other.
        let id: Option<*const ()> = match value {
            Value::Node(node) => Some(std::ptr::from_ref(node.expression).cast()),
            Value::Call(_, args) => args
                .first()
                .map(|arg| std::ptr::from_ref(arg.expression).cast()),
            _ => None,
        };
        let repeats = |id| {
            self.within
                .borrow()
                .iter()
                .filter(|known| **known == id)
                .count()
        };
        // A helper may wrap its own result, so once more is fine.
        if id.is_some_and(|id| repeats(id) > 1) {
            return;
        }
        self.within.borrow_mut().extend(id);
        self.evaluator
            .step((), || self.schema_value(value, place, out));
        if id.is_some() {
            self.within.borrow_mut().pop();
        }
    }

    fn schema_value(&self, value: &Value<'a>, place: Place, out: &mut CollectionSource) {
        match value {
            Value::GivenCall if !place.path.is_empty() => out.images.push(ImageField {
                path: place.path,
                writable: !place.in_list,
                media_source: place.media_source,
            }),
            Value::Call(callee, args) if callee.is(CONTENT, "reference") => {
                let target = args.first().map(|target| self.evaluator.value(target));
                if let Some(collection) = target.and_then(|target| self.evaluator.text(&target)) {
                    out.references.push(ReferenceField {
                        path: place.path,
                        collection,
                    });
                }
            }
            Value::Call(callee, args) => {
                if let Some(function) = zod_function(callee) {
                    self.constructor(function, value, args, place, out);
                }
            }
            Value::Node(node) => {
                if let Some(alternatives) = self.evaluator.alternatives(node) {
                    for alternative in &alternatives {
                        self.schema(alternative, place.clone(), out);
                    }
                } else if let Some((receiver, method, args)) = self.evaluator.method(node) {
                    self.method(value, &receiver, method, &args, place, out);
                } else if let Some((object, name)) = self.evaluator.member(node) {
                    // `post.shape.title`
                    let field = self
                        .shape_member(&object)
                        .and_then(|shape| shape.get(name).cloned());
                    if let Some(field) = field {
                        self.schema(&field, place, out);
                    }
                }
            }
            _ => {}
        }
    }

    /// A schema made by a function of zod's.
    fn constructor(
        &self,
        function: &str,
        value: &Value<'a>,
        args: &[Node<'a>],
        mut place: Place,
        out: &mut CollectionSource,
    ) {
        match function {
            "object" | "strictObject" | "looseObject" => self.fields(value, &place, out),
            "array" | "set" | "union" | "discriminatedUnion" | "xor" | "intersection"
            | "optional" | "nullable" | "nullish" | "readonly" | "nonoptional" | "lazy"
            | "preprocess" | "pipe" => {
                place.in_list |= matches!(function, "array" | "set");
                for arg in args {
                    let arg = match self.evaluator.value(arg) {
                        Value::Function(schema) if function == "lazy" => {
                            self.evaluator.apply(&schema, Vec::new())
                        }
                        arg => arg,
                    };
                    let options = match &arg {
                        Value::Node(options) => self.evaluator.items(options),
                        _ => None,
                    };
                    for option in options.unwrap_or_else(|| vec![arg]) {
                        self.schema(&option, place.clone(), out);
                    }
                }
            }
            _ => {}
        }
    }

    /// A schema made by a method of another one.
    fn method(
        &self,
        value: &Value<'a>,
        receiver: &Node<'a>,
        method: &str,
        args: &[Node<'a>],
        mut place: Place,
        out: &mut CollectionSource,
    ) {
        let argument = args.first().map(|arg| self.evaluator.value(arg));
        match method {
            "extend" | "safeExtend" | "merge" | "pick" | "omit" => {
                return self.fields(value, &place, out)
            }
            "array" => place.in_list = true,
            "and" | "or" => {
                if let Some(other) = &argument {
                    self.schema(other, place.clone(), out);
                }
            }
            "regex" => {
                let regex = argument.and_then(|argument| self.evaluator.regex(&argument));
                if let Some((source, flags)) = regex.filter(|(_, flags)| !flags.is_empty()) {
                    self.config.regex_flags.borrow_mut().insert(source, flags);
                }
            }
            "describe" | "meta" => {
                let text = match &argument {
                    Some(Value::Node(options)) if method == "meta" => self
                        .evaluator
                        .object(options)
                        .and_then(|options| options.get("description").cloned()),
                    _ => argument,
                };
                let text = text.and_then(|text| self.evaluator.text(&text));
                // The description added last is the schema's.
                if place.media_source.is_none() {
                    place.media_source = text.and_then(|text| media_source_from_description(&text));
                }
            }
            _ => {}
        }
        self.schema(&self.evaluator.value(receiver), place, out);
    }

    fn fields(&self, object: &Value<'a>, place: &Place, out: &mut CollectionSource) {
        for field in self.shape(object).unwrap_or_default().entries {
            let place = Place {
                path: [place.path.as_slice(), &[field.name]].concat(),
                in_list: place.in_list,
                media_source: None,
            };
            self.schema(&field.value, place, out);
        }
    }

    /// The fields of an object schema.
    fn shape(&self, schema: &Value<'a>) -> Option<Properties<'a>> {
        self.evaluator.step(None, || match schema {
            Value::Call(callee, args) => {
                let function = zod_function(callee)?;
                matches!(function, "object" | "strictObject" | "looseObject").then_some(())?;
                self.shape_literal(args.first()?)
            }
            Value::Node(node) => {
                let (receiver, method, args) = self.evaluator.method(node)?;
                if matches!(method, "array" | "and" | "or") {
                    return None;
                }
                let mut shape = self.shape(&self.evaluator.value(&receiver))?;
                match method {
                    "extend" | "safeExtend" => {
                        shape.extend(self.shape_literal(args.first()?).unwrap_or_default())
                    }
                    "merge" => {
                        let other = self.evaluator.value(args.first()?);
                        shape.extend(self.shape(&other).unwrap_or_default());
                    }
                    "pick" | "omit" => {
                        let Value::Node(names) = self.evaluator.value(args.first()?) else {
                            return None;
                        };
                        let names = self.evaluator.object(&names)?;
                        let named =
                            |name: &str| names.entries.iter().any(|entry| entry.name == name);
                        shape
                            .entries
                            .retain(|field| named(&field.name) == (method == "pick"));
                    }
                    _ => {}
                }
                Some(shape)
            }
            _ => None,
        })
    }

    /// Fields written as an object, in which `...post.shape` adds another
    /// schema's.
    fn shape_literal(&self, fields: &Node<'a>) -> Option<Properties<'a>> {
        let Value::Node(object) = self.evaluator.value(fields) else {
            return None;
        };
        self.shape_member(&object).or_else(|| {
            self.evaluator
                .object_with(&object, &|spread| match self.evaluator.value(spread) {
                    Value::Node(spread) => self.shape_member(&spread),
                    _ => None,
                })
        })
    }

    /// The fields of the schema `node` takes the `.shape` of.
    fn shape_member(&self, node: &Node<'a>) -> Option<Properties<'a>> {
        let (schema, name) = self.evaluator.member(node)?;
        (name == "shape").then(|| self.shape(&self.evaluator.value(&schema)))?
    }
}
