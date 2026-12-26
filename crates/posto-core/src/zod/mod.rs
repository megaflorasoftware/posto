//! Reads a zod schema's source as the JSON schema that zod makes of it, for
//! sites that haven't written one to disk. Nothing is run.
//!
//! The result describes what a file may contain, before defaults and
//! transforms. It goes by the same rules as `zod-to-json-schema` (zod 3) and
//! `z.toJSONSchema()` (zod 4), so it takes the same path into fields as a
//! generated schema. Tests compare it with what Astro generates.
//!
//! What can't be read says so: [`UNKNOWN`] stands for a value of any shape, and
//! [`UNREAD`] is beside a schema whose shape is known, but not all of its
//! fields, rules or defaults. Neither is a guess, and [`walk`] finds them.
//!
//! A framework's own helpers come in through [`Framework`].

mod formats;

use crate::js::eval::{Evaluator, External, Node, Part, Value};
use crate::js::{number_string, JsValue};
use formats::{format, TimeOptions};
use serde_json::{json, Map, Value as Json};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

pub type Schema = Map<String, Json>;

/// Key of a schema that isn't known. It has the `choices` that it may be, if
/// there are any, and the `package` it's from.
pub const UNKNOWN: &str = "x-unknown";
/// Key of a schema that isn't known completely.
pub const UNREAD: &str = "x-unread";
/// Key of a schema that is one it's in. It has what the reader still found of
/// it, before it stopped.
const REPEATS: &str = "x-repeats";
/// What the value of a `.pipe()` becomes, which isn't what a file has.
const OUTPUT: &str = "x-output";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    V3,
    V4,
}

