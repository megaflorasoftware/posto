//! JavaScript and TypeScript source, parsed by oxc.
//!
//! This is the one place that knows which parser Posto uses: everything that
//! reads a site's code (component props, MDX imports, framework configs) goes
//! through [`Module`], and walks the syntax tree with the re-exported node
//! types where it needs more. Nothing here runs or type-checks code.
//!
//! ```
//! use posto_core::js::ast::{Arena, Module};
//!
//! let arena = Arena::default();
//! let module = Module::parse(&arena, "config.ts", "const base = './posts'; export const x = { base };");
//! let declared = module.constant("x").and_then(|value| module.literal(value));
//! assert_eq!(declared.unwrap().stringify().unwrap(), r#"{"base":"./posts"}"#);
//! ```

use super::value::JsValue;
use ast::{
    BindingPattern, Declaration, ExportDefaultDeclarationKind, Expression, FormalParameters,
    ImportDeclaration, ImportDeclarationSpecifier, ModuleExportName, ObjectPropertyKind, Program,
    PropertyKey, Statement, UnaryOperator, VariableDeclarator,
};
use oxc_parser::{ParseOptions, Parser};
use oxc_span::SourceType;

/// Owns the source and syntax trees of the modules parsed into it.
pub use oxc_allocator::Allocator as Arena;
pub use oxc_ast::ast;
pub use oxc_ast_visit::{walk, Visit};
pub use oxc_span::{GetSpan, Span};

/// How deep constants may refer to each other before a literal is given up on.
const MAX_DEPTH: usize = 32;

/// A function's parameter: its name, unless it's taken apart, and the value it
/// has when it's left out.
pub type Parameter = (Option<String>, Option<JsValue>);

/// One parsed source file.
#[derive(Clone, Copy)]
pub struct Module<'a> {
    pub program: &'a Program<'a>,
    /// Whether the source has no syntax errors. The parser recovers from some;
    /// after the others the program is empty.
    pub valid: bool,
}

/// What an import or export refers to in the module it names.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ExportName {
    Default,
    Named(String),
    /// `* as name`: the module itself.
    Namespace,
}

impl ExportName {
    fn new(name: &str) -> Self {
        match name {
            "default" => ExportName::Default,
            name => ExportName::Named(name.to_string()),
        }
    }
}

/// One name bound by an import statement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    pub local: String,
    pub export: ExportName,
    pub spec: String,
    /// `import type …` or `{ type Name }`.
    pub type_only: bool,
}

/// One name a module exports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Export {
    /// Never a namespace.
    pub name: ExportName,
    pub source: ExportSource,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportSource {
    /// A name declared or imported in the same module.
    Local(String),
    /// `export default <expression>`.
    Expression,
    /// `export { name } from 'spec'`.
    From { spec: String, export: ExportName },
}

/// The text of a string literal. Half of a surrogate pair, which Rust strings
/// can't hold, makes it empty.
pub fn string_value(literal: &ast::StringLiteral) -> String {
    literal.value.as_str().unwrap_or_default().to_string()
}

fn module_export_name(name: &ModuleExportName) -> String {
    match name {
        ModuleExportName::IdentifierName(name) => name.name.to_string(),
        ModuleExportName::IdentifierReference(name) => name.name.to_string(),
        ModuleExportName::StringLiteral(name) => string_value(name),
    }
}

/// The declaration in a statement, exported or not. A default export only
/// counts when it is an interface, class or function with a name.
fn declared<'a>(statement: &'a Statement<'a>) -> Option<&'a Declaration<'a>> {
    match statement {
        Statement::ExportDeclaration(export) => Some(&export.declaration),
        statement => statement.as_declaration(),
    }
}

fn declared_names(declaration: &Declaration) -> Vec<String> {
    let id = match declaration {
        Declaration::VariableDeclaration(variables) => {
            let mut names = Vec::new();
            for declarator in &variables.declarations {
                binding_names(&declarator.id, &mut names);
            }
            return names;
        }
        Declaration::FunctionDeclaration(function) => function.id.as_ref(),
        Declaration::ClassDeclaration(class) => class.id.as_ref(),
        Declaration::TSTypeAliasDeclaration(alias) => Some(&alias.id),
        Declaration::TSInterfaceDeclaration(interface) => Some(&interface.id),
        Declaration::TSEnumDeclaration(declaration) => Some(&declaration.id),
        _ => None,
    };
    id.map(|id| id.name.to_string()).into_iter().collect()
}

