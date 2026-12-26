//! Working out what an expression in a config stands for, without running it:
//! names are followed to their declarations, in the file or in one it imports,
//! and calls of the site's own functions to what those return. Whatever takes
//! more than that, such as a condition or a loop, has no answer.

use super::ast::ast::{
    self, Argument, ArrayExpressionElement, ArrowFunctionBody, AssignmentTarget, BinaryOperator,
    BindingPattern, CallExpression, ChainElement, Declaration, ExportDefaultDeclarationKind,
    Expression, ForStatementLeft, FormalParameters, LogicalOperator, ObjectPropertyKind,
    PropertyKind, RegExpLiteral, Statement, StaticMemberExpression, TSEnumMember, TSEnumMemberName,
    VariableDeclaration,
};
use super::ast::{
    binding_names, property_name, string_value, ExportName, Module, Parameter, Visit,
};
use super::modules::{is_package, join_path, Modules};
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

impl<'a> Scope<'a> {
    /// That of statements in it, where these names have a meaning too.
    fn inside(
        self: &Rc<Self>,
        params: Vec<(String, Value<'a>)>,
        body: &'a [Statement<'a>],
    ) -> Rc<Self> {
        Rc::new(Scope {
            path: self.path.clone(),
            module: self.module,
            function: Some(Call {
                outer: self.clone(),
                params,
                body,
            }),
        })
    }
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
    /// One of the items of a list that isn't written out, or what's under
    /// these names in it.
    Item(Rc<Value<'a>>, Vec<String>),
    Function(Function<'a>),
    /// An object without the properties under these names: what
    /// `const { a, ...rest } = object` leaves in `rest`.
    Rest(Node<'a>, Rc<[String]>),
    /// Data that no single expression spells out, such as an `enum`.
    Data(JsValue),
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

impl<'a> Function<'a> {
    pub fn takes_arguments(&self) -> bool {
        !self.params.items.is_empty()
    }

    pub fn parameters(&self) -> Vec<Parameter> {
        self.scope.module.parameters(self.params)
    }

    pub fn module(&self) -> Module<'a> {
        self.scope.module
    }

    /// Visits everything in its body.
    pub fn walk(&self, visitor: &mut impl Visit<'a>) {
        match self.body {
            Body::Expression(expression) => visitor.visit_expression(expression),
            Body::Statements(statements) => {
                for statement in statements {
                    visitor.visit_statement(statement);
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Body<'a> {
    Expression(&'a Expression<'a>),
    Statements(&'a [Statement<'a>]),
}

impl<'a> Value<'a> {
    pub fn item_of(list: Value<'a>) -> Self {
        Self::Item(Rc::new(list), Vec::new())
    }
}

/// A part of an object literal.
pub enum Part<'a> {
    Property(String, Value<'a>),
    /// What a `get` function gives.
    Getter(String, Value<'a>),
    /// A property whose name isn't written out.
    Computed,
    Spread(Node<'a>),
}

/// An object literal's properties, spreads included. `open` when it may have
/// others, or others may replace the ones before.
#[derive(Clone, Default)]
pub struct Properties<'a> {
    pub entries: Vec<Property<'a>>,
    pub open: bool,
    /// What the caller put in is spread into it, so it has all of that.
    given: bool,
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
        if self.given && !self.entries.iter().any(|entry| entry.name == name) {
            return Value::Given;
        }
        let missing = match self.may_have(name) {
            true => Value::Unknown,
            false => Value::Undefined,
        };
        self.get(name).cloned().unwrap_or(missing)
    }

    pub fn set(&mut self, name: String, value: Value<'a>) {
        self.put(Property {
            name,
            value,
            certain: true,
        });
    }

    /// One that's there already keeps its place, as in JavaScript.
    fn put(&mut self, property: Property<'a>) {
        let mut entries = self.entries.iter_mut();
        match entries.find(|known| known.name == property.name) {
            Some(known) => *known = property,
            None => self.entries.push(property),
        }
    }

    fn unknown(&mut self) {
        self.open = true;
        for entry in &mut self.entries {
            entry.certain = false;
        }
    }

    /// Adds what the caller put in: `{ image, ...context }`. A part of that by
    /// the same name is the same part.
    fn add_given(&mut self) {
        self.open = true;
        self.given = true;
        for entry in &mut self.entries {
            entry.certain &= matches!(entry.value, Value::Given);
        }
    }

    pub fn extend(&mut self, other: Properties<'a>) {
        if other.given {
            self.add_given();
        } else if other.open {
            self.unknown();
        }
        for entry in other.entries {
            self.put(entry);
        }
    }

    /// The same properties, each of which may not be there.
    fn perhaps(mut self) -> Self {
        for entry in &mut self.entries {
            entry.certain = false;
        }
        self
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

    /// What the file at `path` exports under a name.
    pub fn export(&self, path: &str, name: &ExportName) -> Option<Value<'a>> {
        if *name == ExportName::Default {
            if let Some(data) = self.modules.data(path) {
                return Some(Value::Data(data));
            }
        }
        let Some(located) = self.modules.export(path, name) else {
            let external = self.modules.external_export(path, name);
            return external
                .map(|(spec, name)| Value::External(imported(&spec, &name)))
                .or_else(|| self.common_js_export(path, name));
        };
        let module = self.modules.module(&located.path)?;
        let scope = self.top_of(&located.path, module);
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

    /// What `module.exports = …` or `module.exports.name = …` gives.
    fn common_js_export(&self, path: &str, name: &ExportName) -> Option<Value<'a>> {
        let module = self.modules.module(path)?;
        let targets = match name {
            ExportName::Default => vec!["module.exports".to_string()],
            ExportName::Named(name) => {
                vec![format!("module.exports.{name}"), format!("exports.{name}")]
            }
            ExportName::Namespace => return None,
        };
        module.program.body.iter().find_map(|statement| {
            let Statement::ExpressionStatement(statement) = statement else {
                return None;
            };
            let Expression::AssignmentExpression(assigned) = &statement.expression else {
                return None;
            };
            let AssignmentTarget::StaticMemberExpression(target) = &assigned.left else {
                return None;
            };
            let target = module.text(target.span);
            targets.iter().any(|known| known == target).then_some(())?;
            Some(self.value(&Node {
                expression: &assigned.right,
                scope: self.top_of(path, module),
            }))
        })
    }

    fn top_of(&self, path: &str, module: Module<'a>) -> Rc<Scope<'a>> {
        Rc::new(Scope {
            path: path.into(),
            module,
            function: None,
        })
    }

    /// What the variables at the top of a file are set to.
    pub fn variables(&self, path: &str) -> Vec<Value<'a>> {
        let Some(module) = self.modules.module(path) else {
            return Vec::new();
        };
        let scope = self.top_of(path, module);
        let variables = module
            .declarations()
            .filter_map(|declaration| match declaration {
                Declaration::VariableDeclaration(variables) => Some(&variables.declarations),
                _ => None,
            });
        variables
            .flatten()
            .filter_map(|declarator| declarator.init.as_ref())
            .map(|expression| {
                self.value(&Node {
                    expression,
                    scope: scope.clone(),
                })
            })
            .collect()
    }

    /// The names that a file declares at its top, with their values.
    pub fn declarations(&self, path: &str) -> Vec<(String, Value<'a>)> {
        let Some(module) = self.modules.module(path) else {
            return Vec::new();
        };
        let scope = self.top_of(path, module);
        let names = module.bindings().into_iter();
        names
            .filter_map(|name| Some((name.clone(), self.declared(&name, &scope)?)))
            .collect()
    }

    /// An expression as it's written.
    pub fn written(&self, node: &Node<'a>) -> &'a str {
        let span = super::ast::GetSpan::span(node.expression);
        node.scope.module.text(span)
    }

    /// The value of a name declared at the top of a file.
    fn declared(&self, name: &str, scope: &Rc<Scope<'a>>) -> Option<Value<'a>> {
        if let Some(expression) = scope.module.constant(name) {
            return Some(self.value(&Node {
                expression,
                scope: scope.clone(),
            }));
        }
        scope
            .module
            .declarations()
            .find_map(|declaration| match declaration {
                Declaration::FunctionDeclaration(function) => {
                    self.named_function(name, function, scope)
                }
                Declaration::VariableDeclaration(variables) => {
                    self.variable(name, variables, scope)
                }
                Declaration::TSEnumDeclaration(declared) if declared.id.name == name => {
                    let members = self.enum_members(&declared.body.members, scope);
                    Some(members.map_or(Value::Unknown, Value::Data))
                }
                _ => None,
            })
    }

    /// The names and values of an `enum`, which counts on from the last number
    /// where a member has no value of its own.
    fn enum_members(
        &self,
        members: &'a [TSEnumMember<'a>],
        scope: &Rc<Scope<'a>>,
    ) -> Option<JsValue> {
        let mut entries = Vec::new();
        let mut next = Some(0.0);
        for member in members {
            let name = match &member.id {
                TSEnumMemberName::Identifier(id) => id.name.to_string(),
                TSEnumMemberName::String(name) | TSEnumMemberName::ComputedString(name) => {
                    string_value(name)
                }
                TSEnumMemberName::ComputedTemplateString(_) => return None,
            };
            let value = match &member.initializer {
                Some(expression) => self.scalar(&self.value(&Node {
                    expression,
                    scope: scope.clone(),
                }))?,
                None => JsValue::Number(next?),
            };
            next = match value {
                JsValue::Number(number) => Some(number + 1.0),
                _ => None,
            };
            JsValue::set(&mut entries, name, value);
        }
        Some(JsValue::Object(entries))
    }

    /// The function, if it's the one of this name.
    fn named_function(
        &self,
        name: &str,
        function: &'a ast::Function<'a>,
        scope: &Rc<Scope<'a>>,
    ) -> Option<Value<'a>> {
        (function.id.as_ref()?.name == name).then_some(())?;
        Some(Value::Function(Function {
            params: &function.params,
            body: Body::Statements(&function.body.as_ref()?.statements),
            scope: scope.clone(),
        }))
    }

    /// The value of a name if these variables declare it.
    fn variable(
        &self,
        name: &str,
        variables: &'a VariableDeclaration<'a>,
        scope: &Rc<Scope<'a>>,
    ) -> Option<Value<'a>> {
        let declarator = variables.declarations.iter().find(|declarator| {
            let mut names = Vec::new();
            binding_names(&declarator.id, &mut names);
            names.iter().any(|known| known == name)
        })?;
        let expression = declarator.init.as_ref();
        let Some(expression) = expression.filter(|_| variables.kind.is_const()) else {
            return Some(Value::Unknown);
        };
        let value = self.value(&Node {
            expression,
            scope: scope.clone(),
        });
        let mut names = Vec::new();
        self.bind(&declarator.id, value, scope, &mut names);
        let found = names.into_iter().find(|(known, _)| known == name);
        Some(found.map_or(Value::Unknown, |(_, value)| value))
    }

    fn name(&self, name: &str, scope: &Rc<Scope<'a>>) -> Value<'a> {
        if let Some(call) = &scope.function {
            let local = call.body.iter().find_map(|statement| match statement {
                Statement::VariableDeclaration(variables) => self.variable(name, variables, scope),
                Statement::FunctionDeclaration(function) => {
                    self.named_function(name, function, scope)
                }
                _ => None,
            });
            if let Some(local) = local {
                return local;
            }
            if let Some((_, value)) = call.params.iter().find(|(param, _)| param == name) {
                return value.clone();
            }
            return self.name(name, &call.outer);
        }
        if let Some(value) = self.declared(name, scope) {
            return value;
        }
        let mut imports = scope.module.imports().into_iter();
        let Some(import) = imports.find(|import| import.local == name) else {
            // `let`, a class: declared, but not a value to follow.
            return match scope.module.bindings().iter().any(|known| known == name) {
                true => Value::Unknown,
                false => Value::External(External {
                    package: String::new(),
                    path: vec![name.to_string()],
                }),
            };
        };
        let Some(path) = self.modules.resolve(&scope.path, &import.spec) else {
            return Value::External(imported(&import.spec, &import.export));
        };
        // A namespace of the site's own is only useful by its members, which
        // `value` looks up.
        self.export(&path, &import.export)
            .unwrap_or_else(|| match is_package(&path) {
                true => Value::External(imported(&import.spec, &import.export)),
                false => Value::Unknown,
            })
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
                Expression::AwaitExpression(awaited) => self.value(&at(&awaited.argument)),
                Expression::StaticMemberExpression(member) => self.member_value(member, node),
                Expression::ChainExpression(chain) => match &chain.expression {
                    ChainElement::StaticMemberExpression(member) => self.member_value(member, node),
                    _ => Value::Node(at(node.expression.get_inner_expression())),
                },
                Expression::CallExpression(call) => {
                    let args = self.arguments(&call.arguments, &node.scope);
                    if let Some(required) = self.required(call, &node.scope) {
                        return required;
                    }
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
                            match self.apply(&function, args.chain(rest).collect()) {
                                Value::Unknown => {
                                    Value::Node(at(node.expression.get_inner_expression()))
                                }
                                value => value,
                            }
                        }
                        _ => Value::Node(at(node.expression.get_inner_expression())),
                    }
                }
                Expression::ConditionalExpression(condition) => {
                    match self.truth(&self.value(&at(&condition.test))) {
                        Some(true) => self.value(&at(&condition.consequent)),
                        Some(false) => self.value(&at(&condition.alternate)),
                        None => Value::Node(at(node.expression.get_inner_expression())),
                    }
                }
                Expression::LogicalExpression(logical) => {
                    let left = self.value(&at(&logical.left));
                    let goes_on = match logical.operator {
                        LogicalOperator::And => self.truth(&left),
                        LogicalOperator::Or => self.truth(&left).map(|holds| !holds),
                        LogicalOperator::Coalesce => match &left {
                            Value::Undefined => Some(true),
                            left => self.scalar(left).map(|left| left == JsValue::Null),
                        },
                    };
                    match goes_on {
                        Some(true) => self.value(&at(&logical.right)),
                        Some(false) => left,
                        None => Value::Node(at(node.expression.get_inner_expression())),
                    }
                }
                expression => Value::Node(at(expression)),
            }
        })
    }

    /// Whether a condition holds, as far as that's written out.
    fn truth(&self, value: &Value<'a>) -> Option<bool> {
        Some(match value {
            Value::Undefined => false,
            value => match self.scalar(value)? {
                JsValue::Undefined | JsValue::Null => false,
                JsValue::Bool(value) => value,
                JsValue::Number(number) => number != 0.0 && !number.is_nan(),
                JsValue::String(text) => !text.is_empty(),
                JsValue::Array(_) | JsValue::Object(_) => true,
            },
        })
    }

    /// What `require('./file')` gives.
    fn required(&self, call: &CallExpression<'a>, scope: &Scope<'a>) -> Option<Value<'a>> {
        let Expression::Identifier(callee) = &call.callee else {
            return None;
        };
        let Some(Argument::StringLiteral(spec)) = call.arguments.first() else {
            return None;
        };
        let path = (callee.name == "require")
            .then(|| self.modules.resolve(&scope.path, &string_value(spec)))??;
        self.common_js_export(&path, &ExportName::Default)
    }

