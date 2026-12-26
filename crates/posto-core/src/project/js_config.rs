//! The settings in a framework's JavaScript config, read without running it.
//! Only what [`js::eval`](crate::js::eval) can work out is known. The rest is
//! left out, as if it weren't there.

use crate::js::ast::ast::{Argument, CallExpression, Expression};
use crate::js::ast::{string_value, walk, Arena, ExportName, GetSpan, Module, Parameter, Visit};
use crate::js::eval::{Evaluator, Function, Properties, Value};
use crate::js::modules::Modules;
use crate::js::JsValue;
use crate::types::ProjectIo;

/// What a config file says.
pub(crate) struct JsConfig {
    settings: JsValue,
    /// What methods were given: `config.setInputDirectory('src')`. What isn't
    /// known is `undefined`.
    calls: Vec<(String, Vec<JsValue>)>,
    /// The files that `addCollection` takes, by the collection's name.
    collections: Vec<(String, Query)>,
    /// What `config.ignores` was told to add.
    ignores: Vec<String>,
    /// What `addPlugin` was given, as it's written.
    plugins: Vec<String>,
    /// What it imports.
    packages: Vec<String>,
    problem: Option<ConfigProblem>,
}

/// Why a config says less than it does when it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConfigProblem {
    /// It has a syntax error.
    Syntax,
    /// Something else makes its settings, such as a package.
    Unknown,
}

/// The files of a collection in an Eleventy config.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Query {
    /// `getFilteredByGlob`
    Globs(Vec<String>),
    /// `getFilteredByTag`
    Tag(String),
}

/// How far plugins that the site has itself are followed into each other.
const MAX_PLUGINS: usize = 4;

/// A shortcode that an Eleventy config adds.
pub(crate) struct AddedShortcode {
    pub name: String,
    /// It has content, which its function is given first.
    pub paired: bool,
    /// None when its function isn't found.
    pub parameters: Vec<Parameter>,
}

/// What a config function adds, itself and in the site's own plugins.
#[derive(Default)]
struct Added {
    collections: Vec<(String, Query)>,
    shortcodes: Vec<AddedShortcode>,
    ignores: Vec<String>,
}

/// Whether the shortcodes that a method adds have content between two tags.
/// `None` if it adds something else.
fn adds_paired(method: &str) -> Option<bool> {
    let name = method.strip_prefix("add")?.strip_suffix("Shortcode")?;
    let kinds = ["", "Async", "Liquid", "Nunjucks", "NunjucksAsync"];
    match name.strip_prefix("Paired") {
        Some(kind) => kinds.contains(&kind).then_some(true),
        None => kinds.contains(&name).then_some(false),
    }
}

impl Added {
    /// What the config at `path` adds.
    fn read(evaluator: &Evaluator, path: &str) -> Self {
        let mut added = Self::default();
        if let Some(Value::Function(function)) = evaluator.export(path, &ExportName::Default) {
            added.follow(evaluator, &function, 0);
        }
        added
    }

    fn follow<'a>(&mut self, evaluator: &Evaluator<'_, 'a>, function: &Function<'a>, depth: usize) {
        if depth > MAX_PLUGINS {
            return;
        }
        for effect in evaluator.effects(function, vec![Value::Given]) {
            if let Some(plugin) = evaluator.called_with_given(&effect) {
                self.follow(evaluator, &plugin, depth + 1);
                continue;
            }
            let mut next = Some(effect);
            // From the last call of a chain to the first.
            while let Some((receiver, method, args)) =
                next.take().and_then(|node| evaluator.method(&node))
            {
                let of_ignores = evaluator.member(&receiver).is_some_and(|(config, name)| {
                    name == "ignores" && matches!(evaluator.value(&config), Value::Given)
                });
                next = Some(receiver);
                let value = |index: usize| args.get(index).map(|arg| evaluator.value(arg));
                if of_ignores {
                    let path = value(0).and_then(|path| evaluator.text(&path));
                    self.ignores.extend(path.filter(|_| method == "add"));
                    continue;
                }
                if let Some(paired) = adds_paired(method) {
                    let name = value(0).and_then(|name| evaluator.text(&name));
                    let parameters = match value(1) {
                        Some(Value::Function(function)) => function.parameters(),
                        _ => Vec::new(),
                    };
                    self.shortcodes.extend(name.map(|name| AddedShortcode {
                        name,
                        paired,
                        parameters,
                    }));
                    continue;
                }
                match (method, value(0), value(1)) {
                    ("addPlugin", Some(Value::Function(plugin)), _) => {
                        self.follow(evaluator, &plugin, depth + 1);
                    }
                    ("addCollection", Some(name), Some(Value::Function(filter))) => {
                        let query = evaluator.text(&name).zip(query_of(&filter));
                        self.collections.extend(query);
                    }
                    _ => {}
                }
            }
        }
    }
}