pub(super) fn binding_names(pattern: &ast::BindingPattern, names: &mut Vec<String>) {
    use ast::BindingPattern as Pattern;
    match pattern {
        Pattern::BindingIdentifier(id) => names.push(id.name.to_string()),
        Pattern::ObjectPattern(object) => {
            for property in &object.properties {
                binding_names(&property.value, names);
            }
            if let Some(rest) = &object.rest {
                binding_names(&rest.argument, names);
            }
        }
        Pattern::ArrayPattern(array) => {
            for element in array.elements.iter().flatten() {
                binding_names(element, names);
            }
            if let Some(rest) = &array.rest {
                binding_names(&rest.argument, names);
            }
        }
        Pattern::AssignmentPattern(assignment) => binding_names(&assignment.left, names),
    }
}

/// The names one import statement binds.
fn statement_imports(statement: &ImportDeclaration) -> Vec<Import> {
    let import = |local: &str, export, type_only| Import {
        local: local.to_string(),
        export,
        spec: string_value(&statement.source),
        type_only: type_only || statement.import_kind.is_type(),
    };
    statement
        .specifiers
        .iter()
        .flatten()
        .map(|specifier| match specifier {
            ImportDeclarationSpecifier::ImportDefaultSpecifier(default) => {
                import(&default.local.name, ExportName::Default, false)
            }
            ImportDeclarationSpecifier::ImportNamespaceSpecifier(namespace) => {
                import(&namespace.local.name, ExportName::Namespace, false)
            }
            ImportDeclarationSpecifier::ImportSpecifier(named) => import(
                &named.local.name,
                ExportName::new(&module_export_name(&named.imported)),
                named.import_kind.is_type(),
            ),
        })
        .collect()
}

impl<'a> Module<'a> {
    /// Parses a file. Its extension decides the syntax; anything that isn't a
    /// script file (the frontmatter of an `.astro` component) is TypeScript.
    pub fn parse(arena: &'a Arena, path: &str, source: &str) -> Self {
        let source_type = SourceType::from_path(path).unwrap_or(SourceType::ts());
        Self::parse_as(arena, source, source_type.with_module(true))
    }

    /// Parses plain JavaScript, as MDX has it.
    pub fn parse_javascript(arena: &'a Arena, source: &str) -> Self {
        Self::parse_as(arena, source, SourceType::jsx())
    }

    fn parse_as(arena: &'a Arena, source: &str, source_type: SourceType) -> Self {
        let source = arena.alloc_str(source);
        let parsed = Parser::new(arena, source, source_type)
            .with_options(ParseOptions {
                // Astro components return early from their frontmatter.
                allow_return_outside_function: true,
                ..ParseOptions::default()
            })
            .parse();
        let valid = !parsed.fatal_error && parsed.diagnostics.is_empty();
        Module {
            program: arena.alloc(parsed.program),
            valid,
        }
    }

    /// A function's parameters.
    pub fn parameters(&self, params: &FormalParameters<'a>) -> Vec<Parameter> {
        let each = params.items.iter().map(|param| {
            let (pattern, default) = match &param.pattern {
                BindingPattern::AssignmentPattern(assigned) => {
                    (&assigned.left, Some(assigned.right.span()))
                }
                pattern => (
                    pattern,
                    param.initializer.as_ref().map(|value| value.span()),
                ),
            };
            let name = pattern.get_binding_identifier();
            let default = default.and_then(|span| parse_literal(self.text(span)));
            (name.map(|name| name.name.to_string()), default)
        });
        each.collect()
    }

