//! Astro's pages: the files in `src/pages`, what its dynamic pages make of the
//! entries of content collections, and Starlight's docs.

use super::{split_path, FileRoute, SiteFiles};
use crate::js::ast::ast::{
    Argument, BinaryOperator, BindingPattern, CallExpression, ChainElement, Declaration,
    Expression, ForOfStatement, ForStatementLeft, ObjectProperty, ObjectPropertyKind,
    VariableDeclarator,
};
use crate::js::ast::{property_name, walk, Arena, ExportName, Module, Visit};
use crate::js::modules::Modules;
use crate::js::JsValue;
use crate::project::entry_ids::path_entry_id;
use crate::project::js_config::{text, JsConfig};
use crate::project::serving::astro_config;
use crate::schema::matching::match_entry;
use crate::types::FileEntry;
use regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

/// Extensions of files in the pages folder that are pages. Scripts there make
/// feeds and images.
const PAGES: [&str; 10] = [
    "astro", "md", "mdx", "markdown", "mdown", "mkdn", "mkd", "mdwn", "html", "htm",
];

/// The part of a page's path that comes from its entry: `[...slug]` or `[id]`.
static PARAMETER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[(\.\.\.)?(\w+)\]").unwrap());

/// One entry of a content collection.
struct Entry<'a> {
    file: &'a FileEntry,
    collection: &'a str,
    id: String,
}

struct DynamicPage {
    /// `/blog/[...slug]`
    pattern: String,
    /// Those it reads, by name.
    collections: Vec<String>,
    parameters: Vec<Part>,
}

pub(crate) fn astro_routes(site: &SiteFiles) -> Vec<FileRoute> {
    let config = astro_config(site.root, site.io);
    let source = config.text(&["srcDir"]);
    let source = source.as_deref().unwrap_or("src").trim_matches(['.', '/']);
    let entries: Vec<_> = site
        .entries()
        .filter_map(|(file, path)| collection_entry(site, source, file, path))
        .collect();

    let arena = Arena::default();
    let modules = Modules::new(&arena, site.io);
    let mut routes = Vec::new();
    let mut dynamic = Vec::new();
    for (file, pattern) in pages(site, source) {
        for (pattern, own) in localized(&config, &pattern) {
            if !pattern.contains('[') {
                routes.push(FileRoute::new(&file, &pattern, own));
            } else if let Some(page) = dynamic_page(&modules, &file, pattern) {
                dynamic.push(page);
            }
        }
    }
    name_collections(&mut dynamic, &entries);
    for page in &dynamic {
        let rendered = entries
            .iter()
            .filter(|entry| page.collections.iter().any(|name| name == entry.collection));
        for entry in rendered {
            let path = page.path_of(entry);
            routes.extend(path.map(|path| FileRoute::new(entry.file.key(), &path, false)));
        }
    }
    if config.imports("@astrojs/starlight") {
        let docs = entries.iter().filter(|entry| entry.collection == "docs");
        routes.extend(docs.map(|entry| {
            let id = if entry.id == "index" { "" } else { &entry.id };
            FileRoute::new(entry.file.key(), &format!("/{id}"), true)
        }));
    }
    if config.text(&["trailingSlash"]).as_deref() == Some("always") {
        for page in &mut routes {
            if !page.route.ends_with('/') {
                page.route.push('/');
            }
        }
    }
    routes
}

/// The entry that a file is, or that is in it.
fn collection_entry<'a>(
    site: &SiteFiles<'a>,
    source: &str,
    file: &'a FileEntry,
    path: &'a str,
) -> Option<Entry<'a>> {
    if let Some(entry) = &file.data_entry {
        return Some(Entry {
            file,
            collection: &entry.collection,
            id: entry.id.clone(),
        });
    }
    let matched = match_entry(site.config, site.root, &file.path).and_then(|collection| {
        let path = path.strip_prefix(&collection.path)?;
        Some((collection.name.as_str(), path.strip_prefix('/')?))
    });
    // Without schemas, before Astro has run, collections are folders.
    let (collection, path) = matched.or_else(|| {
        let content = path.strip_prefix(source)?.strip_prefix("/content/")?;
        content.split_once('/')
    })?;
    let slug = file
        .frontmatter
        .as_ref()
        .and_then(|fields| fields.get("slug"));
    Some(Entry {
        file,
        collection,
        id: path_entry_id(path, slug.map(String::as_str)),
    })
}