/// What a framework adds to zod.
pub trait Framework<'a> {
    /// The version of zod that a package has; `None` when it has none. An
    /// empty name is a `z` that nothing imports.
    fn version(&self, package: &str) -> Option<Version>;

    /// The schema of a value that's the framework's own, such as a call of
    /// Astro's `reference()`.
    fn schema(&self, evaluator: &Evaluator<'_, 'a>, value: &Value<'a>) -> Option<Schema>;

    /// Applies a method that the framework adds to schemas. `false` when it isn't
    /// one.
    fn method(
        &self,
        _evaluator: &Evaluator<'_, 'a>,
        _schema: &mut Schema,
        _name: &str,
        _args: &[Node<'a>],
    ) -> bool {
        false
    }
}

/// Where [`walk`] is in an entry.
#[derive(Clone, Default)]
pub struct Place {
    /// The names of the fields that lead here. List items add nothing.
    pub path: Vec<String>,
    pub in_list: bool,
    /// The descriptions of this field, those around others first.
    pub descriptions: Vec<String>,
}

/// Visits a schema and all in it that says something about a field.
pub fn walk(schema: &Json, visit: &mut dyn FnMut(&Place, &Schema)) {
    walk_from(schema, Place::default(), visit);
}

fn walk_from(schema: &Json, mut place: Place, visit: &mut dyn FnMut(&Place, &Schema)) {
    let Some(schema) = schema.as_object() else {
        return;
    };
    let description = schema.get("description").and_then(Json::as_str);
    place.descriptions.extend(description.map(str::to_string));
    visit(&place, schema);
    for (name, field) in schema
        .get("properties")
        .and_then(Json::as_object)
        .into_iter()
        .flatten()
    {
        let place = Place {
            path: [place.path.as_slice(), std::slice::from_ref(name)].concat(),
            in_list: place.in_list,
            descriptions: Vec::new(),
        };
        walk_from(field, place, visit);
    }
    if let Some(items) = schema.get("items") {
        let place = Place {
            in_list: true,
            ..place.clone()
        };
        walk_from(items, place, visit);
    }
    let unknown = schema
        .get(UNKNOWN)
        .and_then(|unknown| unknown.get("choices"));
    let several = ["anyOf", "allOf"].map(|key| schema.get(key));
    for part in several.into_iter().chain([unknown]).flatten() {
        for part in part.as_array().into_iter().flatten() {
            walk_from(part, place.clone(), visit);
        }
    }
    for key in [OUTPUT, REPEATS] {
        if let Some(schema) = schema.get(key) {
            walk_from(schema, place.clone(), visit);
        }
    }
}

/// A schema as it's read, and what later methods in a chain go by.
#[derive(Clone)]
struct Read {
    schema: Schema,
    version: Version,
    /// The key can be left out of the file.
    optional: bool,
    /// The same before the last `.optional()`.
    before: Option<bool>,
    /// The value the site gets is another than the file has.
    transforms: bool,
    /// The fields of an object.
    shape: Option<Shape>,
}

#[derive(Clone, Default)]
struct Shape {
    fields: Vec<(String, Read)>,
    /// It may have others.
    open: bool,
    /// What other keys hold, if they're allowed.
    others: Option<Json>,
}

impl Shape {
    fn unknown() -> Self {
        Self {
            open: true,
            ..Self::default()
        }
    }

    /// A field that's there already keeps its place, as in JavaScript.
    fn put(&mut self, name: String, field: Read) {
        match self.fields.iter_mut().find(|(known, _)| *known == name) {
            Some((_, known)) => *known = field,
            None => self.fields.push((name, field)),
        }
    }

    /// Something that isn't known is added, which may replace any field.
    fn unsettle(&mut self) {
        self.open = true;
        for (_, field) in &mut self.fields {
            *field = field.clone().perhaps();
        }
    }

    fn extend(&mut self, other: Shape) {
        if other.open {
            self.unsettle();
        }
        for (name, field) in other.fields {
            self.put(name, field);
        }
    }

    fn get(&self, name: &str) -> Option<&Read> {
        let mut fields = self.fields.iter();
        fields
            .find(|(known, _)| known == name)
            .map(|(_, field)| field)
    }
}

impl Read {
    fn new(version: Version, schema: Json) -> Self {
        let schema = match schema {
            Json::Object(schema) => schema,
            _ => Schema::new(),
        };
        Self {
            schema,
            version,
            optional: false,
            before: None,
            transforms: false,
            shape: None,
        }
    }

    fn transforms(&self) -> bool {
        let shape = self.shape.iter();
        let mut fields = shape.flat_map(|shape| &shape.fields);
        self.transforms || fields.any(|(_, field)| field.transforms())
    }

    /// A schema around this one.
    fn within(&self, schema: Json) -> Self {
        Self {
            transforms: self.transforms(),
            ..Self::new(self.version, schema)
        }
    }

    /// What isn't known isn't required either.
    fn unknown(version: Version, choices: Vec<Json>, package: &str) -> Self {
        let mut unknown = Schema::new();
        if !choices.is_empty() {
            unknown.insert("choices".into(), choices.into());
        }
        if !package.is_empty() {
            unknown.insert("package".into(), package.into());
        }
        Self {
            optional: true,
            ..Self::new(version, json!({ UNKNOWN: unknown }))
        }
    }

    fn is_unknown(&self) -> bool {
        self.schema.contains_key(UNKNOWN)
    }

    /// The field if nothing replaces it, which can't be told.
    fn perhaps(self) -> Self {
        match self.is_unknown() {
            true => self,
            false => Self::unknown(self.version, vec![self.json()], ""),
        }
    }

    fn is(&self, kind: &str) -> bool {
        self.schema.get("type").and_then(Json::as_str) == Some(kind)
    }

    /// `z.date()`, rather than text that has to look like a date.
    fn is_date(&self) -> bool {
        match self.version {
            Version::V3 => {
                let ways = self.schema.get("anyOf").and_then(Json::as_array);
                let mut ways = ways.into_iter().flatten();
                ways.any(|way| {
                    way.get("format")
                        .is_some_and(|format| format == "unix-time")
                })
            }
            Version::V4 => {
                self.schema
                    .get("format")
                    .is_some_and(|format| format == "date-time")
                    && !self.schema.contains_key("pattern")
            }
        }
    }

    fn json(self) -> Json {
        let mut schema = self.schema;
        if let Some(shape) = self.shape {
            let required = shape.fields.iter().filter(|(_, field)| !field.optional);
            let required: Vec<Json> = required.map(|(name, _)| name.as_str().into()).collect();
            let fields = shape.fields.into_iter();
            let properties: Schema = fields.map(|(name, field)| (name, field.json())).collect();
            schema.insert("type".into(), "object".into());
            schema.insert("properties".into(), properties.into());
            if !required.is_empty() {
                schema.insert("required".into(), required.into());
            }
            if let Some(others) = shape.others {
                schema.insert("additionalProperties".into(), others);
            }
            if shape.open {
                schema.insert(UNREAD.into(), true.into());
            }
        }
        schema.into()
    }

    fn set(&mut self, key: &str, value: impl Into<Json>) {
        self.schema.insert(key.into(), value.into());
    }

    fn unread(&mut self) {
        self.set(UNREAD, true);
    }

    fn optional(mut self) -> Self {
        self.before.get_or_insert(self.optional);
        self.optional = true;
        self
    }

    fn nullable(self) -> Self {
        let mut read = self.within(json!({}));
        read.optional = self.optional;
        // Zod 3 has the description on both.
        let description = self.schema.get("description").cloned();
        if let Some(description) = description.filter(|_| self.version == Version::V3) {
            read.set("description", description);
        }
        read.set("anyOf", json!([self.json(), { "type": "null" }]));
        read
    }

    /// One more pattern that text has to match.
    fn pattern(&mut self, pattern: &str) {
        let mut patterns = match self.schema.shift_remove("allOf") {
            Some(Json::Array(patterns)) => patterns,
            _ => Vec::new(),
        };
        let first = self.schema.shift_remove("pattern");
        patterns.extend(first.map(|pattern| json!({ "pattern": pattern })));
        if patterns.is_empty() {
            return self.set("pattern", pattern);
        }
        patterns.push(json!({ "pattern": pattern }));
        self.set("allOf", patterns);
    }

    /// A limit, of which the tightest counts. One that can't be read leaves the
    /// schema incomplete.
    fn limit(&mut self, key: &str, limit: Option<f64>) {
        let Some(limit) = limit else {
            return self.unread();
        };
        // Zod 3 only has the last limit of a number in its schema.
        let last = self.version == Version::V3 && key.ends_with("imum");
        let known = self.schema.get(key).and_then(Json::as_f64);
        let limit = match known.filter(|_| !last) {
            Some(known) if key.to_lowercase().contains("min") => known.max(limit),
            Some(known) => known.min(limit),
            None => limit,
        };
        self.set(key, number(limit));
    }
}

fn number(value: f64) -> Json {
    JsValue::Number(value).to_json().unwrap_or_default()
}

/// A function of zod's: `date` of `coerce`, or `string` by itself.
struct Function<'e> {
    group: Option<&'e str>,
    name: &'e str,
    version: Version,
}

