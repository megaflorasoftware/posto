//! What props an Astro component declares: its `Props` type, followed through
//! aliases, interfaces and imports, and the defaults it destructures them with.
//!
//! This reads types, it doesn't check them. A type that can't be found or
//! worked out is [`PropType::Unknown`], and reported when it had a name.

use crate::js::ast::ast::{
    BindingPattern, Declaration, ExportDefaultDeclarationKind, Expression, LogicalExpression,
    LogicalOperator, Statement, StaticMemberExpression, TSImportType, TSImportTypeQualifier,
    TSInterfaceDeclaration, TSLiteral, TSSignature, TSType, TSTypeAliasDeclaration, TSTypeName,
    TSTypeOperatorOperator, TSTypeParameterDeclaration, TSTypeParameterInstantiation,
    TSTypeQueryExprName, VariableDeclarator,
};
use crate::js::ast::{property_name, string_value, walk, ExportName, GetSpan, Module, Span, Visit};
use crate::js::modules::Modules;
use crate::js::JsValue;
use std::cell::{Cell, RefCell};

/// The most types looked at for one component. Real ones take a few hundred;
/// this stops types that multiply themselves.
const MAX_STEPS: usize = 20_000;
/// How deep types may nest, aliases included.
const MAX_DEPTH: usize = 64;

/// A TypeScript type, as far as it decides how a value is edited.
#[derive(Clone, Debug, PartialEq)]
pub enum PropType {
    String,
    Number,
    Boolean,
    /// `null`, `undefined` and `void`.
    Nullish,
    Literal(JsValue),
    /// Several types, none of them a union, or none at all: `never`.
    Union(Vec<PropType>),
    Array(Box<PropType>),
    Object(Vec<PropDef>),
    /// Types that aren't all known objects.
    Intersection(Vec<PropType>),
    Content(ContentType),
    /// A type no form control edits and text doesn't fit: functions, dates,
    /// tuples.
    Other,
    /// Any value, or a type that couldn't be worked out.
    Unknown,
}

