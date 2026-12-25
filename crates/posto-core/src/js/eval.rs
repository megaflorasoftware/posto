//! Working out what an expression in a config stands for, without running it:
//! names are followed to their declarations, in the file or in one it imports,
//! and calls of the site's own functions to what those return. Whatever takes
//! more than that, such as a condition or a loop, has no answer.

use super::ast::ast::{
    Argument, ArrayExpressionElement, ArrowFunctionBody, BinaryOperator, BindingPattern,
    Declaration, ExportDefaultDeclarationKind, Expression, FormalParameters, ObjectPropertyKind,
    RegExpLiteral, Statement,
};
use super::ast::{property_name, ExportName, Module, Parameter};
use super::modules::{join_path, Modules};
use super::JsValue;
use std::cell::Cell;
use std::rc::Rc;

/// How deep names, calls and nested values are followed.
const MAX_DEPTH: usize = 64;
/// How many steps one evaluation takes at most, for values that refer to each
/// other in many ways.
const MAX_STEPS: usize = 100_000;

/// An expression, and where its names have their meaning.
#[derive(Clone)]
pub struct Node<'a> {
    pub expression: &'a Expression<'a>,
    scope: Rc<Scope<'a>>,
}

struct Scope<'a> {
    path: Rc<str>,
    module: Module<'a>,
    /// The function the expression is in; `None` at the top of the file.
    function: Option<Call<'a>>,
}

struct Call<'a> {
    outer: Rc<Scope<'a>>,
    params: Vec<(String, Value<'a>)>,
    body: &'a [Statement<'a>],
}

/// Something from a package, or a name nothing declares: `path` is what's
/// used of it, as in `z.object`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct External {
    /// The package; empty for an undeclared name.
    pub package: String,
    pub path: Vec<String>,
}

impl External {
    /// Whether this is `name` from one of `packages`. An undeclared name
    /// counts: its import may only be missing because the file is being
    /// written.
    pub fn is(&self, packages: &[&str], name: &str) -> bool {
        self.path.len() == 1
            && self.path[0] == name
            && (self.package.is_empty() || packages.contains(&self.package.as_str()))
    }
}

/// What an expression stands for, as far as that can be followed.
#[derive(Clone)]
pub enum Value<'a> {
    /// The argument the caller put in, or a part of it.
    Given,
    External(External),
    /// A call of something external.
    Call(External, Vec<Node<'a>>),
    /// A call of [`Value::Given`].
    GivenCall,
    Function(Function<'a>),
    /// Any other expression. For a name or a call, that's all there is to know.
    Node(Node<'a>),
    Undefined,
    Unknown,
}

#[derive(Clone)]
pub struct Function<'a> {
    params: &'a FormalParameters<'a>,
    body: Body<'a>,
    scope: Rc<Scope<'a>>,
}

impl Function<'_> {
    pub fn parameters(&self) -> Vec<Parameter> {
        self.scope.module.parameters(self.params)
    }
}

#[derive(Clone, Copy)]
enum Body<'a> {
    Expression(&'a Expression<'a>),
    Statements(&'a [Statement<'a>]),
}

/// An object literal's properties, spreads included. `open` when it may have
/// others, or others may replace the ones before.
#[derive(Clone, Default)]
pub struct Properties<'a> {
    pub entries: Vec<Property<'a>>,
    pub open: bool,
}

#[derive(Clone)]
pub struct Property<'a> {
    pub name: String,
    pub value: Value<'a>,
    /// Nothing unknown after it could have replaced it.
    certain: bool,
}