    /// The function that the node calls with [`Value::Given`] first.
    pub fn called_with_given(&self, node: &Node<'a>) -> Option<Function<'a>> {
        let Expression::CallExpression(call) = node.expression.get_inner_expression() else {
            return None;
        };
        let at = |expression| Node {
            expression,
            scope: node.scope.clone(),
        };
        let given = call.arguments.first()?.as_expression()?;
        match (self.value(&at(given)), self.value(&at(&call.callee))) {
            (Value::Given, Value::Function(function)) => Some(function),
            _ => None,
        }
    }

    fn member_value(&self, member: &'a StaticMemberExpression<'a>, node: &Node<'a>) -> Value<'a> {
        let whole = || {
            Value::Node(Node {
                expression: node.expression.get_inner_expression(),
                scope: node.scope.clone(),
            })
        };
        let name = member.property.name.as_str();
        if let Some(value) = self.namespace_member(&member.object, name, &node.scope) {
            return value;
        }
        let object = self.value(&Node {
            expression: &member.object,
            scope: node.scope.clone(),
        });
        match object {
            Value::Given => Value::Given,
            Value::Item(list, mut path) => {
                path.push(name.to_string());
                Value::Item(list, path)
            }
            Value::External(mut external) => {
                external.path.push(name.to_string());
                Value::External(external)
            }
            object => match self.properties(&object) {
                Some(properties) => properties.member(name),
                None => whole(),
            },
        }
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
            let scope = self.enter(function, args);
            let returned = match function.body {
                Body::Expression(expression) => Some(expression),
                Body::Statements(statements) => match statements.split_last() {
                    Some((Statement::ReturnStatement(last), rest))
                        if rest.iter().all(never_returns) =>
                    {
                        last.argument.as_ref()
                    }
                    _ => None,
                },
            };
            returned.map_or(Value::Unknown, |expression| {
                self.value(&Node { expression, scope })
            })
        })
    }

