//! A file body as the body editor loads and saves it. In MDX mode the
//! leading import block never enters the document: it is split off into a
//! managed list and recomposed above the markdown on save, dropping imports
//! whose components the body no longer uses (`BodyEditor.tsx`).

use crate::markdown::js::js_re;
use crate::markdown::{parse, serialize_with, Entities, MarkdownOptions};
use crate::model::Node;
use posto_core::mdx::{import_info, split_leading_imports};
use std::collections::BTreeSet;
use std::sync::Arc;

/// One import statement the editor keeps outside the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagedImport {
    pub statement: String,
    /// The bindings it imports; empty for side-effect imports, which are
    /// never removed.
    pub names: Vec<String>,
    /// Imports already unused when the body loaded are kept until first
    /// used; from then on they live and die with their component's usage.
    pub pinned: bool,
}

/// The managed import list of one open file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManagedImports {
    mdx: bool,
    list: Vec<ManagedImport>,
}

impl ManagedImports {
    /// `toManagedImports(statements, body)`.
    pub fn new(statements: &[String], body: &str, options: MarkdownOptions) -> Self {
        let used = body_component_names(body);
        let list = statements
            .iter()
            .map(|statement| {
                let names = import_info(statement).names;
                let pinned = !names.iter().any(|name| used.contains(name));
                ManagedImport {
                    statement: statement.clone(),
                    names,
                    pinned,
                }
            })
            .collect();
        ManagedImports {
            mdx: options.mdx,
            list,
        }
    }

    pub fn list(&self) -> &[ManagedImport] {
        &self.list
    }

    /// Whether some import already binds `name`.
    pub fn imports(&self, name: &str) -> bool {
        self.list
            .iter()
            .any(|imp| imp.names.iter().any(|n| n == name))
    }

    /// Adds the import for a component just inserted, unless one exists.
    pub fn add(&mut self, statement: impl Into<String>, name: impl Into<String>) {
        let name = name.into();
        if self.imports(&name) {
            return;
        }
        self.list.push(ManagedImport {
            statement: statement.into(),
            names: vec![name],
            pinned: false,
        });
    }

    /// `composeMarkdown`: the imports the body still uses above it. Imports
    /// the body has stopped using are dropped for good, so call this once
    /// per save, as the editor does on every update.
    pub fn compose(&mut self, body: &str) -> String {
        if !self.mdx {
            return body.to_string();
        }
        let used = body_component_names(body);
        self.list.retain_mut(|imp| {
            if imp.names.is_empty() {
                return true;
            }
            if imp.names.iter().any(|name| used.contains(name)) {
                imp.pinned = false;
                return true;
            }
            imp.pinned
        });
        if self.list.is_empty() {
            return body.to_string();
        }
        let statements: Vec<&str> = self.list.iter().map(|imp| imp.statement.as_str()).collect();
        format!("{}\n\n{body}", statements.join("\n"))
    }
}

/// Capitalized JSX tag names anywhere in the markdown (first segment of a
/// dotted name): the components the body still needs imports for.
pub fn body_component_names(markdown: &str) -> BTreeSet<String> {
    js_re!(r"<([A-Z][\w.]*)[\s/>]")
        .captures_iter(markdown)
        .filter_map(|caps| caps.get(1))
        .map(|name| name.as_str().split('.').next().unwrap_or("").to_string())
        .collect()
}

/// A file body loaded into the editor.
#[derive(Clone, Debug)]
pub struct LoadedBody {
    pub doc: Arc<Node>,
    /// The markdown the document was parsed from (the value minus the
    /// leading imports in MDX mode).
    pub body: String,
    pub imports: ManagedImports,
    /// The entities to write characters as.
    pub entities: Entities,
    pub options: MarkdownOptions,
}

impl LoadedBody {
    /// Loads a body (the file content after its frontmatter).
    pub fn load(value: &str, options: MarkdownOptions) -> Self {
        let (statements, body) = if options.mdx {
            let split = split_leading_imports(value);
            (split.imports, split.body)
        } else {
            (Vec::new(), value.to_string())
        };
        LoadedBody {
            doc: parse(&body, options),
            imports: ManagedImports::new(&statements, &body, options),
            entities: Entities::of(&body),
            body,
            options,
        }
    }

    /// The markdown to save for `doc`, imports included.
    pub fn compose(&mut self, doc: &Node) -> String {
        let markdown = serialize_with(doc, self.options, &self.entities);
        self.imports.compose(&markdown)
    }
}