pub struct ZodReader<'e, 'm, 'a> {
    evaluator: &'e Evaluator<'m, 'a>,
    framework: &'e dyn Framework<'a>,
    /// The expressions being read, to notice schemas that contain themselves,
    /// with `None` where a schema is given by a function.
    within: RefCell<Vec<Option<*const ()>>>,
    /// Those that do, and of them those that were read to their end before.
    recursive: RefCell<BTreeSet<*const ()>>,
    written: RefCell<BTreeSet<*const ()>>,
    /// Flags of the regular expressions, by their source. JSON Schema patterns
    /// have none.
    regex_flags: RefCell<BTreeMap<String, String>>,
}

impl<'e, 'm, 'a> ZodReader<'e, 'm, 'a> {
    pub fn new(evaluator: &'e Evaluator<'m, 'a>, framework: &'e dyn Framework<'a>) -> Self {
        Self {
            evaluator,
            framework,
            within: RefCell::default(),
            recursive: RefCell::default(),
            written: RefCell::default(),
            regex_flags: RefCell::default(),
        }
    }

    /// The JSON schema of a value.
    pub fn schema(&self, value: &Value<'a>) -> Json {
        self.written(self.read(value))
    }

    /// The JSON schema of an object with these fields, as `z.object()` is given
    /// them.
    pub fn object(&self, fields: &Value<'a>) -> Json {
        self.written(Read {
            shape: Some(self.shape(fields)),
            ..Read::new(self.usual(), json!({}))
        })
    }

    fn written(&self, read: Read) -> Json {
        let dialect = match read.version {
            Version::V3 => "http://json-schema.org/draft-07/schema#",
            Version::V4 => "https://json-schema.org/draft/2020-12/schema",
        };
        let mut schema = Schema::from_iter([("$schema".to_string(), dialect.into())]);
        if let Json::Object(read) = read.json() {
            schema.extend(read);
        }
        schema.into()
    }

    pub fn regex_flags(self) -> BTreeMap<String, String> {
        self.regex_flags.into_inner()
    }

    /// The version of a `z` that comes from nowhere, for what isn't zod's.
    fn usual(&self) -> Version {
        self.framework.version("").unwrap_or(Version::V4)
    }

    fn unknown(&self) -> Read {
        Read::unknown(self.usual(), Vec::new(), "")
    }