/// The shortcodes that the Eleventy config at `path` adds.
pub(crate) fn added_shortcodes(path: &str, io: &dyn ProjectIo) -> Vec<AddedShortcode> {
    let arena = Arena::default();
    let modules = Modules::new(&arena, io);
    Added::read(&Evaluator::new(&modules), path).shortcodes
}

/// The files a collection's function starts from, if it's one kind.
fn query_of(filter: &Function) -> Option<Query> {
    let mut calls = Calls::new(filter.module());
    filter.walk(&mut calls);
    let queries = calls.found.into_iter().filter_map(|(method, given)| {
        let given = given.into_iter().next()?;
        Some(match (method.as_str(), given) {
            ("getFilteredByGlob", JsValue::String(glob)) => Query::Globs(vec![glob]),
            ("getFilteredByGlob", JsValue::Array(globs)) => {
                let globs = globs.iter().map(|glob| text(glob).map(str::to_string));
                Query::Globs(globs.collect::<Option<_>>()?)
            }
            ("getFilteredByTag", JsValue::String(tag)) => Query::Tag(tag),
            _ => return None,
        })
    });
    let queries: Vec<_> = queries.collect();
    match queries.as_slice() {
        [query] => Some(query.clone()),
        _ => None,
    }
}

/// The object that a JavaScript data file exports, or that its function
/// returns. What isn't known in it is `undefined`.
pub(crate) fn exported_data(path: &str, io: &dyn ProjectIo) -> Option<JsValue> {
    let arena = Arena::default();
    let modules = Modules::new(&arena, io);
    let evaluator = Evaluator::new(&modules);
    let exported = evaluator.export(path, &ExportName::Default)?;
    let options = options_of(&evaluator, exported)?;
    let mut entries = Vec::new();
    for entry in &options.entries {
        let value = options.get(&entry.name);
        let value = value.map_or(JsValue::Undefined, |value| known(&evaluator, value));
        JsValue::set(&mut entries, entry.name.clone(), value);
    }
    Some(JsValue::Object(entries))
}

/// The settings of the first of these config files there is.
pub(crate) fn config_options<'a>(
    evaluator: &Evaluator<'_, 'a>,
    root: &str,
    files: impl IntoIterator<Item = impl AsRef<str>>,
) -> Option<Properties<'a>> {
    files.into_iter().find_map(|name| {
        let path = format!("{root}/{}", name.as_ref());
        let exported = evaluator.export(&path, &ExportName::Default);
        // Eleventy also takes them from an export of this name.
        let named = evaluator.export(&path, &ExportName::Named("config".into()));
        if exported.is_none() && named.is_none() {
            return None;
        }
        let mut options = Properties::default();
        for value in [named, exported].into_iter().flatten() {
            options.extend(options_of(evaluator, value).unwrap_or_default());
        }
        Some(options)
    })
}

/// Whether a function of this name gives back the config that it's given.
fn gives_back(name: Option<&String>) -> bool {
    name.is_some_and(|name| ["defineConfig", "defineNuxtConfig"].contains(&name.as_str()))
}

/// The object that a config is, that `defineConfig` is given, or that a
/// function returns.
fn options_of<'a>(evaluator: &Evaluator<'_, 'a>, value: Value<'a>) -> Option<Properties<'a>> {
    match value {
        Value::Node(node) => evaluator.object(&node),
        Value::Call(callee, args) if gives_back(callee.path.last()) => {
            let options = evaluator.value(args.first()?);
            evaluator.step(None, || options_of(evaluator, options))
        }
        Value::Function(function) => {
            let returned = evaluator.apply(&function, vec![Value::Given]);
            evaluator.step(None, || options_of(evaluator, returned))
        }
        _ => None,
    }
}