impl<'a> Properties<'a> {
    pub fn get(&self, name: &str) -> Option<&Value<'a>> {
        let mut entries = self.entries.iter();
        entries
            .find(|entry| entry.name == name && entry.certain)
            .map(|entry| &entry.value)
            .filter(|value| !matches!(value, Value::Undefined))
    }

    /// Whether the object has the property, or may have it.
    pub fn may_have(&self, name: &str) -> bool {
        let mut entries = self.entries.iter();
        match entries.find(|entry| entry.name == name) {
            Some(entry) => !entry.certain || !matches!(entry.value, Value::Undefined),
            None => self.open,
        }
    }

    /// What `object.name` stands for.
    fn member(&self, name: &str) -> Value<'a> {
        let missing = match self.may_have(name) {
            true => Value::Unknown,
            false => Value::Undefined,
        };
        self.get(name).cloned().unwrap_or(missing)
    }

    pub fn set(&mut self, name: String, value: Value<'a>) {
        self.entries.retain(|entry| entry.name != name);
        self.entries.push(Property {
            name,
            value,
            certain: true,
        });
    }

    fn unknown(&mut self) {
        self.open = true;
        for entry in &mut self.entries {
            entry.certain = false;
        }
    }

    pub fn extend(&mut self, other: Properties<'a>) {
        if other.open {
            self.unknown();
        }
        for entry in other.entries {
            self.entries.retain(|known| known.name != entry.name);
            self.entries.push(entry);
        }
    }
}

/// Follows expressions through the modules of a site.
pub struct Evaluator<'m, 'a> {
    modules: &'m Modules<'a>,
    depth: Cell<usize>,
    steps: Cell<usize>,
}

impl<'m, 'a> Evaluator<'m, 'a> {
    pub fn new(modules: &'m Modules<'a>) -> Self {
        Self {
            modules,
            depth: Cell::new(0),
            steps: Cell::new(0),
        }
    }

    /// Runs `step`, or gives up on values that go on forever.
    pub fn step<T>(&self, otherwise: T, step: impl FnOnce() -> T) -> T {
        if self.depth.get() >= MAX_DEPTH || self.steps.get() >= MAX_STEPS {
            return otherwise;
        }
        self.steps.set(self.steps.get() + 1);
        self.depth.set(self.depth.get() + 1);
        let result = step();
        self.depth.set(self.depth.get() - 1);
        result
    }

