//! An Eleventy site's own shortcodes, read from its config: the calls of
//! `addShortcode("name", …)` and `addPairedShortcode("name", …)` in it and in the
//! site's files it imports, with the parameters of their functions. Those that a
//! package adds, or that are named while the config runs, aren't found.

use crate::body_syntax::TemplateSyntax;
use crate::js::ast::ast::{Argument, CallExpression, Expression, Statement, VariableDeclarator};
use crate::js::ast::{string_value, walk, Arena, GetSpan, Module, Parameter, Visit};
use crate::js::eval::{Evaluator, Value};
use crate::js::modules::Modules;
use crate::js::JsValue;
use crate::project::adapter::{ComponentFields, ComponentRef, ComponentSchemaSource};
use crate::project::detect::{marker_paths, ProjectEvidence};
use crate::shortcodes::{Content, TagForm};
use crate::types::{Field, Label, PathKind, ProjectIo, SiteConfig};
use serde_json::json;
use std::collections::HashMap;

pub struct EleventyShortcodes;

pub static ELEVENTY_SHORTCODES: EleventyShortcodes = EleventyShortcodes;

/// How many of the site's files are looked through.
const MAX_FILES: usize = 64;

struct Shortcode {
    name: String,
    paired: bool,
    parameters: Vec<Parameter>,
}

/// What a shortcode's function is given as.
enum Given {
    Function(Vec<Parameter>),
    /// A name, or something in an object.
    Expression(String),
}

/// Goes through one file.
struct Calls<'a> {
    module: Module<'a>,
    /// The parameters of the functions in it, wherever those are.
    functions: HashMap<String, Vec<Parameter>>,
    added: Vec<(String, bool, Given)>,
    required: Vec<String>,
}

/// Whether the shortcodes that a method adds have content between two tags.
/// `None` if it adds something else.
fn adds(method: &str) -> Option<bool> {
    let name = method.strip_prefix("add")?.strip_suffix("Shortcode")?;
    let kinds = ["", "Async", "Liquid", "Nunjucks", "NunjucksAsync"];
    match name.strip_prefix("Paired") {
        Some(kind) => kinds.contains(&kind).then_some(true),
        None => kinds.contains(&name).then_some(false),
    }
}

impl<'a> Calls<'a> {
    fn function(&self, expression: &Expression<'a>) -> Option<Vec<Parameter>> {
        match expression.get_inner_expression() {
            Expression::ArrowFunctionExpression(arrow) => {
                Some(self.module.parameters(&arrow.params))
            }
            Expression::FunctionExpression(function) => {
                Some(self.module.parameters(&function.params))
            }
            _ => None,
        }
    }
}

impl<'a> Visit<'a> for Calls<'a> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let argument = |at: usize| call.arguments.get(at).and_then(Argument::as_expression);
        let text = argument(0).and_then(|given| match given.get_inner_expression() {
            Expression::StringLiteral(text) => Some(string_value(text)),
            _ => None,
        });
        match call.callee.get_inner_expression() {
            Expression::StaticMemberExpression(member) => {
                let paired = adds(&member.property.name);
                if let (Some(paired), Some(name), Some(given)) = (paired, text, argument(1)) {
                    let given = match self.function(given) {
                        Some(parameters) => Given::Function(parameters),
                        None => Given::Expression(self.module.text(given.span()).to_string()),
                    };
                    self.added.push((name, paired, given));
                }
            }
            Expression::Identifier(id) if id.name == "require" => self.required.extend(text),
            _ => {}
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_statement(&mut self, statement: &Statement<'a>) {
        if let Statement::FunctionDeclaration(function) = statement {
            let parameters = self.module.parameters(&function.params);
            let name = function.id.as_ref().map(|id| id.name.to_string());
            self.functions.extend(name.map(|name| (name, parameters)));
        }
        walk::walk_statement(self, statement);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        let function = declarator
            .init
            .as_ref()
            .and_then(|init| self.function(init));
        let name = declarator.id.get_binding_identifier();
        if let (Some(name), Some(parameters)) = (name, function) {
            self.functions.insert(name.name.to_string(), parameters);
        }
        walk::walk_variable_declarator(self, declarator);
    }
}

fn config(root: &str, io: &dyn ProjectIo) -> Option<String> {
    let paths = marker_paths(ProjectEvidence::EleventyConfig).into_iter();
    let mut paths = paths.map(|name| format!("{root}/{name}"));
    paths.find(|path| io.path_exists(path, Some(PathKind::File)) == Ok(true))
}