    /// The scope of a function's body when it's called with these arguments.
    fn enter(&self, function: &Function<'a>, args: Vec<Value<'a>>) -> Rc<Scope<'a>> {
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
        if let Some(rest) = &function.params.rest {
            let argument = &rest.rest.argument;
            self.bind(argument, Value::Unknown, &function.scope, &mut params);
        }
        let body = match function.body {
            Body::Expression(_) => &[],
            Body::Statements(statements) => statements,
        };
        function.scope.inside(params, body)
    }

    /// The expressions that a function called with these arguments evaluates
    /// by themselves, such as `list.push(item)`, those in its loops and
    /// conditions included.
    pub fn effects(&self, function: &Function<'a>, args: Vec<Value<'a>>) -> Vec<Node<'a>> {
        let mut found = Vec::new();
        let scope = self.enter(function, args);
        match function.body {
            Body::Expression(expression) => found.push(Node { expression, scope }),
            Body::Statements(statements) => {
                for statement in statements {
                    self.effects_of(statement, &scope, &mut found);
                }
            }
        }
        found
    }

    fn effects_of(
        &self,
        statement: &'a Statement<'a>,
        scope: &Rc<Scope<'a>>,
        found: &mut Vec<Node<'a>>,
    ) {
        self.step((), || match statement {
            Statement::ExpressionStatement(statement) => found.push(Node {
                expression: &statement.expression,
                scope: scope.clone(),
            }),
            Statement::BlockStatement(block) => {
                let scope = scope.inside(Vec::new(), &block.body);
                for statement in &block.body {
                    self.effects_of(statement, &scope, found);
                }
            }
            Statement::IfStatement(condition) => {
                self.effects_of(&condition.consequent, scope, found);
                if let Some(otherwise) = &condition.alternate {
                    self.effects_of(otherwise, scope, found);
                }
            }
            Statement::ForOfStatement(each) => {
                let mut names = Vec::new();
                if let ForStatementLeft::VariableDeclaration(variables) = &each.left {
                    let list = self.value(&Node {
                        expression: &each.right,
                        scope: scope.clone(),
                    });
                    for declarator in &variables.declarations {
                        let item = Value::item_of(list.clone());
                        self.bind(&declarator.id, item, scope, &mut names);
                    }
                }
                self.effects_of(&each.body, &scope.inside(names, &[]), found);
            }
            _ => {}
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
                let properties = self.properties(&value);
                for property in &object.properties {
                    let name = property_name(&property.key, property.computed);
                    let value = match (&value, &properties, name) {
                        // What's given stands for its parts too.
                        (Value::Given, ..) => Value::Given,
                        (Value::Item(list, path), _, Some(name)) => {
                            let path = path.iter().cloned().chain([name]);
                            Value::Item(list.clone(), path.collect())
                        }
                        (_, Some(properties), Some(name)) => properties.member(&name),
                        _ => Value::Unknown,
                    };
                    self.bind(&property.value, value, scope, params);
                }
                if let Some(rest) = &object.rest {
                    let names = object.properties.iter();
                    let names =
                        names.map(|property| property_name(&property.key, property.computed));
                    let value = rest_of(value, names.collect());
                    self.bind(&rest.argument, value, scope, params);
                }
            }
            BindingPattern::ArrayPattern(array) => {
                let items = match &value {
                    Value::Node(node) => self.items(node),
                    _ => None,
                };
                for (index, element) in array.elements.iter().enumerate() {
                    let item = match &items {
                        Some(items) => items.get(index).cloned().unwrap_or(Value::Undefined),
                        None => Value::item_of(value.clone()),
                    };
                    if let Some(element) = element {
                        self.bind(element, item, scope, params);
                    }
                }
                if let Some(rest) = &array.rest {
                    let rest_of = match items {
                        Some(_) => Value::Unknown,
                        None => Value::item_of(value),
                    };
                    self.bind(&rest.argument, rest_of, scope, params);
                }
            }
        }
    }

    /// The properties of a value, if it's an object that can be read.
    pub fn properties(&self, value: &Value<'a>) -> Option<Properties<'a>> {
        match value {
            Value::Node(node) => self.object(node),
            Value::Rest(node, names) => {
                let mut properties = self.object(node)?;
                properties
                    .entries
                    .retain(|entry| !names.contains(&entry.name));
                Some(properties)
            }
            Value::Data(JsValue::Object(entries)) => {
                let mut properties = Properties::default();
                for (name, value) in entries {
                    properties.set(name.clone(), Value::Data(value.clone()));
                }
                Some(properties)
            }
            _ => None,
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
        let mut properties = Properties::default();
        for part in self.parts(node)? {
            match part {
                Part::Property(name, value) | Part::Getter(name, value) => {
                    properties.set(name, value)
                }
                Part::Computed => properties.unknown(),
                Part::Spread(argument) => {
                    let inner = spread(&argument).or_else(|| self.spread_in(&argument, spread));
                    match inner {
                        Some(inner) => properties.extend(inner),
                        None if matches!(self.value(&argument), Value::Given) => {
                            properties.add_given()
                        }
                        None => properties.unknown(),
                    }
                }
            }
        }
        Some(properties)
    }

    /// What `...argument` adds to an object. Of what depends on a condition,
    /// only the names are known.
    fn spread_in(
        &self,
        argument: &Node<'a>,
        spread: &dyn Fn(&Node<'a>) -> Option<Properties<'a>>,
    ) -> Option<Properties<'a>> {
        match self.value(argument) {
            Value::Node(node) => match self.choices(&node) {
                Some(choices) => {
                    let mut found = Properties::default();
                    for choice in choices {
                        let inner = match &choice {
                            Value::Node(object) => self.object_with(object, spread),
                            choice => self.properties(choice),
                        };
                        found.extend(inner?.perhaps());
                    }
                    Some(found)
                }
                None => self.object_with(&node, spread),
            },
            Value::Undefined => Some(Properties::default()),
            value => self.properties(&value),
        }
    }

    /// The objects that spreading a condition can add. Spreading `false` or
    /// `undefined` adds nothing.
    pub fn choices(&self, node: &Node<'a>) -> Option<Vec<Value<'a>>> {
        if let Expression::LogicalExpression(logical) = node.expression {
            if logical.operator == LogicalOperator::And {
                return Some(vec![self.value(&Node {
                    expression: &logical.right,
                    scope: node.scope.clone(),
                })]);
            }
        }
        let choices = self.alternatives(node)?.into_iter();
        Some(
            choices
                .filter(|choice| {
                    let nothing = matches!(
                        self.scalar(choice),
                        Some(JsValue::Undefined | JsValue::Null | JsValue::Bool(false))
                    );
                    !nothing && !matches!(choice, Value::Undefined)
                })
                .collect(),
        )
    }

    /// What an object literal is written as.
    pub fn parts(&self, node: &Node<'a>) -> Option<Vec<Part<'a>>> {
        let Expression::ObjectExpression(object) = node.expression.get_inner_expression() else {
            return None;
        };
        let at = |expression| Node {
            expression,
            scope: node.scope.clone(),
        };
        let parts = object.properties.iter().map(|property| match property {
            ObjectPropertyKind::ObjectProperty(property) => {
                let Some(name) = property_name(&property.key, property.computed) else {
                    return Part::Computed;
                };
                match (property.kind, self.value(&at(&property.value))) {
                    (PropertyKind::Get, Value::Function(get)) => {
                        Part::Getter(name, self.apply(&get, Vec::new()))
                    }
                    (_, value) => Part::Property(name, value),
                }
            }
            ObjectPropertyKind::SpreadProperty(spreaded) => Part::Spread(at(&spreaded.argument)),
        });
        Some(parts.collect())
    }

    /// What a condition, `a || b` or `a ?? b` chooses between.
    pub fn alternatives(&self, node: &Node<'a>) -> Option<[Value<'a>; 2]> {
        let (first, second) = match node.expression {
            Expression::ConditionalExpression(condition) => {
                (&condition.consequent, &condition.alternate)
            }
            Expression::LogicalExpression(logical) if logical.operator != LogicalOperator::And => {
                (&logical.left, &logical.right)
            }
            _ => return None,
        };
        Some([first, second].map(|expression| {
            self.value(&Node {
                expression,
                scope: node.scope.clone(),
            })
        }))
    }

    /// What a template or a sum puts together, with the text between them.
    pub fn pieces(&self, node: &Node<'a>) -> Option<Vec<Result<String, Value<'a>>>> {
        let at = |expression| {
            Err(self.value(&Node {
                expression,
                scope: node.scope.clone(),
            }))
        };
        match node.expression {
            Expression::TemplateLiteral(template) => {
                let mut pieces = Vec::new();
                for (index, quasi) in template.quasis.iter().enumerate() {
                    pieces.push(Ok(quasi.value.cooked?.as_str()?.to_string()));
                    pieces.extend(template.expressions.get(index).map(at));
                }
                Some(pieces)
            }
            Expression::BinaryExpression(sum) if sum.operator == BinaryOperator::Addition => {
                Some(vec![at(&sum.left), at(&sum.right)])
            }
            _ => None,
        }
    }

    /// The arguments of a call.
    pub fn given_to(&self, node: &Node<'a>) -> Vec<Node<'a>> {
        match node.expression.get_inner_expression() {
            Expression::CallExpression(call) => self.arguments(&call.arguments, &node.scope),
            _ => Vec::new(),
        }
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
                    items.extend(self.list(&self.value(&at(&spread.argument)))?);
                }
                element => items.push(self.value(&at(element.as_expression()?))),
            }
        }
        Some(items)
    }

    /// The items of a list, also of one made from another with `map`, or from
    /// the names or values of an object.
    pub fn list(&self, value: &Value<'a>) -> Option<Vec<Value<'a>>> {
        self.step(None, || match value {
            Value::Data(JsValue::Array(items)) => {
                Some(items.iter().cloned().map(Value::Data).collect())
            }
            Value::Call(External { package, path }, args) if package.is_empty() => {
                let [object, function] = path.as_slice() else {
                    return None;
                };
                let given = self.value(args.first()?);
                let properties = match (object.as_str(), function.as_str()) {
                    ("Object", "keys" | "values") => self.properties(&given)?,
                    _ => return None,
                };
                let certain = properties.entries.iter().all(|entry| entry.certain);
                (certain && !properties.open).then_some(())?;
                let entries = properties.entries.into_iter();
                Some(match function.as_str() {
                    "keys" => entries
                        .map(|entry| Value::Data(JsValue::String(entry.name)))
                        .collect(),
                    _ => entries.map(|entry| entry.value).collect(),
                })
            }
            Value::Node(node) => self.items(node).or_else(|| {
                let (list, method, args) = self.method(node)?;
                let Value::Function(each) = self.value(args.first()?) else {
                    return None;
                };
                (method == "map").then_some(())?;
                let items = self.list(&self.value(&list))?.into_iter();
                Some(items.map(|item| self.apply(&each, vec![item])).collect())
            }),
            _ => None,
        })
    }

    /// The value as data, if all of it can be read. An object leaves out what's
    /// `undefined`.
    pub fn data(&self, value: &Value<'a>) -> Option<JsValue> {
        self.step(None, || {
            if let Some(scalar) = self.scalar(value) {
                return Some(scalar);
            }
            if let Some(items) = self.list(value) {
                let items = items.iter().map(|item| self.data(item));
                return Some(JsValue::Array(items.collect::<Option<_>>()?));
            }
            if matches!(value, Value::Undefined) {
                return Some(JsValue::Undefined);
            }
            let properties = self.properties(value).filter(|object| !object.open)?;
            let mut entries = Vec::new();
            for entry in properties.entries {
                entry.certain.then_some(())?;
                JsValue::set(&mut entries, entry.name, self.data(&entry.value)?);
            }
            Some(JsValue::Object(entries))
        })
    }

    /// Text or a number made of literals.
    pub fn scalar(&self, value: &Value<'a>) -> Option<JsValue> {
        let node = match value {
            Value::Node(node) => node,
            Value::Data(data) => {
                let nested = matches!(data, JsValue::Array(_) | JsValue::Object(_));
                return (!nested).then(|| data.clone());
            }
            _ => return None,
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

    /// The path of `new URL('./posts', import.meta.url)`, or of the file's own
    /// folder, which is `import.meta.dirname`.
    pub fn file_url(&self, value: &Value<'a>) -> Option<String> {
        let Value::Node(node) = value else {
            return None;
        };
        let span = super::ast::GetSpan::span(node.expression);
        if node.scope.module.text(span) == "import.meta.dirname" {
            return Some(node.scope.path.rsplit_once('/')?.0.to_string());
        }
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

    /// The source and flags of a regular expression, as a literal or as
    /// `new RegExp('source', 'flags')`.
    pub fn regex(&self, value: &Value<'a>) -> Option<(String, String)> {
        let Value::Node(node) = value else {
            return None;
        };
        if let Expression::NewExpression(new) = node.expression {
            let callee = new.callee.get_inner_expression();
            (callee.get_identifier_reference()?.name == "RegExp").then_some(())?;
            let mut args = self.arguments(&new.arguments, &node.scope).into_iter();
            let source = self.text(&self.value(&args.next()?))?;
            let flags = match args.next() {
                Some(flags) => self.text(&self.value(&flags))?,
                None => String::new(),
            };
            return Some((source, flags));
        }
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

/// What an import of something from a package stands for.
fn imported(package: &str, name: &ExportName) -> External {
    External {
        package: package.to_string(),
        path: match name {
            ExportName::Namespace => Vec::new(),
            ExportName::Default => vec!["default".to_string()],
            ExportName::Named(name) => vec![name.clone()],
        },
    }
}

/// What's left of a value when these names are taken out of it. One that isn't
/// known can be any of them.
fn rest_of<'a>(value: Value<'a>, names: Option<Vec<String>>) -> Value<'a> {
    match (value, names) {
        (value @ (Value::Given | Value::Item(..)), _) => value,
        (Value::Node(node), Some(names)) => Value::Rest(node, names.into()),
        (Value::Rest(node, taken), Some(names)) => {
            Value::Rest(node, taken.iter().cloned().chain(names).collect())
        }
        _ => Value::Unknown,
    }
}

/// Whether a function certainly goes on after a statement.
fn never_returns(statement: &Statement) -> bool {
    match statement {
        Statement::VariableDeclaration(_)
        | Statement::ExpressionStatement(_)
        | Statement::FunctionDeclaration(_)
        | Statement::EmptyStatement(_)
        | Statement::TSTypeAliasDeclaration(_)
        | Statement::TSInterfaceDeclaration(_) => true,
        Statement::BlockStatement(block) => block.body.iter().all(never_returns),
        Statement::IfStatement(condition) => {
            never_returns(&condition.consequent)
                && condition.alternate.as_ref().is_none_or(never_returns)
        }
        Statement::ForOfStatement(each) => never_returns(&each.body),
        _ => false,
    }
}

fn scalar_text(value: &JsValue) -> Option<String> {
    match value {
        JsValue::String(text) => Some(text.clone()),
        JsValue::Number(number) => Some(super::number_string(*number)),
        JsValue::Bool(value) => Some(value.to_string()),
        _ => None,
    }
}
