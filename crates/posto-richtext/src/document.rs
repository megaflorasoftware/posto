//! A file body as the body editor loads and saves it. In MDX mode the
//! leading import block never enters the document: it is split off into a
//! managed list and recomposed above the markdown on save, dropping imports
//! whose components the body no longer uses (`BodyEditor.tsx`).

use crate::markdown::js::js_re;
use crate::markdown::{BodySyntax, Loss, Original};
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
    /// The file's imports as they are, for as long as they don't change.
    source: Option<String>,
    crlf: bool,
}

impl ManagedImports {
    /// `toManagedImports(statements, body)`.
    pub fn new(statements: &[String], body: &str, syntax: BodySyntax) -> Self {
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
            mdx: syntax.is_mdx(),
            list,
            source: None,
            crlf: false,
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
        self.source = None;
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
        let before = self.list.len();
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
        if self.list.len() < before {
            self.source = None;
        }
        if let Some(source) = &self.source {
            if body.is_empty() || source.ends_with('\n') {
                return format!("{source}{body}");
            }
        }
        if self.list.is_empty() {
            return body.to_string();
        }
        let statements = self.list.iter().map(|imp| imp.statement.trim_end());
        let imports = statements.collect::<Vec<_>>().join("\n") + "\n\n";
        match self.crlf {
            true => imports.replace("\r\n", "\n").replace('\n', "\r\n") + body,
            false => imports + body,
        }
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
    pub original: Original,
}

impl LoadedBody {
    /// Loads a body (the file content after its frontmatter).
    pub fn load(value: &str, syntax: BodySyntax) -> Self {
        let (statements, body) = if syntax.is_mdx() {
            let split = split_leading_imports(value);
            let blank = if split.imports.is_empty() {
                &[][..]
            } else {
                &['\r', '\n']
            };
            (
                split.imports,
                split.body.trim_start_matches(blank).to_string(),
            )
        } else {
            (Vec::new(), value.to_string())
        };
        let mut imports = ManagedImports::new(&statements, &body, syntax);
        let source = value.strip_suffix(&body).unwrap_or_default();
        imports.source = (!statements.is_empty() && !source.is_empty()).then(|| source.to_string());
        imports.crlf = source.contains("\r\n");
        let (doc, original) = Original::read(&body, syntax);
        LoadedBody {
            doc,
            imports,
            original,
            body,
        }
    }

    /// See [`Original::loss`]. The line is the one in the whole body.
    pub fn loss(&self) -> Option<Loss> {
        let above = self.imports.source.as_deref().unwrap_or_default();
        self.original.loss().map(|loss| Loss {
            line: above.matches('\n').count() + loss.line,
            ..loss
        })
    }

    /// The markdown to save for `doc`, imports included.
    pub fn compose(&mut self, doc: &Node) -> String {
        self.imports.compose(&self.original.write(doc))
    }
}