/// The utility types of `astro:content`.
#[derive(Clone, Debug, PartialEq)]
pub enum ContentType {
    CollectionKey,
    SchemaContext,
    /// `CollectionEntry<'posts'>['data']['title']`: the collection, and the
    /// properties read from its entry.
    Entry {
        collection: String,
        path: Vec<String>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct PropDef {
    pub name: String,
    pub optional: bool,
    pub kind: PropType,
    /// The type as written, with the aliases in it filled in.
    pub text: String,
}

/// What a component does with a prop that isn't passed.
#[derive(Clone, Debug, PartialEq)]
pub enum PropDefault {
    /// It sees `undefined`.
    None,
    Value(JsValue),
    /// The script doesn't say, or computes it.
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ComponentProps {
    /// The component has a `Props` type.
    pub declared: bool,
    /// The script has syntax errors, so types may be missing.
    pub invalid: bool,
    pub props: Vec<PropDef>,
    /// Collection data all of whose fields are props.
    pub data: Vec<ContentType>,
    /// Part of `Props` isn't an object type that could be read, so there may
    /// be more props.
    pub partial: bool,
    /// Names of types that weren't found, in the order they're used.
    pub unresolved: Vec<String>,
}

impl PropType {
    /// Whether a string is a sensible value, for a prop without a control.
    pub fn accepts_text(&self) -> bool {
        match self {
            PropType::String | PropType::Unknown => true,
            PropType::Literal(value) => matches!(value, JsValue::String(_)),
            PropType::Union(members) => members.iter().any(PropType::accepts_text),
            _ => false,
        }
    }

    fn union(types: impl IntoIterator<Item = PropType>) -> PropType {
        let mut members = Vec::new();
        for kind in types {
            let nested = match kind {
                PropType::Union(nested) => nested,
                kind => vec![kind],
            };
            for kind in nested {
                if !members.contains(&kind) {
                    members.push(kind);
                }
            }
        }
        match members.len() {
            1 => members.remove(0),
            _ => PropType::Union(members),
        }
    }

    /// All of `types` at once. The first of two members with one name wins.
    fn intersection(types: impl IntoIterator<Item = PropType>) -> PropType {
        let mut own: Option<Vec<PropDef>> = None;
        let mut others = Vec::new();
        for kind in types {
            let parts = match kind {
                PropType::Intersection(parts) => parts,
                kind => vec![kind],
            };
            for part in parts {
                match part {
                    PropType::Object(members) => {
                        let own = own.get_or_insert_default();
                        for member in members {
                            if !own.iter().any(|known| known.name == member.name) {
                                own.push(member);
                            }
                        }
                    }
                    part => others.push(part),
                }
            }
        }
        // `string & {}` is a string.
        let own = own.filter(|members| !members.is_empty() || others.is_empty());
        let mut parts: Vec<PropType> = own.map(PropType::Object).into_iter().collect();
        parts.append(&mut others);
        match parts.len() {
            1 => parts.remove(0),
            _ => PropType::Intersection(parts),
        }
    }

    /// The type a value has, `as const` or not.
    fn of_value(value: &JsValue, constant: bool) -> PropType {
        let nested = |value| PropType::of_value(value, constant);
        match value {
            JsValue::Undefined | JsValue::Null => PropType::Nullish,
            JsValue::Array(items) => {
                PropType::Array(Box::new(PropType::union(items.iter().map(nested))))
            }
            JsValue::Object(entries) => PropType::Object(
                entries
                    .iter()
                    .map(|(name, value)| PropDef {
                        name: name.clone(),
                        optional: false,
                        kind: nested(value),
                        text: value.stringify().unwrap_or_default(),
                    })
                    .collect(),
            ),
            value if constant => PropType::Literal(value.clone()),
            JsValue::Bool(_) => PropType::Boolean,
            JsValue::Number(_) => PropType::Number,
            JsValue::String(_) => PropType::String,
        }
    }

    /// `(keyof)`: the names of an object's members.
    fn keys(&self) -> PropType {
        match self {
            PropType::Object(members) => PropType::union(
                members
                    .iter()
                    .map(|member| PropType::Literal(JsValue::String(member.name.clone()))),
            ),
            _ => PropType::Unknown,
        }
    }

    /// `T[index]`.
    fn index(&self, index: &PropType) -> PropType {
        if let PropType::Union(names) = index {
            return PropType::union(names.iter().map(|name| self.index(name)));
        }
        let name = match index {
            PropType::Literal(JsValue::String(name)) => Some(name),
            _ => None,
        };
        match (self, name) {
            (PropType::Content(ContentType::Entry { collection, path }), Some(name)) => {
                let path = path.iter().chain([name]).cloned().collect();
                let collection = collection.clone();
                PropType::Content(ContentType::Entry { collection, path })
            }
            (PropType::Object(members), Some(name)) => members
                .iter()
                .find(|member| member.name == *name)
                .map_or(PropType::Unknown, |member| member.kind.clone()),
            (PropType::Array(item), None) => (**item).clone(),
            _ => PropType::Unknown,
        }
    }

    fn string_literals(&self) -> Option<Vec<String>> {
        let members = match self {
            PropType::Union(members) => members.as_slice(),
            single => std::slice::from_ref(single),
        };
        members
            .iter()
            .map(|member| match member {
                PropType::Literal(JsValue::String(text)) => Some(text.clone()),
                _ => None,
            })
            .collect()
    }
}

/// Globals whose values aren't text. Any other name that isn't declared or
/// imported counts as not found.
const NOT_TEXT: &[&str] = &[
    "BigInt",
    "Date",
    "Error",
    "Function",
    "ImageMetadata",
    "Iterable",
    "Map",
    "Object",
    "Promise",
    "Record",
    "RegExp",
    "Set",
    "URL",
    "WeakMap",
    "WeakSet",
];

/// Utility types whose result isn't worked out.
const COMPUTED: &[&str] = &[
    "Awaited",
    "ConstructorParameters",
    "InstanceType",
    "Parameters",
    "ReturnType",
];

const CONTENT_MODULE: &str = "astro:content";
const CONTENT_TYPES: &[&str] = &["CollectionEntry", "CollectionKey", "SchemaContext"];

#[derive(Clone, Copy)]
struct File<'a> {
    path: &'a str,
    module: Module<'a>,
}

/// Type parameters and what they stand for.
type Scope<'a> = [(&'a str, PropType)];