/// The files in the pages folder, with the path each is served at.
fn pages(site: &SiteFiles, source: &str) -> Vec<(String, String)> {
    let folder = format!("{}/{source}/pages", site.root).replace("//", "/");
    let files = site.io.list_dir_files_optional(&folder, &PAGES);
    let files = files.ok().flatten().unwrap_or_default().into_iter();
    files
        .filter_map(|file| {
            let path = file.path.strip_prefix(&folder)?.to_string();
            if path.contains("/_") {
                return None;
            }
            let (parent, name, _) = split_path(&path);
            let pattern = match name {
                "index" if parent == "/" => parent,
                "index" => parent.trim_end_matches('/'),
                _ => path.rsplit_once('.')?.0,
            };
            Some((file.path.clone(), pattern.to_string()))
        })
        .collect()
}

/// A page's path, and its paths in the languages that fall back to its own.
/// Says of each whether the page is sure to be there.
fn localized(config: &JsConfig, pattern: &str) -> Vec<(String, bool)> {
    let mut paths = vec![(pattern.to_string(), true)];
    let JsValue::Object(fallback) = config.get(&["i18n", "fallback"]) else {
        return paths;
    };
    let is_locale = |folder: &str| match config.get(&["i18n", "locales"]) {
        JsValue::Array(locales) => locales
            .iter()
            .any(|locale| text(locale).or(text(locale.get("path"))) == Some(folder)),
        _ => false,
    };
    let first = pattern[1..].split('/').next().unwrap_or_default();
    let prefixed = is_locale(first)
        || *config.get(&["i18n", "routing", "prefixDefaultLocale"]) == JsValue::Bool(true);
    let (language, page) = match text(config.get(&["i18n", "defaultLocale"])) {
        Some(language) if !prefixed => (language, pattern),
        _ => (first, &pattern[1 + first.len()..]),
    };
    for (to, from) in fallback {
        if text(from) == Some(language) {
            let path = format!("/{to}{page}");
            paths.push((path.trim_end_matches('/').to_string(), false));
        }
    }
    paths
}

/// What a dynamic page makes of its entries, if it makes a page of each.
fn dynamic_page<'a>(modules: &Modules<'a>, file: &str, pattern: String) -> Option<DynamicPage> {
    let module = modules.module(file)?;
    let names: Vec<_> = PARAMETER
        .captures_iter(&pattern)
        .map(|parameter| parameter[2].to_string())
        .collect();
    let paths = ExportName::Named("getStaticPaths".into());
    let read = match modules.export(file, &paths) {
        Some(paths) => Script::of_function(modules, &paths.path, &paths.local?),
        // Rendered on request, with the address naming the entry.
        None => Script::of_module(modules, file, module),
    };
    if read.paginates {
        return None;
    }
    let mut parameters = Vec::new();
    for name in &names {
        parameters.push(match &read.parameters {
            Some(given) => given.iter().find(|(key, _)| key == name)?.1.clone()?,
            None if names.len() == 1 => Part::Id(None),
            None => return None,
        });
    }
    // The entry can only have one ID, so these are of several.
    let ids: Vec<_> = parameters.iter().filter_map(Part::entry_of).collect();
    if ids.len() > 1 && parameters.iter().all(|part| matches!(part, Part::Id(_))) {
        return None;
    }
    if !parameters.iter().any(Part::names_entry) {
        return None;
    }
    let known = ids.into_iter().flatten().next();
    Some(DynamicPage {
        pattern,
        collections: known.map_or(read.collections, |name| vec![name]),
        parameters,
    })
}

/// What a value in a page's script is of the entry the page is for. Those of
/// an entry know its collection, if that's clear.
#[derive(Clone, Debug, PartialEq)]
enum Part {
    /// The entries of a collection.
    Entries(String),
    Entry(String),
    /// Its ID, or `slug` as it used to be called.
    Id(Option<String>),
    /// Its ID a folder at a time, over several parameters.
    IdFolders(Option<String>),
    /// All of its fields.
    Data(Option<String>),
    Field(Option<String>, String),
    Text(String),
    Joined(Vec<Part>),
}

impl Part {
    /// The collection of the entry whose ID this is, or has in it.
    fn entry_of(&self) -> Option<Option<String>> {
        match self {
            Self::Id(collection) | Self::IdFolders(collection) => Some(collection.clone()),
            Self::Field(collection, _) => collection.clone().map(Some),
            Self::Joined(parts) => parts.iter().find_map(Self::entry_of),
            _ => None,
        }
    }

    /// Whether it tells the entry from others. A page for each category or
    /// author isn't an entry's.
    fn names_entry(&self) -> bool {
        match self {
            Self::Id(_) | Self::IdFolders(_) => true,
            Self::Field(_, name) => {
                let name = name.to_lowercase();
                name == "id"
                    || ["slug", "path", "link", "url"]
                        .iter()
                        .any(|word| name.contains(word))
            }
            Self::Joined(parts) => parts.iter().any(Self::names_entry),
            _ => false,
        }
    }