/// The shortcodes that the file at `path` adds, and the files it imports.
fn read(path: &str, modules: &Modules) -> Option<(Vec<Shortcode>, Vec<String>)> {
    let module = modules.module(path)?;
    let mut calls = Calls {
        module,
        functions: HashMap::new(),
        added: Vec::new(),
        required: Vec::new(),
    };
    calls.visit_program(module.program);
    let evaluator = Evaluator::new(modules);
    let functions = calls.functions;
    let shortcodes = calls.added.into_iter().map(|(name, paired, given)| {
        let parameters = match given {
            Given::Function(parameters) => parameters,
            Given::Expression(source) => match evaluator.expression(path, &source) {
                Value::Function(function) => function.parameters(),
                // One declared inside of the config's function.
                _ => functions.get(&source).cloned().unwrap_or_default(),
            },
        };
        Shortcode {
            name,
            paired,
            parameters,
        }
    });
    let shortcodes = shortcodes.collect();
    let imports = module.imports().into_iter().map(|import| import.spec);
    let files = imports.chain(calls.required);
    let files = files.filter_map(|spec| modules.resolve(path, &spec));
    Some((shortcodes, files.collect()))
}

/// Parameters are given by their position. The function's names for them say
/// what they are.
fn field((at, (name, default)): (usize, Parameter)) -> Field {
    let kind = match &default {
        Some(JsValue::Bool(_)) => "boolean",
        Some(JsValue::Number(_)) => "number",
        _ => "string",
    };
    let mut field = Field {
        name: at.to_string(),
        kind: kind.into(),
        label: Some(Label::Text(
            name.unwrap_or_else(|| format!("Parameter {}", at + 1)),
        )),
        ..Field::default()
    };
    if let Some(JsValue::Bool(default)) = default {
        field.default = Some(json!(default));
        // Whatever comes after it moves up if it's left out.
        field.options.mdx_explicit = Some(true);
    }
    field
}

impl ComponentSchemaSource for EleventyShortcodes {
    fn form(&self) -> TagForm {
        TagForm::Tag
    }

    fn component_dirs(&self, _: &str) -> Vec<String> {
        vec!["the Eleventy config".into()]
    }

    fn list_components(&self, root: &str, io: &dyn ProjectIo) -> Result<Vec<ComponentRef>, String> {
        let arena = Arena::default();
        let modules = Modules::new(&arena, io);
        let mut files: Vec<String> = config(root, io).into_iter().collect();
        let mut components: Vec<ComponentRef> = Vec::new();
        let mut at = 0;
        while let Some(path) = files.get(at).cloned() {
            at += 1;
            let (shortcodes, imports) = read(&path, &modules).unwrap_or_default();
            for Shortcode { name, .. } in shortcodes {
                if !components.iter().any(|known| known.name == name) {
                    components.push(ComponentRef {
                        name,
                        path: path.clone(),
                        export: None,
                    });
                }
            }
            for file in imports {
                if !files.contains(&file) && files.len() < MAX_FILES {
                    files.push(file);
                }
            }
        }
        Ok(components)
    }

    fn component_fields(
        &self,
        component: &ComponentRef,
        io: &dyn ProjectIo,
        _: Option<&SiteConfig>,
    ) -> Result<Option<ComponentFields>, String> {
        let arena = Arena::default();
        let modules = Modules::new(&arena, io);
        let found = read(&component.path, &modules).map(|(shortcodes, _)| shortcodes);
        let mut found = found.into_iter().flatten();
        let Some(shortcode) = found.find(|shortcode| shortcode.name == component.name) else {
            return Ok(None);
        };
        // The first one is what's between the tags. It's Markdown before the
        // rest of the page is, unless its name says otherwise.
        let parameters = shortcode.parameters.into_iter();
        let parameters = parameters.skip(usize::from(shortcode.paired));
        let is_code = TemplateSyntax::ELEVENTY
            .verbatim
            .contains(&&*shortcode.name);
        let content = match shortcode.paired {
            false => Content::None,
            true if is_code => Content::Verbatim,
            true => Content::Markdown,
        };
        let fields = parameters.enumerate().map(field).collect();
        Ok(Some(ComponentFields::of_shortcode(fields, content)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn methods_that_add_shortcodes() {
        assert_eq!(adds("addShortcode"), Some(false));
        assert_eq!(adds("addPairedShortcode"), Some(true));
        assert_eq!(adds("addPairedNunjucksAsyncShortcode"), Some(true));
        assert_eq!(adds("addLiquidShortcode"), Some(false));
        for other in ["addFilter", "addPairedOtherShortcode", "shortcode"] {
            assert_eq!(adds(other), None, "{other}");
        }
    }
}