/// What a type's name refers to.
enum Named<'a> {
    Parameter(PropType),
    Content(&'static str),
    Alias(File<'a>, &'a TSTypeAliasDeclaration<'a>),
    /// All declarations of one interface, which merge.
    Interface(File<'a>, Vec<&'a TSInterfaceDeclaration<'a>>),
    /// Declared, but as something a form can't edit.
    Other,
    Missing,
}

struct Resolver<'a, 'm> {
    modules: &'m Modules<'a>,
    unresolved: RefCell<Vec<String>>,
    steps: Cell<usize>,
    depth: Cell<usize>,
}

fn content_type(name: &str) -> Named<'static> {
    let known = CONTENT_TYPES.iter().find(|known| **known == name);
    known.map_or(Named::Missing, |name| Named::Content(name))
}

fn arguments<'a>(list: Option<&'a TSTypeParameterInstantiation<'a>>) -> &'a [TSType<'a>] {
    list.map_or(&[], |list| list.params.as_slice())
}

/// The names of `A.B.C`.
fn name_parts<'n>(name: &'n TSTypeName<'_>) -> Vec<&'n str> {
    match name {
        TSTypeName::IdentifierReference(id) => vec![id.name.as_str()],
        TSTypeName::QualifiedName(qualified) => {
            let mut parts = name_parts(&qualified.left);
            parts.push(qualified.right.name.as_str());
            parts
        }
        TSTypeName::ThisExpression(_) => vec!["this"],
    }
}

impl<'a> Resolver<'a, '_> {
    fn file(&self, path: &str) -> Option<File<'a>> {
        Some(File {
            path: self.modules.arena().alloc_str(path),
            module: self.modules.module(path)?,
        })
    }

    fn missing(&self, name: &str) {
        let mut unresolved = self.unresolved.borrow_mut();
        if !unresolved.iter().any(|known| known == name) {
            unresolved.push(name.to_string());
        }
    }

    fn declared(&self, file: File<'a>, name: &str) -> Named<'a> {
        let mut interfaces = Vec::new();
        let default_export = file.module.program.body.iter().filter_map(|s| match s {
            Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                ExportDefaultDeclarationKind::TSInterfaceDeclaration(interface) => {
                    Some(&**interface)
                }
                _ => None,
            },
            _ => None,
        });
        interfaces.extend(default_export.filter(|interface| interface.id.name == name));
        for declaration in file.module.declarations() {
            match declaration {
                Declaration::TSTypeAliasDeclaration(alias) if alias.id.name == name => {
                    return Named::Alias(file, alias);
                }
                Declaration::TSInterfaceDeclaration(interface) if interface.id.name == name => {
                    interfaces.push(interface);
                }
                Declaration::TSEnumDeclaration(declaration) if declaration.id.name == name => {
                    return Named::Other;
                }
                Declaration::ClassDeclaration(class)
                    if class.id.as_ref().is_some_and(|id| id.name == name) =>
                {
                    return Named::Other;
                }
                _ => {}
            }
        }
        match interfaces.is_empty() {
            true => Named::Missing,
            false => Named::Interface(file, interfaces),
        }
    }

    fn imported(&self, file: File<'a>, spec: &str, export: &ExportName) -> Named<'a> {
        if spec == CONTENT_MODULE {
            return match export {
                ExportName::Named(name) => content_type(name),
                _ => Named::Missing,
            };
        }
        let Some(located) = self.modules.import(file.path, spec, export) else {
            return Named::Missing;
        };
        match (self.file(&located.path), located.local) {
            (Some(file), Some(name)) => self.declared(file, &name),
            _ => Named::Missing,
        }
    }

    fn lookup(&self, file: File<'a>, parts: &[&str], scope: &Scope<'a>) -> Named<'a> {
        let [first, rest @ ..] = parts else {
            return Named::Missing;
        };
        if let Some((_, kind)) = scope.iter().find(|(name, _)| name == first) {
            return Named::Parameter(kind.clone());
        }
        let imports = file.module.imports();
        let import = imports.iter().find(|import| import.local == *first);
        match (import, rest) {
            (Some(import), []) => self.imported(file, &import.spec, &import.export),
            (Some(import), [name]) if import.export == ExportName::Namespace => {
                self.imported(file, &import.spec, &ExportName::Named(name.to_string()))
            }
            (None, []) => match self.declared(file, first) {
                // Without its import TypeScript complains, but Astro builds.
                Named::Missing => content_type(first),
                declared => declared,
            },
            _ => Named::Missing,
        }
    }

    /// Runs `resolve` unless the type is nested too deep, as a type that
    /// contains itself is.
    fn guarded<T>(&self, fallback: T, resolve: impl FnOnce() -> T) -> T {
        self.steps.set(self.steps.get() + 1);
        if self.steps.get() > MAX_STEPS || self.depth.get() > MAX_DEPTH {
            return fallback;
        }
        self.depth.set(self.depth.get() + 1);
        let result = resolve();
        self.depth.set(self.depth.get() - 1);
        result
    }

    fn resolve(&self, file: File<'a>, kind: &'a TSType<'a>, scope: &Scope<'a>) -> PropType {
        self.guarded(PropType::Other, || self.resolve_type(file, kind, scope))
    }

    fn resolve_type(&self, file: File<'a>, kind: &'a TSType<'a>, scope: &Scope<'a>) -> PropType {
        let nested = |kind| self.resolve(file, kind, scope);
        match kind {
            TSType::TSStringKeyword(_) => PropType::String,
            TSType::TSNumberKeyword(_) => PropType::Number,
            TSType::TSBooleanKeyword(_) => PropType::Boolean,
            TSType::TSNullKeyword(_) | TSType::TSUndefinedKeyword(_) | TSType::TSVoidKeyword(_) => {
                PropType::Nullish
            }
            TSType::TSNeverKeyword(_) => PropType::Union(Vec::new()),
            TSType::TSAnyKeyword(_)
            | TSType::TSUnknownKeyword(_)
            | TSType::TSConditionalType(_)
            | TSType::TSTemplateLiteralType(_) => PropType::Unknown,
            TSType::TSLiteralType(literal) => match &literal.literal {
                TSLiteral::StringLiteral(text) => {
                    PropType::Literal(JsValue::String(string_value(text)))
                }
                TSLiteral::BooleanLiteral(flag) => PropType::Literal(JsValue::Bool(flag.value)),
                TSLiteral::NumericLiteral(number) => {
                    PropType::Literal(JsValue::Number(number.value))
                }
                TSLiteral::TemplateLiteral(template) => match template.quasis.as_slice() {
                    [text] => PropType::Literal(JsValue::String(text.value.raw.to_string())),
                    _ => PropType::Unknown,
                },
                _ => PropType::Other,
            },
            TSType::TSParenthesizedType(inner) => nested(&inner.type_annotation),
            TSType::TSUnionType(union) => PropType::union(union.types.iter().map(nested)),
            TSType::TSIntersectionType(all) => PropType::intersection(all.types.iter().map(nested)),
            TSType::TSArrayType(array) => PropType::Array(Box::new(nested(&array.element_type))),
            TSType::TSTypeOperatorType(operator) => {
                let kind = nested(&operator.type_annotation);
                match operator.operator {
                    TSTypeOperatorOperator::Readonly => kind,
                    TSTypeOperatorOperator::Keyof => kind.keys(),
                    TSTypeOperatorOperator::Unique => PropType::Other,
                }
            }
            TSType::TSIndexedAccessType(access) => {
                nested(&access.object_type).index(&nested(&access.index_type))
            }
            TSType::TSTypeLiteral(literal) => self.members(file, &literal.members, scope),
            TSType::TSTypeQuery(query) => match &query.expr_name {
                TSTypeQueryExprName::IdentifierReference(id) => self.value_type(file, &id.name),
                _ => PropType::Unknown,
            },
            TSType::TSTypeReference(reference) => {
                let parts = name_parts(&reference.type_name);
                let named = self.lookup(file, &parts, scope);
                let arguments = arguments(reference.type_arguments.as_deref());
                self.named(file, &parts.join("."), named, arguments, scope)
            }
            TSType::TSImportType(import) => {
                let (name, named) = self.import_type(file, import);
                self.named(
                    file,
                    name,
                    named,
                    arguments(import.type_arguments.as_deref()),
                    scope,
                )
            }
            _ => PropType::Other,
        }
    }

    /// `import('spec').Name`.
    fn import_type(&self, file: File<'a>, import: &'a TSImportType<'a>) -> (&'a str, Named<'a>) {
        let Some(TSImportTypeQualifier::Identifier(id)) = &import.qualifier else {
            return ("import()", Named::Missing);
        };
        let spec = string_value(&import.source);
        let export = ExportName::Named(id.name.to_string());
        (id.name.as_str(), self.imported(file, &spec, &export))
    }

    /// `typeof name`, for a constant with a literal value.
    fn value_type(&self, file: File<'a>, name: &str) -> PropType {
        let imports = file.module.imports();
        let import = imports.iter().find(|import| import.local == name);
        let found = match import {
            None => Some((file, name.to_string())),
            Some(import) => self
                .modules
                .import(file.path, &import.spec, &import.export)
                .and_then(|located| Some((self.file(&located.path)?, located.local?))),
        };
        let Some((file, name)) = found else {
            self.missing(name);
            return PropType::Unknown;
        };
        let Some(expression) = file.module.constant(&name) else {
            return PropType::Unknown;
        };
        let constant = is_const_assertion(expression);
        let value = file.module.literal(expression);
        value.map_or(PropType::Unknown, |value| {
            PropType::of_value(&value, constant)
        })
    }

    fn named(
        &self,
        file: File<'a>,
        name: &str,
        named: Named<'a>,
        arguments: &'a [TSType<'a>],
        scope: &Scope<'a>,
    ) -> PropType {
        let argument = |index: usize| {
            let argument = arguments.get(index);
            argument.map_or(PropType::Unknown, |kind| self.resolve(file, kind, scope))
        };
        match named {
            Named::Parameter(kind) => kind,
            Named::Other => PropType::Other,
            Named::Content("CollectionKey") => PropType::Content(ContentType::CollectionKey),
            Named::Content("CollectionEntry") => match argument(0) {
                PropType::Literal(JsValue::String(collection)) => {
                    PropType::Content(ContentType::Entry {
                        collection,
                        path: Vec::new(),
                    })
                }
                _ => PropType::Other,
            },
            Named::Content(_) => PropType::Content(ContentType::SchemaContext),
            Named::Alias(target, alias) => {
                let scope = self.scope(
                    file,
                    target,
                    alias.type_parameters.as_deref(),
                    arguments,
                    scope,
                );
                self.resolve(target, &alias.type_annotation, &scope)
            }
            Named::Interface(target, interfaces) => {
                PropType::intersection(interfaces.into_iter().flat_map(|interface| {
                    let parameters = interface.type_parameters.as_deref();
                    let scope = self.scope(file, target, parameters, arguments, scope);
                    let own = self.members(target, &interface.body.body, &scope);
                    let inherited = interface.extends.iter().map(|base| {
                        let parts = name_parts(&base.type_name);
                        let named = self.lookup(target, &parts, &scope);
                        let arguments = self::arguments(base.type_arguments.as_deref());
                        self.guarded(PropType::Other, || {
                            self.named(target, &parts.join("."), named, arguments, &scope)
                        })
                    });
                    let inherited: Vec<_> = inherited.collect();
                    std::iter::once(own).chain(inherited)
                }))
            }
            Named::Missing => self.global(name, argument),
        }
    }

    /// The types every TypeScript file has.
    fn global(&self, name: &str, argument: impl Fn(usize) -> PropType) -> PropType {
        let with_members = |change: &dyn Fn(Vec<PropDef>) -> Vec<PropDef>| match argument(0) {
            PropType::Object(members) => PropType::Object(change(members)),
            PropType::Unknown => PropType::Unknown,
            // Which members of the parts are left isn't worked out.
            _ => PropType::Other,
        };
        let optional = |optional: bool| {
            with_members(&|members| {
                let members = members.into_iter();
                members
                    .map(|member| PropDef { optional, ..member })
                    .collect()
            })
        };
        let picked = |keep: bool| {
            let names = argument(1).string_literals();
            names.map_or(PropType::Other, |names| {
                with_members(&|mut members| {
                    members.retain(|member| names.contains(&member.name) == keep);
                    members
                })
            })
        };
        let filtered = |keep: &dyn Fn(&PropType) -> bool| match argument(0) {
            PropType::Union(members) => PropType::union(members.into_iter().filter(|m| keep(m))),
            kind => kind,
        };
        let members_of = |kind: PropType| match kind {
            PropType::Union(members) => members,
            kind => vec![kind],
        };
        match name {
            "Array" | "ReadonlyArray" => PropType::Array(Box::new(argument(0))),
            "Readonly" => argument(0),
            "Partial" => optional(true),
            "Required" => optional(false),
            "Pick" => picked(true),
            "Omit" => picked(false),
            "NonNullable" => filtered(&|member| *member != PropType::Nullish),
            "Exclude" => {
                let excluded = members_of(argument(1));
                filtered(&|member| !excluded.contains(member))
            }
            "Extract" => {
                let kept = members_of(argument(1));
                filtered(&|member| kept.contains(member))
            }
            name if NOT_TEXT.contains(&name) => PropType::Other,
            name if COMPUTED.contains(&name) => PropType::Unknown,
            name => {
                self.missing(name);
                PropType::Unknown
            }
        }
    }

    fn scope(
        &self,
        file: File<'a>,
        target: File<'a>,
        parameters: Option<&'a TSTypeParameterDeclaration<'a>>,
        arguments: &'a [TSType<'a>],
        scope: &Scope<'a>,
    ) -> Vec<(&'a str, PropType)> {
        let mut inner: Vec<(&'a str, PropType)> = Vec::new();
        for (index, parameter) in parameters
            .into_iter()
            .flat_map(|list| &list.params)
            .enumerate()
        {
            let kind = match (arguments.get(index), &parameter.default) {
                (Some(argument), _) => self.resolve(file, argument, scope),
                (None, Some(default)) => self.resolve(target, default, &inner),
                (None, None) => PropType::Unknown,
            };
            inner.push((parameter.name.name.as_str(), kind));
        }
        inner
    }

    /// The members with a type. Methods are left out: nothing in a document
    /// can be passed for one.
    fn members(
        &self,
        file: File<'a>,
        signatures: &'a [TSSignature<'a>],
        scope: &Scope<'a>,
    ) -> PropType {
        let mut members = Vec::new();
        for signature in signatures {
            match signature {
                TSSignature::TSPropertySignature(property) => {
                    let Some(name) = property_name(&property.key, property.computed) else {
                        continue;
                    };
                    let annotation = property.type_annotation.as_ref();
                    let kind = annotation.map(|annotation| &annotation.type_annotation);
                    members.push(PropDef {
                        name,
                        optional: property.optional,
                        kind: kind
                            .map_or(PropType::Unknown, |kind| self.resolve(file, kind, scope)),
                        text: kind
                            .map_or_else(|| "any".into(), |kind| self.text(file, kind, scope)),
                    });
                }
                TSSignature::TSIndexSignature(_) => return PropType::Other,
                _ => {}
            }
        }
        PropType::Object(members)
    }

    /// The source of a type with the aliases in it filled in, for showing.
    fn text(&self, file: File<'a>, kind: &'a TSType<'a>, scope: &Scope<'a>) -> String {
        let mut filled = Filled {
            resolver: self,
            file,
            scope,
            binds: false,
            parts: Vec::new(),
        };
        filled.visit_ts_type(kind);
        let span = kind.span();
        let mut text = String::new();
        let mut at = span.start;
        for (part, replacement) in filled.parts {
            text.push_str(file.module.text(Span::new(at, part.start)));
            text.push_str(&replacement);
            at = part.end;
        }
        text.push_str(file.module.text(Span::new(at, span.end)));
        // Prettier starts a union on several lines with a bar.
        text.trim_start_matches(['|', ' ', '\n', '\r', '\t'])
            .to_string()
    }
}

