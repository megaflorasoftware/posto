//! The settings in a framework's JavaScript config, read without running it.
//! Only what's written out can be known: a value that's computed is left out,
//! as if it weren't there.

use crate::js::ast::ast::{
    Argument, ArrowFunctionBody, AssignmentTarget, CallExpression, Declaration,
    ExportDefaultDeclarationKind, Expression, FunctionBody, ObjectPropertyKind, Statement,
};
use crate::js::ast::{property_name, walk, Arena, Module, Visit};
use crate::js::modules::Modules;
use crate::js::JsValue;
use crate::project::detect::{marker_paths, ProjectEvidence};
use crate::types::ProjectIo;

/// How many constants, imports and functions are followed to a value.
const MAX_DEPTH: usize = 8;

/// What a config file says.
pub(crate) struct JsConfig {
    settings: JsValue,
    /// What methods were given: `config.setInputDirectory('src')`.
    calls: Vec<(String, String)>,
    packages: Vec<String>,
}

impl JsConfig {
    /// The first of a site's config files of this kind.
    pub(crate) fn read(root: &str, evidence: ProjectEvidence, io: &dyn ProjectIo) -> Self {
        let mut config = Self {
            settings: JsValue::Undefined,
            calls: Vec::new(),
            packages: Vec::new(),
        };
        let arena = Arena::default();
        let modules = Modules::new(&arena, io);
        let mut paths = marker_paths(evidence).into_iter();
        let file = paths.find_map(|path| {
            let path = format!("{root}/{path}");
            Some((modules.module(&path)?, path))
        });
        let Some((module, path)) = file else {
            return config;
        };
        config.packages = module
            .imports()
            .into_iter()
            .map(|import| import.spec)
            .collect();
        let source = Source {
            modules: &modules,
            module,
            path: &path,
        };
        config.settings = source.settings();
        let mut calls = Calls {
            module,
            found: &mut config.calls,
        };
        calls.visit_program(module.program);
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
        let (_, given) = self.calls.iter().find(|(name, _)| name == method)?;
        Some(given.clone())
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
    found: &'c mut Vec<(String, String)>,
}

impl<'a> Visit<'a> for Calls<'a, '_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let given = call.arguments.first().and_then(Argument::as_expression);
        let given = given.and_then(|given| self.module.literal(given));
        if let (Expression::StaticMemberExpression(method), Some(JsValue::String(given))) =
            (&call.callee, given)
        {
            self.found.push((method.property.name.to_string(), given));
        }
        walk::walk_call_expression(self, call);
    }
}

/// A module, with what's needed to follow its imports.
struct Source<'a, 'm> {
    modules: &'m Modules<'a>,
    module: Module<'a>,
    path: &'m str,
}