    /// The source a node was parsed from.
    pub fn text(&self, span: Span) -> &'a str {
        &self.program.source_text[span.start as usize..span.end as usize]
    }

    pub fn imports(&self) -> Vec<Import> {
        self.program
            .body
            .iter()
            .filter_map(|statement| match statement {
                Statement::ImportDeclaration(import) => Some(statement_imports(import)),
                _ => None,
            })
            .flatten()
            .collect()
    }

    /// Every export with a name, types included.
    pub fn exports(&self) -> Vec<Export> {
        let mut exports = Vec::new();
        let mut push = |name, source| exports.push(Export { name, source });
        for statement in &self.program.body {
            match statement {
                Statement::ExportDeclaration(export) => {
                    for name in declared_names(&export.declaration) {
                        push(ExportName::Named(name.clone()), ExportSource::Local(name));
                    }
                }
                Statement::ExportDefaultDeclaration(export) => {
                    use ExportDefaultDeclarationKind as Kind;
                    let id = match &export.declaration {
                        Kind::FunctionDeclaration(function) => {
                            function.id.as_ref().map(|id| id.name.as_str())
                        }
                        Kind::ClassDeclaration(class) => {
                            class.id.as_ref().map(|id| id.name.as_str())
                        }
                        Kind::TSInterfaceDeclaration(interface) => Some(interface.id.name.as_str()),
                        Kind::Identifier(id) => Some(id.name.as_str()),
                        _ => None,
                    };
                    let source = id.map_or(ExportSource::Expression, |id| {
                        ExportSource::Local(id.to_string())
                    });
                    push(ExportName::Default, source);
                }
                Statement::ExportNamedDeclaration(export) => {
                    for specifier in &export.specifiers {
                        push(
                            ExportName::new(&module_export_name(&specifier.exported)),
                            ExportSource::Local(module_export_name(&specifier.local)),
                        );
                    }
                }
                Statement::ExportFromDeclaration(export) => {
                    for specifier in &export.specifiers {
                        push(
                            ExportName::new(&module_export_name(&specifier.exported)),
                            ExportSource::From {
                                spec: string_value(&export.source),
                                export: ExportName::new(&module_export_name(&specifier.local)),
                            },
                        );
                    }
                }
                Statement::ExportAllDeclaration(export) => {
                    if let Some(name) = &export.exported {
                        push(
                            ExportName::new(&module_export_name(name)),
                            ExportSource::From {
                                spec: string_value(&export.source),
                                export: ExportName::Namespace,
                            },
                        );
                    }
                }
                _ => {}
            }
        }
        exports
    }

    /// The modules of `export * from 'spec'`.
    pub fn star_exports(&self) -> Vec<&'a str> {
        self.program
            .body
            .iter()
            .filter_map(|statement| match statement {
                Statement::ExportAllDeclaration(export) if export.exported.is_none() => {
                    export.source.value.as_str()
                }
                _ => None,
            })
            .collect()
    }

    /// The top-level declarations, exported or not.
    pub fn declarations(&self) -> impl Iterator<Item = &'a Declaration<'a>> {
        self.program.body.iter().filter_map(declared)
    }

    /// The names of the top-level declarations and imports.
    pub fn bindings(&self) -> Vec<String> {
        let imported = self.imports().into_iter().map(|import| import.local);
        imported
            .chain(self.declarations().flat_map(declared_names))
            .collect()
    }

    fn declarator(&self, name: &str) -> Option<&'a VariableDeclarator<'a>> {
        self.declarations()
            .filter_map(|declaration| match declaration {
                Declaration::VariableDeclaration(variables) if variables.kind.is_const() => {
                    Some(&variables.declarations)
                }
                _ => None,
            })
            .flatten()
            .find(|declarator| {
                let id = declarator.id.get_binding_identifier();
                id.is_some_and(|id| id.name == name)
            })
    }

    /// What a top-level `const` is set to.
    pub fn constant(&self, name: &str) -> Option<&'a Expression<'a>> {
        self.declarator(name)?.init.as_ref()
    }

    /// The expression with same-file constants followed to their value, and
    /// without parentheses and type assertions.
    pub fn resolve<'e>(&self, expression: &'e Expression<'a>) -> &'e Expression<'a>
    where
        'a: 'e,
    {
        let mut expression = expression.get_inner_expression();
        for _ in 0..MAX_DEPTH {
            let Expression::Identifier(id) = expression else {
                break;
            };
            let Some(value) = self.constant(&id.name) else {
                break;
            };
            expression = value.get_inner_expression();
        }
        expression
    }

    /// The value of an expression made of literals and same-file constants.
    pub fn literal(&self, expression: &Expression<'a>) -> Option<JsValue> {
        self.literal_at(expression, 0)
    }

    fn literal_at(&self, expression: &Expression<'a>, depth: usize) -> Option<JsValue> {
        if depth > MAX_DEPTH {
            return None;
        }
        let nested = |expression: &Expression<'a>| self.literal_at(expression, depth + 1);
        Some(match self.resolve(expression) {
            Expression::BooleanLiteral(literal) => JsValue::Bool(literal.value),
            Expression::NullLiteral(_) => JsValue::Null,
            Expression::NumericLiteral(literal) => JsValue::Number(literal.value),
            Expression::StringLiteral(literal) => {
                JsValue::String(literal.value.as_str()?.to_string())
            }
            Expression::TemplateLiteral(template) if template.expressions.is_empty() => {
                let text = template.quasis.first()?.value.cooked?;
                JsValue::String(text.as_str()?.to_string())
            }
            Expression::Identifier(id) if id.name == "undefined" => JsValue::Undefined,
            Expression::UnaryExpression(unary) => {
                let JsValue::Number(number) = nested(&unary.argument)? else {
                    return None;
                };
                match unary.operator {
                    UnaryOperator::UnaryNegation => JsValue::Number(-number),
                    UnaryOperator::UnaryPlus => JsValue::Number(number),
                    _ => return None,
                }
            }
            Expression::StaticMemberExpression(member) => {
                match nested(&member.object)?.get(&member.property.name) {
                    JsValue::Undefined => return None,
                    value => value.clone(),
                }
            }
            Expression::ArrayExpression(array) => {
                let mut items = Vec::new();
                for element in &array.elements {
                    match element {
                        ast::ArrayExpressionElement::SpreadElement(spread) => {
                            let JsValue::Array(spread) = nested(&spread.argument)? else {
                                return None;
                            };
                            items.extend(spread);
                        }
                        element => items.push(nested(element.as_expression()?)?),
                    }
                }
                JsValue::Array(items)
            }
            Expression::ObjectExpression(object) => {
                let mut entries = Vec::new();
                for property in &object.properties {
                    match property {
                        ObjectPropertyKind::SpreadProperty(spread) => {
                            let JsValue::Object(spread) = nested(&spread.argument)? else {
                                return None;
                            };
                            for (key, value) in spread {
                                JsValue::set(&mut entries, key, value);
                            }
                        }
                        ObjectPropertyKind::ObjectProperty(property) => {
                            let key = property_name(&property.key, property.computed)?;
                            JsValue::set(&mut entries, key, nested(&property.value)?);
                        }
                    }
                }
                JsValue::Object(entries)
            }
            _ => return None,
        })
    }
}