fn is_const_assertion(expression: &Expression) -> bool {
    let kind = match expression {
        Expression::TSAsExpression(cast) => &cast.type_annotation,
        Expression::TSSatisfiesExpression(check) => return is_const_assertion(&check.expression),
        Expression::ParenthesizedExpression(inner) => return is_const_assertion(&inner.expression),
        _ => return false,
    };
    let TSType::TSTypeReference(reference) = kind else {
        return false;
    };
    name_parts(&reference.type_name) == ["const"]
}

/// Collects what to write in place of the names in a type.
struct Filled<'a, 'r, 'm> {
    resolver: &'r Resolver<'a, 'm>,
    file: File<'a>,
    scope: &'r Scope<'a>,
    /// The type around this one binds tighter than a union.
    binds: bool,
    parts: Vec<(Span, String)>,
}

impl<'a> Visit<'a> for Filled<'a, '_, '_> {
    fn visit_ts_type(&mut self, kind: &TSType<'a>) {
        let binds = self.binds;
        match kind {
            TSType::TSTypeReference(reference) => {
                let parts = name_parts(&reference.type_name);
                let span = reference.type_name.span();
                let generic = reference.type_arguments.is_some();
                let resolver = self.resolver;
                match resolver.lookup(self.file, &parts, self.scope) {
                    Named::Content(name) => self.parts.push((span, name.to_string())),
                    Named::Alias(file, alias) if !generic && alias.type_parameters.is_none() => {
                        let target = &alias.type_annotation;
                        let text =
                            resolver.guarded(None, || Some(resolver.text(file, target, &[])));
                        let compound = matches!(
                            target,
                            TSType::TSUnionType(_)
                                | TSType::TSIntersectionType(_)
                                | TSType::TSFunctionType(_)
                                | TSType::TSConditionalType(_)
                                | TSType::TSTypeOperatorType(_)
                        );
                        self.parts.extend(text.map(|text| match binds && compound {
                            true => (span, format!("({text})")),
                            false => (span, text),
                        }));
                    }
                    _ => {}
                }
            }
            TSType::TSImportType(import)
                if import.source.value.as_str() == Some(CONTENT_MODULE) =>
            {
                if let Some(qualifier) = &import.qualifier {
                    let before = Span::new(import.span.start, qualifier.span().start);
                    self.parts.push((before, String::new()));
                }
            }
            _ => {}
        }
        self.binds = matches!(
            kind,
            TSType::TSArrayType(_)
                | TSType::TSIndexedAccessType(_)
                | TSType::TSTypeOperatorType(_)
                | TSType::TSIntersectionType(_)
        );
        walk::walk_ts_type(self, kind);
        self.binds = binds;
    }
}