    fn function<'x>(&self, external: &'x External) -> Option<Function<'x>> {
        let version = self.framework.version(&external.package)?;
        let path: Vec<&str> = external.path.iter().map(String::as_str).collect();
        // `import { z }` or a default import, `import * as z`, `import { object }`.
        // Velite's is `s`.
        let path = match path.as_slice() {
            ["z" | "s" | "default", rest @ ..] => rest,
            path if !external.package.is_empty() => path,
            _ => return None,
        };
        let (group, name) = match path {
            [name] => (None, *name),
            [group @ ("coerce" | "iso"), name] => (Some(*group), *name),
            _ => return None,
        };
        // The slice only lives here, but its names are the external's.
        let owned = |name: &str| external.path.iter().find(|part| *part == name);
        Some(Function {
            group: group.and_then(owned).map(String::as_str),
            name: owned(name)?,
            version,
        })
    }

    fn read(&self, value: &Value<'a>) -> Read {
        // Where it's written tells an expression apart from every other.
        let id: Option<*const ()> = match value {
            Value::Node(node) => Some(std::ptr::from_ref(node.expression).cast()),
            Value::Call(_, args) => args
                .first()
                .map(|arg| std::ptr::from_ref(arg.expression).cast()),
            _ => None,
        };
        let Some(id) = id else {
            return self
                .evaluator
                .step(self.unknown(), || self.read_value(value));
        };
        let (times, given) = {
            let within = self.within.borrow();
            let times = within.iter().filter(|known| **known == Some(id)).count();
            let since = within.iter().skip_while(|known| **known != Some(id));
            (times, since.into_iter().any(Option::is_none))
        };
        // A helper may wrap its own result, so once more is fine.
        if times > 1 {
            // It's known, only not how deep the file goes.
            return Read {
                optional: true,
                ..Read::new(self.usual(), json!({ REPEATS: true }))
            };
        }
        self.within.borrow_mut().push(Some(id));
        let read = self
            .evaluator
            .step(self.unknown(), || self.read_value(value));
        self.within.borrow_mut().pop();
        if times > 0 && given {
            self.recursive.borrow_mut().insert(id);
        }
        // Zod 4 refers to such a schema from anywhere, so a form for it ends
        // where it starts anew. Zod 3 writes it out the first time.
        let referred = read.version == Version::V4 || self.written.borrow().contains(&id);
        if times == 0 && self.recursive.borrow().contains(&id) {
            self.written.borrow_mut().insert(id);
        }
        if times > 0 && given && referred {
            return Read {
                optional: read.optional,
                ..Read::new(read.version, json!({ REPEATS: read.json() }))
            };
        }
        read
    }

    /// Reads a schema that a function gives, which can be one it's in.
    fn read_given(&self, value: &Value<'a>) -> Read {
        self.within.borrow_mut().push(None);
        let read = self.read(value);
        self.within.borrow_mut().pop();
        read
    }

    fn read_value(&self, value: &Value<'a>) -> Read {
        if let Some(schema) = self.framework.schema(self.evaluator, value) {
            let mut read = Read::new(self.usual(), schema.into());
            read.transforms = matches!(value, Value::Call(..));
            return read;
        }
        match value {
            Value::Call(callee, args) => match self.function(callee) {
                Some(function) => self.constructor(&function, args),
                None => {
                    let read = Read::unknown(self.usual(), Vec::new(), &callee.package);
                    // `packaged.schema.extend({ … })`
                    match callee.path.as_slice() {
                        [_, .., method] => self.method(read, method, args),
                        _ => read,
                    }
                }
            },
            Value::External(external) => Read::unknown(self.usual(), Vec::new(), &external.package),
            Value::Node(node) => self.expression(node),
            _ => self.unknown(),
        }
    }

    fn expression(&self, node: &Node<'a>) -> Read {
        if let Some(alternatives) = self.evaluator.alternatives(node) {
            let [first, second] = alternatives.map(|value| self.read(&value));
            let same =
                first.optional == second.optional && first.clone().json() == second.clone().json();
            return match same {
                true => first,
                false => Read::unknown(first.version, vec![first.json(), second.json()], ""),
            };
        }
        if let Some((receiver, method, args)) = self.evaluator.method(node) {
            let read = self.read(&self.evaluator.value(&receiver));
            return self.method(read, method, &args);
        }
        let Some((object, name)) = self.evaluator.member(node) else {
            return self.unknown();
        };
        // `post.shape.title`
        if let Some(shape) = self.shape_member(&object) {
            return shape.get(name).cloned().unwrap_or_else(|| self.unknown());
        }
        // `tags.element`
        let read = self.read(&self.evaluator.value(&object));
        match (name, read.schema.get("items")) {
            ("element", Some(items)) => Read::new(read.version, items.clone()),
            _ => match read
                .schema
                .get(UNKNOWN)
                .and_then(|from| from.get("package"))
            {
                Some(Json::String(package)) => Read::unknown(read.version, Vec::new(), package),
                _ => self.unknown(),
            },
        }
    }

    /// The fields of the schema that `node` takes the `.shape` of.
    fn shape_member(&self, node: &Node<'a>) -> Option<Shape> {
        let (schema, name) = self.evaluator.member(node)?;
        (name == "shape").then(|| {
            let read = self.read(&self.evaluator.value(&schema));
            read.shape.unwrap_or_else(Shape::unknown)
        })
    }

    /// Fields written as an object.
    fn shape(&self, fields: &Value<'a>) -> Shape {
        self.evaluator.step(Shape::unknown(), || match fields {
            Value::Node(node) => {
                if let Some(shape) = self.shape_member(node) {
                    return shape;
                }
                let Some(parts) = self.evaluator.parts(node) else {
                    return Shape::unknown();
                };
                let mut shape = Shape::default();
                for part in parts {
                    match part {
                        Part::Property(name, value) => shape.put(name, self.read(&value)),
                        // `get children() { return z.array(category) }`
                        Part::Getter(name, value) => shape.put(name, self.read_given(&value)),
                        Part::Computed => shape.unsettle(),
                        Part::Spread(argument) => {
                            self.spread(&self.evaluator.value(&argument), &mut shape)
                        }
                    }
                }
                shape
            }
            Value::Rest(node, names) => {
                let mut shape = self.shape(&Value::Node(node.clone()));
                shape.fields.retain(|(name, _)| !names.contains(name));
                shape
            }
            _ => Shape::unknown(),
        })
    }

    fn spread(&self, value: &Value<'a>, shape: &mut Shape) {
        let choices = match value {
            Value::Node(node) => self.evaluator.choices(node),
            Value::Undefined => Some(Vec::new()),
            _ => None,
        };
        let Some(choices) = choices else {
            return shape.extend(self.shape(value));
        };
        // Which of them it is can't be told, only which fields that's about.
        for choice in choices {
            let added = self.shape(&choice);
            if added.open {
                shape.unsettle();
            }
            for (name, field) in added.fields {
                shape.put(name, field.perhaps());
            }
        }
    }

    /// A schema made by a function of zod's.
    fn constructor(&self, function: &Function, args: &[Node<'a>]) -> Read {
        let version = function.version;
        let v3 = version == Version::V3;
        let new = |schema: Json| Read::new(version, schema);
        let value = |index: usize| args.get(index).map(|arg| self.evaluator.value(arg));
        let inner = |index: usize| match value(index) {
            Some(value) => self.read(&value),
            None => Read::unknown(version, Vec::new(), ""),
        };
        match (function.group, function.name) {
            (Some("iso"), name @ ("date" | "time" | "datetime" | "duration")) => {
                let mut read = new(json!({ "type": "string" }));
                self.check(&mut read, name, args);
                read
            }
            (Some("iso"), _) => Read::unknown(version, Vec::new(), ""),
            // Zod 3 makes text of a key that isn't there, and `false`.
            (Some(_), name @ ("string" | "boolean")) => Read {
                optional: v3,
                ..new(json!({ "type": name }))
            },
            (_, name @ ("string" | "number" | "boolean" | "null")) => new(json!({ "type": name })),
            (_, "bigint") if v3 => new(json!({ "type": "integer", "format": "int64" })),
            (_, "date") if v3 => new(json!({ "anyOf": [
                { "type": "string", "format": "date-time" },
                { "type": "string", "format": "date" },
                { "type": "integer", "format": "unix-time" },
            ] })),
            (_, "date") => new(json!({ "type": "string", "format": "date-time" })),
            (Some(_), _) => Read::unknown(version, Vec::new(), ""),
            (_, "int" | "int32" | "uint32" | "float32" | "float64") => {
                let mut read = new(json!({ "type": "number" }));
                let (min, max) = match function.name {
                    "int32" => (Some(-2147483648.0), Some(2147483647.0)),
                    "uint32" => (Some(0.0), Some(4294967295.0)),
                    _ => (None, None),
                };
                if function.name.contains("int") {
                    read.set("type", "integer");
                }
                if min.is_some() {
                    read.limit("minimum", min);
                    read.limit("maximum", max);
                }
                read
            }
            (_, "literal") => self.literal(version, value(0)),
            (_, "enum" | "nativeEnum") => self.choices(version, value(0)),
            (_, "object" | "strictObject" | "looseObject") => Read {
                shape: Some(Shape {
                    others: (function.name == "looseObject").then(|| json!({})),
                    ..match value(0) {
                        Some(Value::Function(fields)) => {
                            self.shape(&self.evaluator.apply(&fields, Vec::new()))
                        }
                        Some(fields) => self.shape(&fields),
                        None => Shape::default(),
                    }
                }),
                ..new(json!({}))
            },
            (_, "array") => {
                let mut read = list_of(inner(0));
                if args.len() > 1 {
                    // Checks, in `zod/mini`.
                    read.unread();
                }
                read
            }
            (_, "set") if v3 => list_of(inner(0)),
            (_, "map") if v3 => new(json!({ "type": "array", "items": { "type": "array" } })),
            (_, "tuple") => {
                let items = value(0).and_then(|items| self.evaluator.list(&items));
                let items = items.unwrap_or_default().into_iter();
                let items: Vec<Json> = items.map(|item| self.read(&item).json()).collect();
                new(json!({ "type": "array", "prefixItems": items }))
            }
            (_, "record" | "partialRecord" | "looseRecord") => {
                let held = inner(args.len().saturating_sub(1)).json();
                new(json!({ "type": "object", "additionalProperties": held }))
            }
            (_, "union" | "xor") => self.union(version, value(0)),
            (_, "discriminatedUnion") => self.union(version, value(1)),
            (_, "intersection") => self.both(inner(0), inner(1)),
            (_, "optional" | "exactOptional") => inner(0).optional(),
            (_, "nullable") => inner(0).nullable(),
            (_, "nullish") => inner(0).nullable().optional(),
            (_, "nonoptional") => Read {
                optional: false,
                ..inner(0)
            },
            (_, "readonly" | "success") => inner(0),
            (_, name @ ("_default" | "prefault")) => {
                self.default(inner(0), value(1), name == "prefault")
            }
            (_, "catch") => self.catch(inner(0), value(1)),
            (_, "lazy") => match value(0) {
                Some(Value::Function(schema)) => {
                    self.read_given(&self.evaluator.apply(&schema, Vec::new()))
                }
                _ => Read::unknown(version, Vec::new(), ""),
            },
            // What the function does with a key that isn't there can't be told.
            (_, "preprocess") => {
                let read = inner(1);
                Read {
                    optional: read.optional || v3,
                    transforms: true,
                    ..read
                }
            }
            (_, "pipe" | "pipeline") => self.pipe(inner(0), inner(1)),
            (_, "any" | "unknown") => Read {
                optional: v3,
                ..new(json!({}))
            },
            (_, "never") => new(json!({ "not": {} })),
            // Only running the check would tell what these take.
            (_, "custom" | "instanceof") => Read {
                optional: v3,
                ..new(json!({}))
            },
            (_, "undefined" | "void") if v3 => Read {
                optional: true,
                ..new(json!({ "not": {} }))
            },
            (
                _,
                "undefined" | "void" | "bigint" | "symbol" | "nan" | "map" | "set" | "transform"
                | "json" | "function" | "file",
            ) if !v3 => new(json!({})),
            (_, "stringbool") => new(json!({ "type": "string" })),
            (_, "templateLiteral" | "stringFormat") => {
                let mut read = new(json!({ "type": "string" }));
                read.unread();
                read
            }
            // `z.email()`
            (_, name) if !v3 && format(version, name).is_some() => {
                let mut read = new(json!({ "type": "string" }));
                self.check(&mut read, name, args);
                read
            }
            _ => Read::unknown(version, Vec::new(), ""),
        }
    }

    fn literal(&self, version: Version, value: Option<Value<'a>>) -> Read {
        let data = value.and_then(|value| self.evaluator.data(&value));
        match data {
            // Zod 4 takes several.
            Some(JsValue::Array(values)) => {
                let values: Vec<Json> = values.iter().filter_map(JsValue::to_json).collect();
                Read::new(version, json!({ "enum": values }))
            }
            Some(JsValue::Undefined) => Read {
                optional: version == Version::V3,
                ..Read::new(version, json!({}))
            },
            Some(JsValue::Object(_)) | None => Read::unknown(version, Vec::new(), ""),
            Some(value) => {
                let value = value.to_json().unwrap_or_default();
                Read::new(version, json!({ "type": kind_of(&value), "const": value }))
            }
        }
    }

    /// An enum of a list, or of the values of an object or a TypeScript enum.
    fn choices(&self, version: Version, value: Option<Value<'a>>) -> Read {
        let data = value.and_then(|value| self.evaluator.data(&value));
        let values: Vec<JsValue> = match data {
            Some(JsValue::Array(values)) => values,
            Some(JsValue::Object(entries)) => entries.into_iter().map(|(_, value)| value).collect(),
            _ => return Read::unknown(version, Vec::new(), ""),
        };
        let values: Vec<Json> = values.iter().filter_map(JsValue::to_json).collect();
        match values.is_empty() {
            true => Read::new(version, json!({ "not": {} })),
            false => {
                let kind = kind_of(&values[0]);
                let same = values.iter().all(|value| kind_of(value) == kind);
                let mut read = Read::new(version, json!({ "enum": values }));
                if same {
                    read.set("type", kind);
                }
                read
            }
        }
    }

    fn union(&self, version: Version, branches: Option<Value<'a>>) -> Read {
        let Some(branches) = branches.and_then(|branches| self.evaluator.list(&branches)) else {
            return Read::unknown(version, Vec::new(), "");
        };
        let branches: Vec<Read> = branches.iter().map(|branch| self.read(branch)).collect();
        self.any_of(version, branches)
    }

    fn any_of(&self, version: Version, branches: Vec<Read>) -> Read {
        // A branch that isn't known takes nothing for granted.
        let mut known = branches.iter().filter(|branch| !branch.is_unknown());
        let optional = known.any(|branch| branch.optional)
            || branches.iter().any(|branch| branch.is_unknown());
        let transforms = branches.iter().any(Read::transforms);
        let branches: Vec<Json> = branches.into_iter().map(Read::json).collect();
        Read {
            optional,
            transforms,
            ..Read::new(version, json!({ "anyOf": branches }))
        }
    }

    fn both(&self, left: Read, right: Read) -> Read {
        let version = left.version;
        let unknown = left.is_unknown() || right.is_unknown();
        let optional = unknown || (version == Version::V3 && left.optional && right.optional);
        Read {
            optional,
            transforms: left.transforms() || right.transforms(),
            ..Read::new(version, json!({ "allOf": [left.json(), right.json()] }))
        }
    }

    /// Zod 3's schema is of both ends, and zod 4's of what goes in.
    fn pipe(&self, from: Read, to: Read) -> Read {
        match from.version {
            Version::V3 => {
                let optional = from.optional && to.optional;
                Read {
                    optional,
                    ..self.both(from, to)
                }
            }
            Version::V4 => {
                let mut read = from;
                read.transforms = read.transforms() || to.transforms();
                // It may be an image or a reference, which a file has the text of.
                read.set(OUTPUT, to.json());
                read
            }
        }
    }

    /// `for_file` says that the default is as a file would have it, and not
    /// what the site gets after any transforms.
    fn default(&self, read: Read, value: Option<Value<'a>>, for_file: bool) -> Read {
        let mut read = read.optional();
        read.before = None;
        let (made, value) = match value {
            Some(Value::Function(function)) => {
                (true, Some(self.evaluator.apply(&function, Vec::new())))
            }
            value => (false, value),
        };
        match value.and_then(|value| self.evaluator.data(&value)) {
            // Zod 4 leaves it out of a file's schema.
            Some(_) if !for_file && read.version == Version::V4 && read.transforms() => {
                read.schema.shift_remove("default");
            }
            Some(value) => {
                read.schema.shift_remove("default");
                read.schema
                    .extend(value.to_json().map(|value| ("default".into(), value)));
            }
            // One that's worked out anew each time, as `() => new Date()` is,
            // has no value to show.
            None => {
                read.schema.shift_remove("default");
                let moment = made || read.is_date();
                if !moment && !read.is_unknown() {
                    read.unread();
                }
            }
        }
        read
    }

    /// Zod 3 takes any value where there's a `catch`, so also none.
    fn catch(&self, mut read: Read, value: Option<Value<'a>>) -> Read {
        if read.version == Version::V3 {
            return read.optional();
        }
        let value = match value {
            Some(Value::Function(function)) => {
                Some(self.evaluator.apply(&function, vec![Value::Undefined]))
            }
            value => value,
        };
        let value = value.and_then(|value| self.evaluator.data(&value)?.to_json());
        if let Some(value) = value {
            read.set("default", value);
        }
        read
    }

    /// A schema made by a method of another one.
    fn method(&self, mut read: Read, name: &str, args: &[Node<'a>]) -> Read {
        let version = read.version;
        if (self.framework).method(self.evaluator, &mut read.schema, name, args) {
            return read;
        }
        let value = |index: usize| args.get(index).map(|arg| self.evaluator.value(arg));
        let other = || match value(0) {
            Some(value) => self.read(&value),
            None => Read::unknown(version, Vec::new(), ""),
        };
        match name {
            "optional" | "exactOptional" => return read.optional(),
            "nullable" => return read.nullable(),
            "nullish" => return read.nullable().optional(),
            "nonoptional" => {
                return Read {
                    optional: false,
                    ..read
                }
            }
            "default" | "prefault" => return self.default(read, value(0), name == "prefault"),
            "catch" => return self.catch(read, value(0)),
            "array" => return list_of(read),
            "or" => return self.any_of(version, vec![read, other()]),
            "and" => return self.both(read, other()),
            "pipe" => return self.pipe(read, other()),
            "unwrap" => return self.unwrap(read),
            "describe" | "meta" => {
                let text = match value(0) {
                    Some(options) if name == "meta" => self
                        .evaluator
                        .properties(&options)
                        .and_then(|options| options.get("description").cloned()),
                    value => value,
                };
                if let Some(text) = text.and_then(|text| self.evaluator.text(&text)) {
                    read.set("description", text);
                }
                return read;
            }
            // These don't change what a file may have, or can't be described.
            "refine" | "superRefine" | "refinement" | "overwrite" | "brand" | "readonly"
            | "register" | "clone" => return read,
            "transform" => {
                read.transforms = true;
                return read;
            }
            "check" | "with" => {
                read.unread();
                return read;
            }
            _ => {}
        }
        if let Some(shape) = self.of_object(&read, name, value(0)) {
            read.schema.shift_remove(UNKNOWN);
            // What was unknown as a whole is an object after this.
            read.optional = false;
            read.shape = Some(shape);
            return read;
        }
        if read.is_unknown() {
            return read;
        }
        if self.check(&mut read, name, args) {
            return read;
        }
        let values = read.schema.get("enum").and_then(Json::as_array);
        match (name, values) {
            ("rest", _) if read.schema.contains_key("prefixItems") => return read,
            ("exclude" | "extract", Some(values)) => {
                let named = value(0).and_then(|named| self.evaluator.data(&named)?.to_json());
                if let Some(Json::Array(named)) = named {
                    let values = values.iter();
                    let values =
                        values.filter(|value| named.contains(value) == (name == "extract"));
                    let values: Vec<Json> = values.cloned().collect();
                    read.set("enum", values);
                    return read;
                }
            }
            ("keyof", _) => {
                if let Some(shape) = read.shape.as_ref().filter(|shape| !shape.open) {
                    let names = shape.fields.iter().map(|(name, _)| name.as_str());
                    let names: Vec<Json> = names.map(Json::from).collect();
                    return Read::new(version, json!({ "enum": names }));
                }
            }
            _ => {}
        }
        Read::unknown(version, vec![read.json()], "")
    }

    fn unwrap(&self, mut read: Read) -> Read {
        if let Some(before) = read.before.take() {
            read.optional = before;
            return read;
        }
        let inner = match read
            .schema
            .get("anyOf")
            .and_then(Json::as_array)
            .map(Vec::as_slice)
        {
            Some([inner, null]) if *null == json!({ "type": "null" }) => Some(inner),
            _ => read.schema.get("items"),
        };
        match inner {
            Some(inner) => Read {
                optional: read.optional,
                ..Read::new(read.version, inner.clone())
            },
            None => read,
        }
    }

    /// The fields after a method that only objects have. `None` for any other
    /// method, or a schema that isn't an object.
    fn of_object(&self, read: &Read, name: &str, given: Option<Value<'a>>) -> Option<Shape> {
        let known = match &read.shape {
            Some(shape) => shape.clone(),
            // Whatever it is, it's an object if this method works.
            None if read.is_unknown() => Shape::unknown(),
            None => return None,
        };
        let mut shape = known.clone();
        // The names that `{ title: true }` picks.
        let names = |value: &Value<'a>| {
            let names = self
                .evaluator
                .properties(value)
                .filter(|names| !names.open)?;
            let picked = names
                .entries
                .into_iter()
                .filter(|entry| self.evaluator.scalar(&entry.value) != Some(JsValue::Bool(false)));
            Some(picked.map(|entry| entry.name).collect::<Vec<_>>())
        };
        match name {
            "extend" | "safeExtend" | "augment" => shape.extend(self.shape(&given?)),
            "merge" => {
                let other = self.read(&given?);
                shape.extend(other.shape.unwrap_or_else(Shape::unknown));
            }
            "pick" | "omit" => {
                let Some(names) = given.as_ref().and_then(names) else {
                    shape.unsettle();
                    return Some(shape);
                };
                if name == "omit" {
                    shape.fields.retain(|(name, _)| !names.contains(name));
                    return Some(shape);
                }
                let picked = names.into_iter().filter_map(|name| {
                    let field = match known.get(&name) {
                        Some(field) => field.clone(),
                        None if known.open => Read::unknown(read.version, Vec::new(), ""),
                        None => return None,
                    };
                    Some((name, field))
                });
                shape.fields = picked.collect();
                shape.open = false;
            }
            "partial" | "required" => {
                let names = match &given {
                    Some(given) => match names(given) {
                        Some(names) => Some(names),
                        None => {
                            shape.unsettle();
                            return Some(shape);
                        }
                    },
                    None => None,
                };
                for (field, schema) in &mut shape.fields {
                    if names.as_ref().is_some_and(|names| !names.contains(field)) {
                        continue;
                    }
                    if name == "partial" {
                        *schema = schema.clone().optional();
                        continue;
                    }
                    // Zod 3 only takes away the `.optional()`.
                    schema.optional = match read.version {
                        Version::V3 => schema.before.take().unwrap_or(schema.optional),
                        Version::V4 => false,
                    };
                }
            }
            "strict" | "strip" => shape.others = None,
            "passthrough" | "loose" | "nonstrict" => shape.others = Some(json!({})),
            "catchall" => shape.others = Some(self.read(&given?).json()),
            _ => return None,
        }
        Some(shape)
    }

    /// Applies a check of text, numbers or lists. `false` when it isn't one.
    fn check(&self, read: &mut Read, name: &str, args: &[Node<'a>]) -> bool {
        let first = args.first().map(|arg| self.evaluator.value(arg));
        let amount = first
            .as_ref()
            .and_then(|first| match self.evaluator.scalar(first) {
                Some(JsValue::Number(amount)) => Some(amount),
                _ => None,
            });
        if read.is("array") {
            match name {
                "min" => read.limit("minItems", amount),
                "max" => read.limit("maxItems", amount),
                "length" => {
                    read.limit("minItems", amount);
                    read.limit("maxItems", amount);
                }
                "nonempty" => read.limit("minItems", Some(1.0)),
                _ => return false,
            }
            return true;
        }
        if read.is("number") || read.is("integer") {
            match name {
                "min" | "gte" => read.limit("minimum", amount),
                "max" | "lte" => read.limit("maximum", amount),
                "gt" => read.limit("exclusiveMinimum", amount),
                "lt" => read.limit("exclusiveMaximum", amount),
                "positive" => read.limit("exclusiveMinimum", Some(0.0)),
                "negative" => read.limit("exclusiveMaximum", Some(0.0)),
                "nonnegative" => read.limit("minimum", Some(0.0)),
                "nonpositive" => read.limit("maximum", Some(0.0)),
                "int" => read.set("type", "integer"),
                "safe" if read.version == Version::V4 => read.set("type", "integer"),
                "safe" | "finite" => {}
                // The form has no control for steps, and the schema only
                // mentions them.
                "multipleOf" | "step" => {}
                _ => return false,
            }
            return true;
        }
        if read.is_date() {
            return matches!(name, "min" | "max");
        }
        read.is("string") && self.check_text(read, name, args, amount)
    }

    fn check_text(
        &self,
        read: &mut Read,
        name: &str,
        args: &[Node<'a>],
        amount: Option<f64>,
    ) -> bool {
        let v4 = read.version == Version::V4;
        let first = args.first().map(|arg| self.evaluator.value(arg));
        match name {
            "min" => read.limit("minLength", amount),
            "max" => read.limit("maxLength", amount),
            "length" => {
                read.limit("minLength", amount);
                read.limit("maxLength", amount);
            }
            "nonempty" => read.limit("minLength", Some(1.0)),
            "trim" | "toLowerCase" | "toUpperCase" | "normalize" | "slugify" => {}
            "regex" => match first.and_then(|regex| self.evaluator.regex(&regex)) {
                Some((source, flags)) => {
                    read.pattern(&source);
                    if !flags.is_empty() {
                        self.regex_flags.borrow_mut().insert(source, flags);
                    }
                }
                None => read.unread(),
            },
            "startsWith" | "endsWith" | "includes" => {
                match first.and_then(|text| self.evaluator.text(&text)) {
                    Some(text) => read.pattern(&affix(name, &text, read.version)),
                    None => read.unread(),
                }
            }
            "datetime" if v4 => {
                let options = self.time_options(first.as_ref());
                if options.local || options.precision == Some(-1) {
                    read.schema.shift_remove("format");
                } else {
                    read.set("format", "date-time");
                }
                read.pattern(&formats::datetime(&options));
            }
            "time" if v4 => {
                read.pattern(&formats::time(self.time_options(first.as_ref()).precision))
            }
            _ => match format(read.version, name) {
                Some((format, pattern)) => {
                    if let Some(format) = format {
                        read.set("format", format);
                    }
                    if let Some(pattern) = pattern {
                        read.pattern(pattern);
                    }
                }
                None => return false,
            },
        }
        true
    }

    fn time_options(&self, given: Option<&Value<'a>>) -> TimeOptions {
        let data = given.and_then(|given| self.evaluator.data(given));
        let data = data.unwrap_or(JsValue::Undefined);
        TimeOptions {
            precision: match data.get("precision") {
                JsValue::Number(digits) => number_string(*digits).parse().ok(),
                _ => None,
            },
            offset: *data.get("offset") == JsValue::Bool(true),
            local: *data.get("local") == JsValue::Bool(true),
        }
    }
}

fn list_of(item: Read) -> Read {
    let mut read = item.within(json!({ "type": "array" }));
    read.set("items", item.json());
    read
}

/// The type that JSON Schema has for a value.
fn kind_of(value: &Json) -> &'static str {
    match value {
        Json::Null => "null",
        Json::Bool(_) => "boolean",
        Json::Number(_) => "number",
        Json::String(_) => "string",
        Json::Array(_) => "array",
        Json::Object(_) => "object",
    }
}

/// The pattern for text that has other text in it.
fn affix(check: &str, text: &str, version: Version) -> String {
    let special = |c: char| match version {
        // It escapes all that isn't a letter or digit.
        Version::V3 => !c.is_ascii_alphanumeric(),
        Version::V4 => ".*+?^${}()|[]\\/".contains(c),
    };
    let mut escaped = String::new();
    for c in text.chars() {
        if special(c) {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    match (check, version) {
        ("startsWith", Version::V3) => format!("^{escaped}"),
        ("startsWith", _) => format!("^{escaped}.*"),
        ("endsWith", Version::V3) => format!("{escaped}$"),
        ("endsWith", _) => format!(".*{escaped}$"),
        _ => escaped,
    }
}