/// The name of an object, pattern or type member, unless it's computed.
pub fn property_name(key: &PropertyKey, computed: bool) -> Option<String> {
    match key {
        PropertyKey::StaticIdentifier(name) if !computed => Some(name.name.to_string()),
        PropertyKey::StringLiteral(name) => Some(string_value(name)),
        PropertyKey::NumericLiteral(number) => Some(super::number_string(number.value)),
        _ => None,
    }
}

/// The value of source that is one literal: what a JSX attribute's braces
/// hold when they hold plain data.
pub fn parse_literal(source: &str) -> Option<JsValue> {
    let arena = Arena::default();
    // The parentheses keep a leading brace from opening a block. The line
    // break ends a trailing comment.
    let module = Module::parse_javascript(&arena, &format!("({source}\n)"));
    match module.program.body.as_slice() {
        [Statement::ExpressionStatement(statement)] if module.valid => {
            module.literal(&statement.expression)
        }
        _ => None,
    }
}

/// Whether source is one JavaScript expression, as a JSX attribute's braces
/// need. TypeScript syntax isn't: MDX doesn't take it.
pub fn is_expression(source: &str) -> bool {
    let arena = Arena::default();
    let source = arena.alloc_str(source);
    Parser::new(&arena, source, SourceType::jsx())
        .parse_expression()
        .is_ok()
}