/// Whether an export is written out, as an object or a function.
fn is_plain(exported: &Value) -> bool {
    match exported {
        Value::Function(_) | Value::Undefined => true,
        Value::Call(callee, _) => gives_back(callee.path.last()),
        Value::Node(node) => matches!(node.expression, Expression::ObjectExpression(_)),
        _ => false,
    }
}

/// A value without the parts that aren't known.
fn known<'a>(evaluator: &Evaluator<'_, 'a>, value: &Value<'a>) -> JsValue {
    let Value::Node(node) = value else {
        return JsValue::Undefined;
    };
    evaluator.step(JsValue::Undefined, || {
        if let Some(properties) = evaluator.object(node) {
            return known_object(evaluator, &properties);
        }
        if let Some(items) = evaluator.items(node) {
            return JsValue::Array(items.iter().map(|item| known(evaluator, item)).collect());
        }
        evaluator.scalar(value).unwrap_or(JsValue::Undefined)
    })
}

fn known_object<'a>(evaluator: &Evaluator<'_, 'a>, properties: &Properties<'a>) -> JsValue {
    let mut entries = Vec::new();
    for entry in &properties.entries {
        if let Some(value) = properties.get(&entry.name) {
            JsValue::set(&mut entries, entry.name.clone(), known(evaluator, value));
        }
    }
    JsValue::Object(entries)
}

impl JsConfig {
    /// The first of these config files that a site has.
    pub(crate) fn read(
        root: &str,
        files: impl IntoIterator<Item = impl AsRef<str>> + Clone,
        io: &dyn ProjectIo,
    ) -> Self {
        let arena = Arena::default();
        let modules = Modules::new(&arena, io);
        let evaluator = Evaluator::new(&modules);
        let options = config_options(&evaluator, root, files.clone()).unwrap_or_default();
        let mut config = Self {
            settings: known_object(&evaluator, &options),
            calls: Vec::new(),
            collections: Vec::new(),
            ignores: Vec::new(),
            plugins: Vec::new(),
            packages: Vec::new(),
            problem: None,
        };
        let paths = files.into_iter();
        let mut paths = paths.map(|name| format!("{root}/{}", name.as_ref()));
        let found = paths.find_map(|path| Some((modules.module(&path)?, path)));
        if let Some((module, path)) = found {
            let added = Added::read(&evaluator, &path);
            (config.collections, config.ignores) = (added.collections, added.ignores);
            let exported = evaluator.export(&path, &ExportName::Default);
            config.problem = match exported {
                _ if !module.valid => Some(ConfigProblem::Syntax),
                Some(exported) if !is_plain(&exported) => Some(ConfigProblem::Unknown),
                _ => None,
            };
            let mut calls = Calls::new(module);
            calls.visit_program(module.program);
            let imports = module.imports().into_iter().map(|import| import.spec);
            config.packages = imports.chain(calls.required).collect();
            (config.calls, config.plugins) = (calls.found, calls.plugins);
        }
        config
    }

    /// The setting at a path of names, and of numbers for what's in lists:
    /// `presets`, `0`, `1`.
    pub(crate) fn get(&self, path: &[&str]) -> &JsValue {
        path.iter().fold(&self.settings, |value, name| match value {
            JsValue::Array(items) => {
                let item = name.parse().ok().and_then(|at: usize| items.get(at));
                item.unwrap_or(&JsValue::Undefined)
            }
            value => value.get(name),
        })
    }

    /// Whether there's a setting at a path, also one that isn't known.
    pub(crate) fn has(&self, path: &[&str]) -> bool {
        let Some((name, above)) = path.split_last() else {
            return true;
        };
        match self.get(above) {
            JsValue::Object(entries) => entries.iter().any(|(known, _)| known == name),
            _ => false,
        }
    }

    pub(crate) fn text(&self, path: &[&str]) -> Option<String> {
        text(self.get(path)).map(str::to_string)
    }

    /// The text that a method of this name was given.
    pub(crate) fn given(&self, method: &str) -> Option<String> {
        self.all_given(method)
            .find_map(|given| text(given).map(str::to_string))
    }