/// The props the `Props` type of an Astro component's source declares.
pub fn component_props<'a>(path: &str, modules: &Modules<'a>) -> ComponentProps {
    let resolver = Resolver {
        modules,
        unresolved: RefCell::default(),
        steps: Cell::new(0),
        depth: Cell::new(0),
    };
    let Some(file) = resolver.file(path) else {
        return ComponentProps::default();
    };
    let module = file.module;
    let mut found = ComponentProps {
        invalid: !module.valid,
        ..ComponentProps::default()
    };
    let named = resolver.lookup(file, &["Props"], &[]);
    let imported = module.imports().iter().any(|i| i.local == "Props");
    if matches!(named, Named::Missing) && !imported {
        return found;
    }
    found.declared = true;
    let kind = resolver.named(file, "Props", named, &[], &[]);
    add_props(&mut found, kind);
    found.unresolved = resolver.unresolved.into_inner();
    found
}

fn add_props(found: &mut ComponentProps, kind: PropType) {
    match kind {
        PropType::Object(props) => {
            for prop in props {
                if !found.props.iter().any(|known| known.name == prop.name) {
                    found.props.push(prop);
                }
            }
        }
        PropType::Intersection(parts) => {
            for part in parts {
                add_props(found, part);
            }
        }
        // One shape or another: a prop is only required when all have it.
        PropType::Union(shapes) => {
            let shapes: Vec<_> = shapes
                .into_iter()
                .filter(|shape| *shape != PropType::Nullish)
                .map(|shape| {
                    let mut one = ComponentProps::default();
                    add_props(&mut one, shape);
                    one
                })
                .collect();
            let mut merged: Vec<PropDef> = Vec::new();
            for prop in shapes.iter().flat_map(|shape| &shape.props) {
                match merged.iter_mut().find(|known| known.name == prop.name) {
                    Some(known) => {
                        known.optional |= prop.optional;
                        if known.kind != prop.kind {
                            let kinds = [known.kind.clone(), prop.kind.clone()];
                            known.kind = PropType::union(kinds);
                            known.text = format!("{} | {}", known.text, prop.text);
                        }
                    }
                    None => merged.push(prop.clone()),
                }
            }
            for prop in &mut merged {
                let in_all = shapes
                    .iter()
                    .all(|shape| shape.props.iter().any(|known| known.name == prop.name));
                prop.optional |= !in_all;
            }
            found.partial |= shapes.iter().any(|one| one.partial || !one.data.is_empty());
            add_props(found, PropType::Object(merged));
        }
        PropType::Content(content) => found.data.push(content),
        _ => found.partial = true,
    }
}