    /// `part.name`. A value that nothing is known of may be an entry.
    fn member(part: Option<&Part>, name: &str) -> Option<Part> {
        let collection = match part {
            None => None,
            Some(Self::Entry(collection)) => Some(collection.clone()),
            Some(Self::Data(collection)) => {
                return Some(Self::Field(collection.clone(), name.to_string()))
            }
            // A reference, which is stored as the other entry's ID.
            Some(Self::Field(..)) if matches!(name, "id" | "slug") => return part.cloned(),
            _ => return None,
        };
        match name {
            "id" | "slug" => Some(Self::Id(collection)),
            "data" => Some(Self::Data(collection)),
            _ => None,
        }
    }
}

/// Reads the script of a page, or a function in one, from top to bottom.
struct Script<'a, 'm> {
    modules: &'m Modules<'a>,
    path: &'m str,
    module: Module<'a>,
    /// How many functions were followed to get here.
    depth: usize,
    known: HashMap<String, Part>,
    read: ScriptRead,
}

#[derive(Default)]
struct ScriptRead {
    /// Those it reads entries of.
    collections: Vec<String>,
    /// The first `params: { … }`, with those that aren't understood.
    parameters: Option<Vec<(String, Option<Part>)>>,
    paginates: bool,
}

const MAX_DEPTH: usize = 4;

impl<'a, 'm> Script<'a, 'm> {
    fn new(modules: &'m Modules<'a>, path: &'m str, module: Module<'a>, depth: usize) -> Self {
        Self {
            modules,
            path,
            module,
            depth,
            known: HashMap::new(),
            read: ScriptRead::default(),
        }
    }

    fn of_module(modules: &Modules<'a>, path: &str, module: Module<'a>) -> ScriptRead {
        let mut script = Script::new(modules, path, module, 0);
        script.visit_program(module.program);
        script.read
    }

    fn of_function(modules: &Modules<'a>, path: &str, name: &str) -> ScriptRead {
        Script::function_at(modules, path, name, 0)
    }

    fn function_at(modules: &Modules<'a>, path: &str, name: &str, depth: usize) -> ScriptRead {
        let Some(module) = modules.module(path) else {
            return ScriptRead::default();
        };
        let mut script = Script::new(modules, path, module, depth);
        for declaration in module.declarations() {
            let is_it = match declaration {
                Declaration::FunctionDeclaration(function) => {
                    function.id.as_ref().is_some_and(|id| id.name == name)
                }
                Declaration::VariableDeclaration(variables) => variables
                    .declarations
                    .iter()
                    .filter_map(|variable| variable.id.get_binding_identifier())
                    .any(|id| id.name == name),
                _ => false,
            };
            if is_it {
                script.visit_declaration(declaration);
            }
        }
        script.read
    }

    /// The collection that a call to a function of the site's own reads.
    fn read_by(&self, function: &str) -> Vec<String> {
        if self.depth >= MAX_DEPTH {
            return Vec::new();
        }
        let imports = self.module.imports();
        let (path, name) = match imports.iter().find(|import| import.local == function) {
            Some(import) => {
                let found = self.modules.import(self.path, &import.spec, &import.export);
                match found.map(|found| (found.path, found.local)) {
                    Some((path, Some(name))) => (path, name),
                    _ => return Vec::new(),
                }
            }
            None => (self.path.to_string(), function.to_string()),
        };
        Script::function_at(self.modules, &path, &name, self.depth + 1).collections
    }

    fn add_collections(&mut self, names: Vec<String>) {
        for name in names {
            if !self.read.collections.contains(&name) {
                self.read.collections.push(name);
            }
        }
    }

    fn bind(&mut self, pattern: &BindingPattern<'a>, part: Option<Part>) {
        match pattern {
            BindingPattern::BindingIdentifier(id) => {
                match part {
                    Some(part) => self.known.insert(id.name.to_string(), part),
                    None => self.known.remove(id.name.as_str()),
                };
            }
            BindingPattern::ObjectPattern(object) => {
                for property in &object.properties {
                    let name = property_name(&property.key, property.computed);
                    let part = name.and_then(|name| Part::member(part.as_ref(), &name));
                    self.bind(&property.value, part);
                }
            }
            BindingPattern::ArrayPattern(array) => {
                let folders = part.filter(|part| matches!(part, Part::IdFolders(_)));
                let rest = array.rest.iter().map(|rest| &rest.argument);
                for element in array.elements.iter().flatten().chain(rest) {
                    self.bind(element, folders.clone());
                }
            }
            BindingPattern::AssignmentPattern(assigned) => self.bind(&assigned.left, part),
        }
    }