    /// What each call of this method was given first, in order.
    pub(crate) fn all_given<'a>(&'a self, method: &'a str) -> impl Iterator<Item = &'a JsValue> {
        self.calls_of(method).filter_map(|given| given.first())
    }

    /// All that each call of this method was given, in order.
    pub(crate) fn calls_of<'a>(&'a self, method: &'a str) -> impl Iterator<Item = &'a [JsValue]> {
        let calls = self.calls.iter().filter(move |(name, _)| name == method);
        calls.map(|(_, given)| given.as_slice())
    }

    pub(crate) fn collections(&self) -> &[(String, Query)] {
        &self.collections
    }

    pub(crate) fn ignores(&self) -> &[String] {
        &self.ignores
    }

    /// Whether a method was given `false`.
    pub(crate) fn given_false(&self, method: &str) -> bool {
        self.all_given(method)
            .any(|given| *given == JsValue::Bool(false))
    }

    pub(crate) fn has_plugin(&self, name: &str) -> bool {
        self.plugins.iter().any(|plugin| plugin.ends_with(name))
    }

    pub(crate) fn problem(&self) -> Option<ConfigProblem> {
        self.problem
    }

    pub(crate) fn imports(&self, package: &str) -> bool {
        self.packages.iter().any(|name| name == package)
    }
}

pub(crate) fn text(value: &JsValue) -> Option<&str> {
    match value {
        JsValue::String(text) => Some(text),
        _ => None,
    }
}

struct Calls<'a> {
    module: Module<'a>,
    found: Vec<(String, Vec<JsValue>)>,
    plugins: Vec<String>,
    /// What `require` was given.
    required: Vec<String>,
}

impl<'a> Calls<'a> {
    fn new(module: Module<'a>) -> Self {
        Self {
            module,
            found: Vec::new(),
            plugins: Vec::new(),
            required: Vec::new(),
        }
    }
}

