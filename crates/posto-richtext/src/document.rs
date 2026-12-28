//! A file body as the body editor loads and saves it. In MDX mode the
//! leading import block never enters the document: it is split off into a
//! managed list and recomposed above the markdown on save, dropping imports
//! whose components the body no longer uses (`BodyEditor.tsx`).

use crate::markdown::js::js_re;
use crate::markdown::{parse, BodySyntax, Loss, Original};
use crate::model::{Node, NodeKind};
use posto_core::js::ast::{Arena, Module};
use posto_core::mdx::{import_bindings, import_info, scan_braces, split_leading_imports};
use posto_core::project::adapter::{ComponentRef, ComponentSchemaSource};
use posto_core::shortcodes::TagForm;
use posto_core::ProjectIo;
use serde_json::Value;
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
    /// The body doesn't use it anymore, so it isn't written. It's kept for
    /// when undo brings its component back.
    pub dropped: bool,
    /// It's among the imports that the file had when it was read.
    read: bool,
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
    pub fn new(statements: &[String], body: &str, syntax: &BodySyntax) -> Self {
        let used = used_names(body);
        let list = statements
            .iter()
            .map(|statement| {
                let names = import_info(statement).names;
                let pinned = !names.iter().any(|name| used.contains(name));
                ManagedImport {
                    statement: statement.clone(),
                    names,
                    pinned,
                    dropped: false,
                    read: true,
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

    /// Imports a component about to be inserted in `doc`, unless it's imported
    /// already or doesn't have to be, and returns the name to use for it there.
    pub fn add_component(
        &mut self,
        component: &ComponentRef,
        source: &dyn ComponentSchemaSource,
        document_path: &str,
        doc: &Node,
        io: &dyn ProjectIo,
    ) -> String {
        if source.form() != TagForm::Jsx {
            return component.name.clone();
        }
        let mut statements: Vec<String> =
            self.list.iter().map(|imp| imp.statement.clone()).collect();
        let mut taken: Vec<String> = RESERVED.iter().map(|name| name.to_string()).collect();
        doc.descendants(|node, _, _, _| {
            let text = |name: &str| node.attrs.get(name).and_then(Value::as_str);
            match node.kind {
                NodeKind::MdxImport => statements.extend(text("statement").map(str::to_string)),
                NodeKind::RawBlock => {
                    let arena = Arena::default();
                    let exported = text("source").filter(|source| source.starts_with("export"));
                    let module = exported.map(|s| Module::parse_javascript(&arena, s));
                    taken.extend(module.iter().flat_map(Module::bindings));
                }
                _ => {}
            }
            true
        });
        let imports = statements.iter().flat_map(|s| import_bindings(s));
        for import in imports {
            let is_component = import.local.starts_with(|c: char| c.is_ascii_uppercase());
            let imported = source.imported_component(document_path, &import, io);
            let same = imported.is_some_and(|imported| {
                imported.path == component.path && imported.export == component.export
            });
            if is_component && same {
                return import.local;
            }
            taken.push(import.local);
        }
        let mut names = std::iter::once(component.name.clone())
            .chain((2..).map(|count| format!("{}{count}", component.name)));
        let name = names
            .find(|name| !taken.contains(name))
            .unwrap_or_else(|| component.name.clone());
        if let Some(statement) = source.import_for(component, document_path, &name, io) {
            self.source = None;
            self.list.push(ManagedImport {
                statement,
                names: vec![name.clone()],
                pinned: false,
                dropped: false,
                read: false,
            });
        }
        name
    }

    /// Takes over what `before` keeps for undo, when the file has other imports now
    /// and the same body.
    pub fn keep_dropped(&mut self, before: ManagedImports) {
        let dropped = before.list.into_iter().filter(|imp| imp.dropped);
        for mut imp in dropped {
            let known = |name| self.list.iter().any(|other| other.names.contains(name));
            if !imp.names.iter().any(known) {
                imp.read = false;
                self.list.push(imp);
            }
        }
    }

    /// `composeMarkdown`: the imports the body still uses above it. Call this
    /// once per save, as the editor does on every update. Imports the body
    /// stopped using come back in their place when it uses them again, unless
    /// it has one of that name itself by then.
    pub fn compose(&mut self, body: &str) -> String {
        if !self.mdx {
            return body.to_string();
        }
        let used = used_names(body);
        let mut own: Option<BTreeSet<String>> = None;
        for imp in &mut self.list {
            if imp.names.is_empty() {
                continue;
            }
            let is_used = imp.names.iter().any(|name| used.contains(name));
            let taken = is_used && imp.dropped && {
                let own = own.get_or_insert_with(|| own_imports(body));
                imp.names.iter().any(|name| own.contains(name))
            };
            imp.pinned &= !is_used;
            imp.dropped = !is_used && !imp.pinned || taken;
        }
        let all = self.list.iter().all(|imp| imp.dropped != imp.read);
        if let Some(source) = self.source.as_ref().filter(|_| all) {
            if body.is_empty() || source.ends_with('\n') {
                return format!("{source}{body}");
            }
        }
        let written = self.list.iter().filter(|imp| !imp.dropped);
        if written.clone().next().is_none() {
            return body.to_string();
        }
        let statements = written.map(|imp| imp.statement.trim_end());
        let imports = statements.collect::<Vec<_>>().join("\n") + "\n\n";
        match self.crlf {
            true => imports.replace("\r\n", "\n").replace('\n', "\r\n") + body,
            false => imports + body,
        }
    }
}

/// The names that the body imports itself, below other text. An import in code
/// isn't one.
fn own_imports(body: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    parse(body, &BodySyntax::MDX).descendants(|node, _, _, _| {
        let statement = node.attrs.get("statement").and_then(Value::as_str);
        let statement = statement.filter(|_| node.kind == NodeKind::MdxImport);
        let bindings = statement.into_iter().flat_map(import_bindings);
        names.extend(bindings.map(|import| import.local));
        true
    });
    names
}

/// Where the text before each blank line ends, and the end of the text.
fn blank_lines(text: &str) -> impl Iterator<Item = usize> + '_ {
    let blank = js_re!(r"\n[ \t\r]*\n");
    let ends = blank.find_iter(text).map(|found| found.start());
    ends.chain([text.len()])
}

/// Names MDX and Astro define in the module a document compiles to.
const RESERVED: &[&str] = &["Content", "Fragment", "MDXContent", "MDXLayout"];

/// The names a markdown body may use from its imports: those of components
/// (the first segment of a dotted one), and every word in an expression or an
/// `export`. Rather too many than too few, as an import dropped by mistake
/// breaks the page.
pub fn used_names(markdown: &str) -> BTreeSet<String> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut names: BTreeSet<String> = js_re!(r"<(?:([A-Z][\w.]*)[\s/>]|([A-Za-z_$][\w$]*)\.)")
        .captures_iter(markdown)
        .filter_map(|caps| caps.get(1).or_else(|| caps.get(2)))
        .map(|name| name.as_str().split('.').next().unwrap_or("").to_string())
        .collect();
    let mut add = |code: &str| {
        let words = code.split(|c| !is_word(c)).filter(|word| !word.is_empty());
        names.extend(words.map(str::to_string));
    };
    let mut at = 0;
    while at < markdown.len() {
        let rest = &markdown[at..];
        let line_start = at == 0 || markdown.as_bytes()[at - 1] == b'\n';
        let statement = |keyword: &str| {
            line_start
                && rest
                    .strip_prefix(keyword)
                    .is_some_and(|after| after.starts_with([' ', '\t', '{', '*']))
        };
        if statement("import") {
            // An import doesn't use what it binds.
            let split = split_leading_imports(rest);
            if let Some(import) = split
                .imports
                .first()
                .filter(|s| !import_bindings(s).is_empty())
            {
                at += import.len();
                continue;
            }
        }
        if statement("export") {
            // It ends at the first blank line that leaves it complete.
            let arena = Arena::default();
            let code = blank_lines(rest)
                .map(|end| &rest[..end])
                .find(|code| Module::parse_javascript(&arena, code).valid)
                .unwrap_or(rest);
            add(code);
            at += code.len();
            continue;
        }
        if rest.starts_with('{') {
            let escaped = markdown[..at].ends_with('\\');
            if !escaped {
                // One that isn't closed may go on to the end.
                let end = scan_braces(markdown, at).unwrap_or(markdown.len());
                add(&markdown[at..end]);
                at = end;
                continue;
            }
        }
        at += rest.chars().next().map_or(1, char::len_utf8);
    }
    names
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
    pub fn load(value: &str, syntax: &BodySyntax) -> Self {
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