    /// What a value is of the entry, as far as it can be told.
    fn part(&self, value: &Expression<'a>) -> Option<Part> {
        let value = value.get_inner_expression();
        if let Some(JsValue::String(text)) = self.module.literal(value) {
            return Some(Part::Text(text));
        }
        match value {
            Expression::Identifier(name) => self.known.get(name.name.as_str()).cloned(),
            Expression::AwaitExpression(awaited) => self.part(&awaited.argument),
            Expression::StaticMemberExpression(member) => {
                Part::member(self.part(&member.object).as_ref(), &member.property.name)
            }
            Expression::ChainExpression(chain) => match &chain.expression {
                ChainElement::StaticMemberExpression(member) => {
                    Part::member(self.part(&member.object).as_ref(), &member.property.name)
                }
                _ => None,
            },
            // `slug.join('/') || undefined`
            Expression::LogicalExpression(either) => self.part(&either.left),
            Expression::TemplateLiteral(template) => {
                let mut parts = Vec::new();
                for (index, text) in template.quasis.iter().enumerate() {
                    parts.push(Part::Text(text.value.raw.to_string()));
                    if let Some(value) = template.expressions.get(index) {
                        parts.push(self.part(value)?);
                    }
                }
                Some(Part::Joined(parts))
            }
            Expression::BinaryExpression(sum) if sum.operator == BinaryOperator::Addition => {
                Some(Part::Joined(vec![
                    self.part(&sum.left)?,
                    self.part(&sum.right)?,
                ]))
            }
            Expression::CallExpression(call) => self.part_of_call(call),
            _ => None,
        }
    }

    fn part_of_call(&self, call: &CallExpression<'a>) -> Option<Part> {
        match call.callee.get_inner_expression() {
            Expression::StaticMemberExpression(method) => {
                match (self.part(&method.object)?, method.property.name.as_str()) {
                    (Part::Id(entry), "split") => Some(Part::IdFolders(entry)),
                    (Part::IdFolders(entry), _) => Some(Part::IdFolders(entry)),
                    // Sorted, filtered or tidied up.
                    (part @ (Part::Entries(_) | Part::Id(_) | Part::Field(..)), _) => Some(part),
                    _ => None,
                }
            }
            Expression::Identifier(function) => {
                let mut collections = match collection_given(self.module, call) {
                    Some(name) => vec![name],
                    None => self.read_by(&function.name),
                };
                if collections.len() == 1 {
                    return collections.pop().map(Part::Entries);
                }
                // `getPath(post.id)`, which may well leave it as it is.
                let given = call.arguments.iter().filter_map(Argument::as_expression);
                let mut given = given.filter_map(|value| self.part(value));
                given.find(|part| matches!(part, Part::Id(_)))
            }
            _ => None,
        }
    }
}

/// The collection a call reads all entries of.
fn collection_given<'a>(module: Module<'a>, call: &CallExpression<'a>) -> Option<String> {
    let Expression::Identifier(function) = call.callee.get_inner_expression() else {
        return None;
    };
    if !matches!(
        function.name.as_str(),
        "getCollection" | "getLiveCollection"
    ) {
        return None;
    }
    match module.literal(call.arguments.first()?.as_expression()?)? {
        JsValue::String(name) => Some(name),
        _ => None,
    }
}

/// The collection a call reads one entry of, unless it's always the same one.
fn collection_of_entry<'a>(module: Module<'a>, call: &CallExpression<'a>) -> Option<String> {
    let Expression::Identifier(function) = call.callee.get_inner_expression() else {
        return None;
    };
    if !matches!(
        function.name.as_str(),
        "getEntry" | "getEntryBySlug" | "getLiveEntry"
    ) {
        return None;
    }
    let mut given = call.arguments.iter().map(Argument::as_expression);
    let (collection, entry) = (given.next()??, given.next()??);
    match (module.literal(collection)?, module.literal(entry)) {
        (JsValue::String(name), None) => Some(name),
        _ => None,
    }
}

impl<'a> Visit<'a> for Script<'a, '_> {
    fn visit_variable_declarator(&mut self, variable: &VariableDeclarator<'a>) {
        walk::walk_variable_declarator(self, variable);
        let part = variable.init.as_ref().and_then(|value| self.part(value));
        self.bind(&variable.id, part);
    }

