//! The settings in a framework's JavaScript config, read without running it.
//! Only what [`js::eval`](crate::js::eval) can work out is known. The rest is
//! left out, as if it weren't there.

use crate::js::ast::ast::{Argument, CallExpression, Expression};
use crate::js::ast::{walk, Arena, ExportName, GetSpan, Module, Visit};
use crate::js::eval::{Evaluator, Properties, Value};
use crate::js::modules::Modules;
use crate::js::JsValue;
use crate::types::ProjectIo;

/// What a config file says.
pub(crate) struct JsConfig {
    settings: JsValue,
    /// What methods were given: `config.setInputDirectory('src')`.
    calls: Vec<(String, JsValue)>,
    /// What `addPlugin` was given, as it's written.
    plugins: Vec<String>,
    packages: Vec<String>,
}

/// The settings of the first of these config files there is.
pub(crate) fn config_options<'a>(
    evaluator: &Evaluator<'_, 'a>,
    root: &str,
    files: impl IntoIterator<Item = &'static str>,
) -> Option<Properties<'a>> {
    files.into_iter().find_map(|name| {
        let path = format!("{root}/{name}");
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

/// The object that a config is, that `defineConfig` is given, or that a
/// function returns.
fn options_of<'a>(evaluator: &Evaluator<'_, 'a>, value: Value<'a>) -> Option<Properties<'a>> {
    match value {
        Value::Node(node) => evaluator.object(&node),
        Value::Call(callee, args) if callee.path.last()? == "defineConfig" => {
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
        files: impl IntoIterator<Item = &'static str> + Clone,
        io: &dyn ProjectIo,
    ) -> Self {
        let arena = Arena::default();
        let modules = Modules::new(&arena, io);
        let evaluator = Evaluator::new(&modules);
        let options = config_options(&evaluator, root, files.clone()).unwrap_or_default();
        let mut config = Self {
            settings: known_object(&evaluator, &options),
            calls: Vec::new(),
            plugins: Vec::new(),
            packages: Vec::new(),
        };
        let mut files = files.into_iter();
        if let Some(module) = files.find_map(|name| modules.module(&format!("{root}/{name}"))) {
            let imports = module.imports().into_iter();
            config.packages = imports.map(|import| import.spec).collect();
            let (found, plugins) = (&mut config.calls, &mut config.plugins);
            let mut calls = Calls {
                module,
                found,
                plugins,
            };
            calls.visit_program(module.program);
        }
        config
    }

    /// The setting at a path of names.
    pub(crate) fn get(&self, path: &[&str]) -> &JsValue {
        path.iter()
            .fold(&self.settings, |value, name| value.get(name))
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
        let calls = self.calls.iter().filter(move |(name, _)| name == method);
        calls.map(|(_, given)| given)
    }

    pub(crate) fn has_plugin(&self, name: &str) -> bool {
        self.plugins.iter().any(|plugin| plugin.ends_with(name))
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

struct Calls<'a, 'c> {
    module: Module<'a>,
    found: &'c mut Vec<(String, JsValue)>,
    plugins: &'c mut Vec<String>,
}

impl<'a> Visit<'a> for Calls<'a, '_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        // The calls before it in a chain are inside of it.
        walk::walk_call_expression(self, call);
        let given = call.arguments.first().and_then(Argument::as_expression);
        let (Expression::StaticMemberExpression(method), Some(given)) = (&call.callee, given)
        else {
            return;
        };
        if method.property.name == "addPlugin" {
            let plugin = self.module.text(given.span());
            self.plugins.push(plugin.to_string());
        }
        if let Some(value) = self.module.literal(given) {
            self.found.push((method.property.name.to_string(), value));
        }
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
        let config = eleventy("export default (c) => { c.setInputDirectory('src'); }");
        assert_eq!(config.given("setInputDirectory").as_deref(), Some("src"));
    }
}