/// Reads the defaults from `const { a = 1 } = Astro.props` and
/// `Astro.props.a ?? 1`.
pub struct PropDefaults<'a> {
    module: Module<'a>,
    /// Constants set to `Astro.props`.
    aliases: Vec<&'a str>,
    found: Vec<(String, PropDefault)>,
}

impl<'a> PropDefaults<'a> {
    pub fn read(module: Module<'a>) -> Self {
        let mut defaults = PropDefaults {
            module,
            aliases: Vec::new(),
            found: Vec::new(),
        };
        for declaration in module.declarations() {
            let Declaration::VariableDeclaration(variables) = declaration else {
                continue;
            };
            for declarator in &variables.declarations {
                let id = declarator.id.get_binding_identifier();
                let init = declarator.init.as_ref();
                if let (Some(id), Some(true)) = (id, init.map(|init| defaults.is_props(init))) {
                    defaults.aliases.push(id.name.as_str());
                }
            }
        }
        defaults.visit_program(module.program);
        defaults
    }

    pub fn get(&self, name: &str) -> PropDefault {
        // A default wins over a use without one.
        let of_name = || self.found.iter().filter(|(found, _)| found == name);
        of_name()
            .find(|(_, default)| *default != PropDefault::None)
            .or_else(|| of_name().next())
            .map_or(PropDefault::Unknown, |(_, default)| default.clone())
    }