    fn visit_for_of_statement(&mut self, each: &ForOfStatement<'a>) {
        if let ForStatementLeft::VariableDeclaration(variables) = &each.left {
            let part = match self.part(&each.right) {
                Some(Part::Entries(collection)) => Some(Part::Entry(collection)),
                _ => None,
            };
            for variable in &variables.declarations {
                self.bind(&variable.id, part.clone());
            }
        }
        self.visit_expression(&each.right);
        self.visit_statement(&each.body);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::Identifier(function) = call.callee.get_inner_expression() {
            self.read.paginates |= function.name == "paginate";
            let read = collection_given(self.module, call)
                .or_else(|| collection_of_entry(self.module, call));
            let read = read.map_or_else(|| self.read_by(&function.name), |name| vec![name]);
            self.add_collections(read);
        }
        self.visit_expression(&call.callee);
        // `posts.map((post) => …)`
        if let Expression::StaticMemberExpression(method) = call.callee.get_inner_expression() {
            let each = usize::from(method.property.name == "reduce");
            let given = call.arguments.first().and_then(Argument::as_expression);
            let parameters = match given {
                Some(Expression::ArrowFunctionExpression(function)) => Some(&function.params),
                Some(Expression::FunctionExpression(function)) => Some(&function.params),
                _ => None,
            };
            let entry = parameters.and_then(|parameters| parameters.items.get(each));
            if let Some(entry) = entry {
                let part = match self.part(&method.object) {
                    Some(Part::Entries(collection)) => Some(Part::Entry(collection)),
                    _ => None,
                };
                self.bind(&entry.pattern, part);
            }
        }
        for argument in &call.arguments {
            self.visit_argument(argument);
        }
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        let name = property_name(&property.key, property.computed);
        if name.as_deref() == Some("params") && self.read.parameters.is_none() {
            if let Expression::ObjectExpression(given) = property.value.get_inner_expression() {
                let given = given.properties.iter().filter_map(|given| match given {
                    ObjectPropertyKind::ObjectProperty(given) => {
                        let name = property_name(&given.key, given.computed)?;
                        Some((name, self.part(&given.value)))
                    }
                    ObjectPropertyKind::SpreadProperty(_) => None,
                });
                self.read.parameters = Some(given.collect());
            }
        }
        walk::walk_object_property(self, property);
    }
}

/// Finds collections for the pages that don't name theirs, because a package
/// reads it: the one that the page's folder is named after, or the only one
/// left.
fn name_collections(pages: &mut [DynamicPage], entries: &[Entry]) {
    let mut left: Vec<&str> = entries.iter().map(|entry| entry.collection).collect();
    left.sort();
    left.dedup();
    for page in pages.iter_mut().filter(|page| page.collections.is_empty()) {
        let mut folders = page.pattern.split('/').filter(|name| !name.contains('['));
        let folder = folders.next_back().unwrap_or_default();
        if left.contains(&folder) {
            page.collections.push(folder.to_string());
        }
    }
    left.retain(|name| {
        let mut named = pages.iter().flat_map(|page| &page.collections);
        !named.any(|known| known == name)
    });
    let mut unnamed: Vec<_> = pages
        .iter_mut()
        .filter(|page| page.collections.is_empty())
        .collect();
    if let ([page], [collection]) = (&mut unnamed[..], &left[..]) {
        page.collections.push(collection.to_string());
    }
}

impl DynamicPage {
    /// Where an entry's page is, if it can have one.
    fn path_of(&self, entry: &Entry) -> Option<String> {
        let mut folders = entry.id.split('/');
        let mut path = self.pattern.clone();
        let parameters = PARAMETER.captures_iter(&self.pattern);
        for (part, parameter) in self.parameters.iter().zip(parameters) {
            let rest = parameter.get(1).is_some();
            let text = match part {
                Part::IdFolders(_) if rest => folders.by_ref().collect::<Vec<_>>().join("/"),
                Part::IdFolders(_) => folders.next()?.to_string(),
                part => entry.text_of(part)?,
            };
            let text = text.trim_matches('/');
            if !rest && (text.is_empty() || text.contains('/')) {
                return None;
            }
            path = path.replacen(&parameter[0], text, 1);
        }
        let path = path.replace("//", "/");
        let path = path.trim_end_matches('/');
        Some(if path.is_empty() { "/" } else { path }.to_string())
    }
}

impl Entry<'_> {
    fn text_of(&self, part: &Part) -> Option<String> {
        match part {
            Part::Id(_) => Some(self.id.clone()),
            Part::Field(_, name) => self.file.frontmatter.as_ref()?.get(name).cloned(),
            Part::Text(text) => Some(text.clone()),
            Part::Joined(parts) => parts.iter().map(|part| self.text_of(part)).collect(),
            _ => None,
        }
    }
}