impl<'a> Source<'a, '_> {
    /// What the module exports as its default, on top of its export `config`,
    /// where Eleventy also looks.
    fn settings(&self) -> JsValue {
        let mut settings = Vec::new();
        let mut add = |value: Option<JsValue>| {
            if let Some(JsValue::Object(entries)) = value {
                for (key, value) in entries {
                    JsValue::set(&mut settings, key, value);
                }
            }
        };
        add(self
            .module
            .constant("config")
            .and_then(|config| self.object_of(config, 0)));
        for statement in &self.module.program.body {
            match statement {
                Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                        add(function
                            .body
                            .as_ref()
                            .and_then(|body| self.returned(body, 0)));
                    }
                    default => {
                        add(default
                            .as_expression()
                            .and_then(|value| self.object_of(value, 0)));
                    }
                },
                Statement::ExpressionStatement(statement) => {
                    let Expression::AssignmentExpression(assigned) = &statement.expression else {
                        continue;
                    };
                    let AssignmentTarget::StaticMemberExpression(target) = &assigned.left else {
                        continue;
                    };
                    if ["module.exports", "module.exports.config"]
                        .contains(&self.module.text(target.span))
                    {
                        add(self.object_of(&assigned.right, 0));
                    }
                }
                _ => {}
            }
        }
        JsValue::Object(settings)
    }

    /// The object that a value is, that a function returns, or that a helper
    /// such as `defineConfig` is given.
    fn object_of(&self, value: &Expression<'a>, depth: usize) -> Option<JsValue> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.module.resolve(value) {
            Expression::CallExpression(call) => {
                self.object_of(call.arguments.first()?.as_expression()?, depth + 1)
            }
            Expression::ArrowFunctionExpression(function) => match &function.body {
                ArrowFunctionBody::FunctionBody(body) => self.returned(body, depth),
                body => self.object_of(body.as_expression()?, depth + 1),
            },
            Expression::FunctionExpression(function) => {
                self.returned(function.body.as_ref()?, depth)
            }
            Expression::Identifier(name) => {
                let declared = self
                    .module
                    .declarations()
                    .find_map(|declared| match declared {
                        Declaration::FunctionDeclaration(function)
                            if function.id.as_ref().is_some_and(|id| id.name == name.name) =>
                        {
                            function.body.as_ref()
                        }
                        _ => None,
                    });
                match declared {
                    Some(body) => self.returned(body, depth),
                    None => self.value(value, depth),
                }
            }
            _ => self.value(value, depth),
        }
    }

    fn returned(&self, body: &FunctionBody<'a>, depth: usize) -> Option<JsValue> {
        body.statements
            .iter()
            .rev()
            .find_map(|statement| match statement {
                Statement::ReturnStatement(returned) => {
                    self.object_of(returned.argument.as_ref()?, depth + 1)
                }
                _ => None,
            })
    }

    /// A value, without the parts of an object that aren't known.
    fn value(&self, value: &Expression<'a>, depth: usize) -> Option<JsValue> {
        if let Some(literal) = self.module.literal(value) {
            return Some(literal);
        }
        if depth > MAX_DEPTH {
            return None;
        }
        match self.module.resolve(value) {
            Expression::ObjectExpression(object) => {
                let mut entries = Vec::new();
                for property in &object.properties {
                    match property {
                        ObjectPropertyKind::ObjectProperty(property) => {
                            let key = property_name(&property.key, property.computed);
                            let value = self.value(&property.value, depth + 1);
                            if let (Some(key), Some(value)) = (key, value) {
                                JsValue::set(&mut entries, key, value);
                            }
                        }
                        ObjectPropertyKind::SpreadProperty(spread) => {
                            if let Some(JsValue::Object(spread)) =
                                self.value(&spread.argument, depth + 1)
                            {
                                for (key, value) in spread {
                                    JsValue::set(&mut entries, key, value);
                                }
                            }
                        }
                    }
                }
                Some(JsValue::Object(entries))
            }
            Expression::StaticMemberExpression(member) => {
                match self
                    .value(&member.object, depth + 1)?
                    .get(&member.property.name)
                {
                    JsValue::Undefined => None,
                    value => Some(value.clone()),
                }
            }
            Expression::Identifier(name) => {
                let imports = self.module.imports();
                let import = imports
                    .iter()
                    .find(|import| name.name == import.local.as_str())?;
                let found = self
                    .modules
                    .import(self.path, &import.spec, &import.export)?;
                let source = Source {
                    modules: self.modules,
                    module: self.modules.module(&found.path)?,
                    path: &found.path,
                };
                source.value(source.module.constant(&found.local?)?, depth + 1)
            }
            _ => None,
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
        JsConfig::read("/site", ProjectEvidence::AstroConfig, &Files(files))
    }

    fn eleventy(source: &'static str) -> JsConfig {
        let files = Vec::leak(vec![("/site/eleventy.config.js", source)]);
        JsConfig::read("/site", ProjectEvidence::EleventyConfig, &Files(files))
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
        let config = JsConfig::read("/site", ProjectEvidence::AstroConfig, &Files(files));
        assert_eq!(config.text(&["site"]).as_deref(), Some("https://x.dev"));
    }

    #[test]
    fn functions_return_settings() {
        for source in [
            "export default async function (config) { config.add(); return { dir: { input: 'a' } }; }",
            "module.exports = (config) => ({ dir: { input: 'a' } });",
            "module.exports = function (config) { return { dir: { input: 'a' } }; };",
            "export const config = { dir: { input: 'a' } }; export default function () {}",
            "function setup() { return { dir: { input: 'a' } }; }\nmodule.exports = setup;",
        ] {
            assert_eq!(eleventy(source).text(&["dir", "input"]).as_deref(), Some("a"), "{source}");
        }
        let config = eleventy("export default (c) => { c.setInputDirectory('src'); }");
        assert_eq!(config.given("setInputDirectory").as_deref(), Some("src"));
    }
}