impl<'a> Visit<'a> for Calls<'a> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        // The calls before it in a chain are inside of it.
        walk::walk_call_expression(self, call);
        let given = call.arguments.first().and_then(Argument::as_expression);
        if let (Expression::Identifier(name), Some(Expression::StringLiteral(package))) =
            (&call.callee, given)
        {
            if name.name == "require" {
                self.required.push(string_value(package));
            }
        }
        let (Expression::StaticMemberExpression(method), Some(given)) = (&call.callee, given)
        else {
            return;
        };
        if method.property.name == "addPlugin" {
            let plugin = self.module.text(given.span());
            self.plugins.push(plugin.to_string());
        }
        let args = call.arguments.iter().map(|argument| {
            let value = argument
                .as_expression()
                .and_then(|arg| self.module.literal(arg));
            value.unwrap_or(JsValue::Undefined)
        });
        let args = args.collect();
        self.found.push((method.property.name.to_string(), args));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{DirFile, PathKind};

    struct Files(&'static [(&'static str, &'static str)]);

    impl ProjectIo for Files {
        fn path_exists(&self, path: &str, _: Option<PathKind>) -> Result<bool, String> {
            Ok(self.0.iter().any(|(name, _)| *name == path))
        }
        fn read_text_file_optional(&self, path: &str) -> Result<Option<String>, String> {
            let file = self.0.iter().find(|(name, _)| *name == path);
            Ok(file.map(|(_, source)| source.to_string()))
        }
        fn list_dir_files_optional(
            &self,
            _: &str,
            _: &[&str],
        ) -> Result<Option<Vec<DirFile>>, String> {
            Ok(None)
        }
    }

    fn astro(source: &'static str) -> JsConfig {
        let files = Vec::leak(vec![("/site/astro.config.mjs", source)]);
        JsConfig::read(
            "/site",
            ["astro.config.mjs", "astro.config.ts"],
            &Files(files),
        )
    }

    fn eleventy(source: &'static str) -> JsConfig {
        let files = Vec::leak(vec![("/site/eleventy.config.js", source)]);
        JsConfig::read("/site", ["eleventy.config.js"], &Files(files))
    }

    #[test]
    fn only_the_setting_itself_counts() {
        let config = astro(
            "import starlight from '@astrojs/starlight';\n\
             export default defineConfig({ /* site: 'https://old.dev', */\n\
             integrations: [starlight({ site: 'https://docs.dev' })],\n\
             vite: { base: '/vite', plugins: [a()] }, site: 'https://x.dev' } satisfies Config);",
        );
        assert_eq!(config.text(&["site"]).as_deref(), Some("https://x.dev"));
        assert_eq!(config.text(&["base"]), None);
        assert_eq!(config.text(&["vite", "base"]).as_deref(), Some("/vite"));
        assert!(config.imports("@astrojs/starlight") && !config.imports("starlight"));
    }

    #[test]
    fn settings_can_be_in_lists() {
        let config = astro(
            "export default { presets: [['classic', { docs: { path: 'manual' } }]], url: 'x' };",
        );
        let docs = config.text(&["presets", "0", "1", "docs", "path"]);
        assert_eq!(docs.as_deref(), Some("manual"));
        for path in [&["presets", "1"][..], &["presets", "docs"], &["url", "0"]] {
            assert_eq!(config.get(path), &JsValue::Undefined);
        }
    }

    #[test]
    fn constants_are_followed_but_nothing_is_computed() {
        let site = |source| astro(source).text(&["site"]);
        let config = "const url = 'https://x.dev'; const site = url; export default { site };";
        assert_eq!(site(config).as_deref(), Some("https://x.dev"));
        assert_eq!(
            site("export default { site: process.env.SITE ?? 'https://x.dev' };"),
            None
        );
        assert_eq!(site("export default { site: 'https://' + host };"), None);
        let files = &[
            (
                "/site/astro.config.ts",
                "import { SITE } from './src/consts'; export default { site: SITE.website };",
            ),
            (
                "/site/src/consts.ts",
                "export const SITE = { website: 'https://x.dev', year: now() } as const;",
            ),
        ];
        let config = JsConfig::read(
            "/site",
            ["astro.config.mjs", "astro.config.ts"],
            &Files(files),
        );
        assert_eq!(config.text(&["site"]).as_deref(), Some("https://x.dev"));
    }

    #[test]
    fn functions_return_settings() {
        for source in [
            "export default async function (config) { config.add(); return { dir: { input: 'a' } }; }",
            "module.exports = (config) => ({ dir: { input: 'a' } });",
            "module.exports = function (config) { return { dir: { input: 'a' } }; };",
            "export const config = { dir: { input: 'a' } }; export default function () {}",
            "module.exports = (config) => { if (config.x) { config.y(); } return { dir: { input: 'a' } }; };",
            "function setup() { return { dir: { input: 'a' } }; }\nmodule.exports = setup;",
        ] {
            assert_eq!(eleventy(source).text(&["dir", "input"]).as_deref(), Some("a"), "{source}");
        }
        let config = eleventy(
            "function notes(c) { c.addCollection('notes', api => api.getFilteredByTag('note')); }\n\
             const all = (api) => { const found = api.getFilteredByGlob(['./src/posts/*.md']); return found.reverse(); };\n\
             export default (c) => { c.addFilter('x', f).addCollection('posts', all); c.addPlugin(notes);\n\
             c.addCollection('odd', api => api.getAll()); c.addLayoutAlias('post', 'layouts/post.njk'); }",
        );
        let globs = Query::Globs(vec!["./src/posts/*.md".into()]);
        assert_eq!(
            config.collections(),
            [
                ("posts".into(), globs),
                ("notes".into(), Query::Tag("note".into()))
            ]
        );
        assert_eq!(
            config.calls_of("addLayoutAlias").next().map(<[_]>::len),
            Some(2)
        );
        let config = eleventy("export default (c) => { c.setInputDirectory('src'); }");
        assert_eq!(config.given("setInputDirectory").as_deref(), Some("src"));
    }

    #[test]
    fn methods_that_add_shortcodes() {
        assert_eq!(adds_paired("addShortcode"), Some(false));
        assert_eq!(adds_paired("addPairedShortcode"), Some(true));
        assert_eq!(adds_paired("addPairedNunjucksAsyncShortcode"), Some(true));
        assert_eq!(adds_paired("addLiquidShortcode"), Some(false));
        for other in ["addFilter", "addPairedOtherShortcode", "shortcode"] {
            assert_eq!(adds_paired(other), None, "{other}");
        }
    }
}