    fn is_props(&self, expression: &Expression) -> bool {
        match expression.get_inner_expression() {
            Expression::Identifier(id) => self.aliases.contains(&id.name.as_str()),
            Expression::StaticMemberExpression(member) => {
                member.property.name == "props"
                    && matches!(&member.object, Expression::Identifier(id) if id.name == "Astro")
            }
            _ => false,
        }
    }

    fn value(&self, expression: &Expression<'a>) -> PropDefault {
        let value = self.module.literal(expression);
        value.map_or(PropDefault::Unknown, PropDefault::Value)
    }

    /// The name of `Astro.props.name`.
    fn prop_name<'e>(&self, member: &'e StaticMemberExpression) -> Option<&'e str> {
        self.is_props(&member.object)
            .then_some(member.property.name.as_str())
    }
}

impl<'a> Visit<'a> for PropDefaults<'a> {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        let is_props = declarator
            .init
            .as_ref()
            .is_some_and(|init| self.is_props(init));
        if let (true, BindingPattern::ObjectPattern(pattern)) = (is_props, &declarator.id) {
            for property in &pattern.properties {
                let default = match &property.value {
                    BindingPattern::AssignmentPattern(assigned) => self.value(&assigned.right),
                    _ => PropDefault::None,
                };
                if let Some(name) = property_name(&property.key, property.computed) {
                    self.found.push((name, default));
                }
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_logical_expression(&mut self, expression: &LogicalExpression<'a>) {
        if let Expression::StaticMemberExpression(member) = &expression.left {
            let name = self.prop_name(member).map(str::to_string);
            if let (Some(name), LogicalOperator::Coalesce) = (name, expression.operator) {
                let default = self.value(&expression.right);
                self.found.push((name, default));
            }
        }
        walk::walk_logical_expression(self, expression);
    }
}