    /// What an expression would stand for at the top of the file at `path`.
    pub fn expression(&self, path: &str, source: &str) -> Value<'a> {
        let parsed = Module::parse(self.modules.arena(), "expression.ts", source);
        let (Some(module), [Statement::ExpressionStatement(statement)]) =
            (self.modules.module(path), &parsed.program.body[..])
        else {
            return Value::Unknown;
        };
        self.value(&Node {
            expression: &statement.expression,
            scope: Rc::new(Scope {
                path: path.into(),
                module,
                function: None,
            }),
        })
    }

    /// What the file at `path` exports under a name.
    pub fn export(&self, path: &str, name: &ExportName) -> Option<Value<'a>> {
        let located = self.modules.export(path, name)?;
        let module = self.modules.module(&located.path)?;
        let scope = Rc::new(Scope {
            path: located.path.into(),
            module,
            function: None,
        });
        match located.local {
            Some(local) => self.declared(&local, &scope),
            None => module.program.body.iter().find_map(|statement| {
                let Statement::ExportDefaultDeclaration(export) = statement else {
                    return None;
                };
                match &export.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                        Some(Value::Function(Function {
                            params: &function.params,
                            body: Body::Statements(&function.body.as_ref()?.statements),
                            scope: scope.clone(),
                        }))
                    }
                    declaration => Some(self.value(&Node {
                        expression: declaration.as_expression()?,
                        scope: scope.clone(),
                    })),
                }
            }),
        }
    }

    /// The value of a name declared at the top of a file.
    fn declared(&self, name: &str, scope: &Rc<Scope<'a>>) -> Option<Value<'a>> {
        if let Some(expression) = scope.module.constant(name) {
            return Some(self.value(&Node {
                expression,
                scope: scope.clone(),
            }));
        }
        scope.module.declarations().find_map(|declaration| {
            let Declaration::FunctionDeclaration(function) = declaration else {
                return None;
            };
            let id = function.id.as_ref()?;
            (id.name == name).then_some(())?;
            Some(Value::Function(Function {
                params: &function.params,
                body: Body::Statements(&function.body.as_ref()?.statements),
                scope: scope.clone(),
            }))
        })
    }

    fn name(&self, name: &str, scope: &Rc<Scope<'a>>) -> Value<'a> {
        if let Some(call) = &scope.function {
            let local = call.body.iter().find_map(|statement| match statement {
                Statement::VariableDeclaration(variables) => variables
                    .declarations
                    .iter()
                    .find(|declarator| {
                        let id = declarator.id.get_binding_identifier();
                        id.is_some_and(|id| id.name == name)
                    })
                    .map(|declarator| (variables.kind.is_const(), declarator)),
                _ => None,
            });
            if let Some((constant, declarator)) = local {
                return match &declarator.init {
                    Some(expression) if constant => self.value(&Node {
                        expression,
                        scope: scope.clone(),
                    }),
                    _ => Value::Unknown,
                };
            }
            if let Some((_, value)) = call.params.iter().find(|(param, _)| param == name) {
                return value.clone();
            }
            return self.name(name, &call.outer);
        }
        if let Some(value) = self.declared(name, scope) {
            return value;
        }
        let external = |package: &str, path: Vec<String>| {
            Value::External(External {
                package: package.to_string(),
                path,
            })
        };
        let mut imports = scope.module.imports().into_iter();
        let Some(import) = imports.find(|import| import.local == name) else {
            // `let`, a class: declared, but not a value to follow.
            return match scope.module.bindings().iter().any(|known| known == name) {
                true => Value::Unknown,
                false => external("", vec![name.to_string()]),
            };
        };
        let Some(path) = self.modules.resolve(&scope.path, &import.spec) else {
            return external(
                &import.spec,
                match import.export {
                    ExportName::Namespace => Vec::new(),
                    ExportName::Default => vec!["default".to_string()],
                    ExportName::Named(name) => vec![name],
                },
            );
        };
        // A namespace of the site's own is only useful by its members, which
        // `value` looks up.
        self.export(&path, &import.export).unwrap_or(Value::Unknown)
    }

    /// Follows an expression as far as it goes.
    pub fn value(&self, node: &Node<'a>) -> Value<'a> {
        self.step(Value::Unknown, || {
            let at = |expression| Node {
                expression,
                scope: node.scope.clone(),
            };
            match node.expression.get_inner_expression() {
                Expression::Identifier(id) if id.name == "undefined" => Value::Undefined,
                Expression::Identifier(id) => self.name(&id.name, &node.scope),
                Expression::ArrowFunctionExpression(arrow) => Value::Function(Function {
                    params: &arrow.params,
                    body: match &arrow.body {
                        ArrowFunctionBody::FunctionBody(body) => Body::Statements(&body.statements),
                        body => match body.as_expression() {
                            Some(expression) => Body::Expression(expression),
                            None => return Value::Unknown,
                        },
                    },
                    scope: node.scope.clone(),
                }),
                Expression::FunctionExpression(function) => match &function.body {
                    Some(body) => Value::Function(Function {
                        params: &function.params,
                        body: Body::Statements(&body.statements),
                        scope: node.scope.clone(),
                    }),
                    None => Value::Unknown,
                },
                Expression::StaticMemberExpression(member) => {
                    let name = member.property.name.as_str();
                    if let Some(value) = self.namespace_member(&member.object, name, &node.scope) {
                        return value;
                    }
                    match self.value(&at(&member.object)) {
                        Value::Given => Value::Given,
                        Value::External(mut external) => {
                            external.path.push(name.to_string());
                            Value::External(external)
                        }
                        Value::Node(object) => match self.object(&object) {
                            Some(properties) => properties.member(name),
                            None => Value::Node(at(node.expression.get_inner_expression())),
                        },
                        _ => Value::Node(at(node.expression.get_inner_expression())),
                    }
                }
                Expression::CallExpression(call) => {
                    let args = self.arguments(&call.arguments, &node.scope);
                    match self.value(&at(&call.callee)) {
                        Value::External(external) => Value::Call(external, args),
                        Value::Given => Value::GivenCall,
                        Value::Function(function) => {
                            // What a spread passes along isn't known.
                            let rest = call.arguments.len() - args.len();
                            let args = args.iter().map(|arg| self.value(arg));
                            let rest = std::iter::repeat_n(
                                Value::Unknown,
                                if rest > 0 {
                                    function.params.items.len()
                                } else {
                                    0
                                },
                            );
                            self.apply(&function, args.chain(rest).collect())
                        }
                        _ => Value::Node(at(node.expression.get_inner_expression())),
                    }
                }
                expression => Value::Node(at(expression)),
            }
        })
    }

    /// `name` of `import * as object from './file'`.
    fn namespace_member(
        &self,
        object: &'a Expression<'a>,
        name: &str,
        scope: &Rc<Scope<'a>>,
    ) -> Option<Value<'a>> {
        let Expression::Identifier(object) = object.get_inner_expression() else {
            return None;
        };
        let mut imports = scope.module.imports().into_iter();
        let import = imports.find(|import| {
            object.name == import.local.as_str() && import.export == ExportName::Namespace
        })?;
        let path = self.modules.resolve(&scope.path, &import.spec)?;
        self.export(&path, &ExportName::Named(name.to_string()))
    }

    fn arguments(&self, arguments: &'a [Argument<'a>], scope: &Rc<Scope<'a>>) -> Vec<Node<'a>> {
        arguments
            .iter()
            // Nothing after a spread has a known place.
            .map_while(|argument| argument.as_expression())
            .map(|expression| Node {
                expression,
                scope: scope.clone(),
            })
            .collect()
    }

    /// The receiver, name and arguments of a method call.
    pub fn method(&self, node: &Node<'a>) -> Option<(Node<'a>, &'a str, Vec<Node<'a>>)> {
        let Expression::CallExpression(call) = node.expression.get_inner_expression() else {
            return None;
        };
        let (receiver, name) = self.member_of(&call.callee, node)?;
        Some((receiver, name, self.arguments(&call.arguments, &node.scope)))
    }

    /// The object and name of a member expression.
    pub fn member(&self, node: &Node<'a>) -> Option<(Node<'a>, &'a str)> {
        self.member_of(node.expression, node)
    }

    fn member_of(
        &self,
        expression: &'a Expression<'a>,
        node: &Node<'a>,
    ) -> Option<(Node<'a>, &'a str)> {
        let Expression::StaticMemberExpression(member) = expression.get_inner_expression() else {
            return None;
        };
        let object = Node {
            expression: &member.object,
            scope: node.scope.clone(),
        };
        Some((object, member.property.name.as_str()))
    }

    /// What a function gives back for these arguments. `Unknown` when that
    /// depends on more than them.
    pub fn apply(&self, function: &Function<'a>, args: Vec<Value<'a>>) -> Value<'a> {
        self.step(Value::Unknown, || {
            let mut params = Vec::new();
            let mut args = args.into_iter();
            for param in &function.params.items {
                let default = || {
                    let expression = param.initializer.as_deref()?;
                    Some(self.value(&Node {
                        expression,
                        scope: function.scope.clone(),
                    }))
                };
                let arg = args
                    .next()
                    .filter(|arg| !matches!(arg, Value::Undefined))
                    .or_else(default)
                    .unwrap_or(Value::Undefined);
                self.bind(&param.pattern, arg, &function.scope, &mut params);
            }
            let call = |body| {
                Rc::new(Scope {
                    path: function.scope.path.clone(),
                    module: function.scope.module,
                    function: Some(Call {
                        outer: function.scope.clone(),
                        params,
                        body,
                    }),
                })
            };
            match function.body {
                Body::Expression(expression) => self.value(&Node {
                    expression,
                    scope: call(&[]),
                }),
                Body::Statements(statements) => match statements.split_last() {
                    Some((Statement::ReturnStatement(last), rest))
                        if rest.iter().all(is_plain_statement) =>
                    {
                        match &last.argument {
                            Some(expression) => self.value(&Node {
                                expression,
                                scope: call(statements),
                            }),
                            None => Value::Unknown,
                        }
                    }
                    _ => Value::Unknown,
                },
            }
        })
    }

    fn bind(
        &self,
        pattern: &'a BindingPattern<'a>,
        value: Value<'a>,
        scope: &Rc<Scope<'a>>,
        params: &mut Vec<(String, Value<'a>)>,
    ) {
        match pattern {
            BindingPattern::BindingIdentifier(id) => params.push((id.name.to_string(), value)),
            BindingPattern::AssignmentPattern(assignment) => {
                let value = match value {
                    Value::Undefined => self.value(&Node {
                        expression: &assignment.right,
                        scope: scope.clone(),
                    }),
                    value => value,
                };
                self.bind(&assignment.left, value, scope, params);
            }
            BindingPattern::ObjectPattern(object) => {
                let properties = match &value {
                    Value::Node(node) => self.object(node),
                    _ => None,
                };
                for property in &object.properties {
                    let name = property_name(&property.key, property.computed);
                    let value = match (&value, &properties, name) {
                        // What's given stands for its parts too.
                        (Value::Given, ..) => Value::Given,
                        (_, Some(properties), Some(name)) => properties.member(&name),
                        _ => Value::Unknown,
                    };
                    self.bind(&property.value, value, scope, params);
                }
            }
            BindingPattern::ArrayPattern(_) => {}
        }
    }

    /// The properties of an object literal.
    pub fn object(&self, node: &Node<'a>) -> Option<Properties<'a>> {
        self.object_with(node, &|_| None)
    }

    /// Like [`Evaluator::object`], where `spread` may know more about what's
    /// spread into it.
    pub fn object_with(
        &self,
        node: &Node<'a>,
        spread: &dyn Fn(&Node<'a>) -> Option<Properties<'a>>,
    ) -> Option<Properties<'a>> {
        let Expression::ObjectExpression(object) = node.expression.get_inner_expression() else {
            return None;
        };
        let at = |expression| Node {
            expression,
            scope: node.scope.clone(),
        };
        let mut properties = Properties::default();
        for property in &object.properties {
            match property {
                ObjectPropertyKind::ObjectProperty(property) => {
                    match property_name(&property.key, property.computed) {
                        Some(name) => properties.set(name, self.value(&at(&property.value))),
                        None => properties.unknown(),
                    }
                }
                ObjectPropertyKind::SpreadProperty(spreaded) => {
                    let argument = at(&spreaded.argument);
                    let inner = spread(&argument).or_else(|| match self.value(&argument) {
                        Value::Node(object) => self.object_with(&object, spread),
                        _ => None,
                    });
                    match inner {
                        Some(inner) => properties.extend(inner),
                        None => properties.unknown(),
                    }
                }
            }
        }
        Some(properties)
    }

    /// What a condition chooses between.
    pub fn alternatives(&self, node: &Node<'a>) -> Option<[Value<'a>; 2]> {
        let Expression::ConditionalExpression(condition) = node.expression else {
            return None;
        };
        let at = |expression| {
            self.value(&Node {
                expression,
                scope: node.scope.clone(),
            })
        };
        Some([at(&condition.consequent), at(&condition.alternate)])
    }

    /// The items of an array literal, those spread into it included.
    pub fn items(&self, node: &Node<'a>) -> Option<Vec<Value<'a>>> {
        let Expression::ArrayExpression(array) = node.expression.get_inner_expression() else {
            return None;
        };
        let at = |expression| Node {
            expression,
            scope: node.scope.clone(),
        };
        let mut items = Vec::new();
        for element in &array.elements {
            match element {
                ArrayExpressionElement::SpreadElement(spread) => {
                    match self.value(&at(&spread.argument)) {
                        Value::Node(inner) => items.extend(self.items(&inner)?),
                        _ => return None,
                    }
                }
                element => items.push(self.value(&at(element.as_expression()?))),
            }
        }
        Some(items)
    }

    /// Text or a number made of literals.
    pub fn scalar(&self, value: &Value<'a>) -> Option<JsValue> {
        let Value::Node(node) = value else {
            return None;
        };
        let at = |expression| {
            self.scalar(&self.value(&Node {
                expression,
                scope: node.scope.clone(),
            }))
        };
        self.step(None, || match node.expression {
            Expression::TemplateLiteral(template) => {
                let mut text = String::new();
                for (index, quasi) in template.quasis.iter().enumerate() {
                    text.push_str(quasi.value.cooked?.as_str()?);
                    if let Some(expression) = template.expressions.get(index) {
                        text.push_str(&scalar_text(&at(expression)?)?);
                    }
                }
                Some(JsValue::String(text))
            }
            Expression::BinaryExpression(sum) if sum.operator == BinaryOperator::Addition => {
                match (at(&sum.left)?, at(&sum.right)?) {
                    (JsValue::Number(left), JsValue::Number(right)) => {
                        Some(JsValue::Number(left + right))
                    }
                    (left, right) => {
                        Some(JsValue::String(scalar_text(&left)? + &scalar_text(&right)?))
                    }
                }
            }
            expression => node.scope.module.literal(expression),
        })
    }

    pub fn text(&self, value: &Value<'a>) -> Option<String> {
        match self.scalar(value)? {
            JsValue::String(text) => Some(text),
            _ => None,
        }
    }

    /// The path of `new URL('./posts', import.meta.url)`.
    pub fn file_url(&self, value: &Value<'a>) -> Option<String> {
        let Value::Node(node) = value else {
            return None;
        };
        let Expression::NewExpression(new) = node.expression else {
            return None;
        };
        let callee = new
            .callee
            .get_inner_expression()
            .get_identifier_reference()?;
        let args = self.arguments(&new.arguments, &node.scope);
        let [path, base] = args.as_slice() else {
            return None;
        };
        let base = node
            .scope
            .module
            .text(super::ast::GetSpan::span(base.expression));
        (callee.name == "URL" && base == "import.meta.url").then_some(())?;
        let path = self.text(&self.value(path))?;
        let dir = node.scope.path.rsplit_once('/')?.0;
        Some(join_path(dir, &path))
    }

    /// The source and flags of a regular expression literal.
    pub fn regex(&self, value: &Value<'a>) -> Option<(String, String)> {
        let Value::Node(node) = value else {
            return None;
        };
        let Expression::RegExpLiteral(literal) = node.expression else {
            return None;
        };
        let literal: &RegExpLiteral = literal;
        Some((
            literal.regex.pattern.text.to_string(),
            literal.regex.flags.to_string(),
        ))
    }
}

/// Statements that don't change what a function returns.
fn is_plain_statement(statement: &Statement) -> bool {
    matches!(
        statement,
        Statement::VariableDeclaration(_)
            | Statement::ExpressionStatement(_)
            | Statement::FunctionDeclaration(_)
            | Statement::TSTypeAliasDeclaration(_)
            | Statement::TSInterfaceDeclaration(_)
    )
}

fn scalar_text(value: &JsValue) -> Option<String> {
    match value {
        JsValue::String(text) => Some(text.clone()),
        JsValue::Number(number) => Some(super::number_string(*number)),
        JsValue::Bool(value) => Some(value.to_string()),
        _ => None,
    }
}
