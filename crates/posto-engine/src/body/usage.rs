//! Which components a site has in which others, read from its pages. It's what
//! tells that a component is a section for others, and what goes in it, without
//! knowing anything of the component.

use posto_backend::NativeIo;
use posto_core::mdx::import_bindings;
use posto_core::project::adapter::{ComponentRef, ComponentSchemaSource};
use posto_core::BodySyntax;
use posto_richtext::document::LoadedBody;
use posto_richtext::model::{Node, NodeKind};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// The most pages to read.
const PAGES: usize = 400;

/// By the holder's file, what it holds and how often.
pub type Inside = HashMap<String, Vec<(ComponentRef, usize)>>;

#[derive(Clone, Default)]
pub struct Usage {
    /// In the site's other pages.
    others: Arc<Inside>,
    /// In this document, as it is now.
    own: Inside,
    /// What this document calls the components it imports.
    names: HashMap<String, ComponentRef>,
}

impl Usage {
    /// What a component of this document usually holds, the most frequent
    /// first.
    pub fn of_name(&self, name: &str) -> Vec<ComponentRef> {
        self.names.get(name).map_or(Vec::new(), |of| self.of(of))
    }

    pub fn of(&self, component: &ComponentRef) -> Vec<ComponentRef> {
        let key_of = key(component);
        let mut all: Vec<(ComponentRef, usize)> = Vec::new();
        for inside in [&self.own, &*self.others] {
            for (component, count) in inside.get(&key_of).into_iter().flatten() {
                add(&mut all, component, *count);
            }
        }
        all.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        all.into_iter().map(|(component, _)| component).collect()
    }

    pub fn set_names(&mut self, names: HashMap<String, ComponentRef>) {
        self.names = names;
    }

    pub fn set_others(&mut self, others: Inside) {
        self.others = Arc::new(others);
    }

    /// Counts this document again, as it was edited.
    pub fn read_own(&mut self, doc: &Node) {
        self.own.clear();
        count(doc, &self.names, &mut self.own);
    }
}

fn add(inside: &mut Vec<(ComponentRef, usize)>, component: &ComponentRef, times: usize) {
    match inside
        .iter_mut()
        .find(|(known, _)| key(known) == key(component))
    {
        Some((_, count)) => *count += times,
        None => inside.push((component.clone(), times)),
    }
}

fn count(node: &Node, names: &HashMap<String, ComponentRef>, inside: &mut Inside) {
    let named = |node: &Node| names.get(node.attrs.get("name")?.as_str()?);
    if let Some(holder) = named(node).filter(|_| node.kind == NodeKind::MdxComponent) {
        let children = node.content.iter().flat_map(|slot| &slot.content);
        let children = children.filter(|child| child.kind == NodeKind::MdxComponent);
        for child in children.filter_map(|child| named(child)) {
            add(inside.entry(key(holder)).or_default(), child, 1);
        }
    }
    for node in &node.content {
        count(node, names, inside);
    }
}

fn key(component: &ComponentRef) -> String {
    let export = component.export.as_deref().unwrap_or_default();
    format!("{}#{export}", component.path)
}

/// What a page calls the components that these statements import. Blocks.
pub fn names(
    source: &dyn ComponentSchemaSource,
    path: &str,
    imports: impl IntoIterator<Item = impl AsRef<str>>,
) -> HashMap<String, ComponentRef> {
    let bindings = imports
        .into_iter()
        .flat_map(|statement| import_bindings(statement.as_ref()));
    let known = bindings.filter_map(|import| {
        let component = source.imported_component(path, &import, &NativeIo)?;
        Some((import.local, component))
    });
    known.collect()
}

/// Reads the site's MDX, but for the page at `path`. Blocks.
pub fn read_others(source: &dyn ComponentSchemaSource, root: &str, path: &str) -> Inside {
    let mut inside = Inside::default();
    let mut pages = Vec::new();
    find_pages(Path::new(root), &mut pages);
    for page in pages.into_iter().filter(|page| page != path) {
        let Ok(text) = std::fs::read_to_string(&page) else {
            continue;
        };
        let text = text.replace("\r\n", "\n");
        // Only a component with something in it can hold another.
        if !text.contains("</") {
            continue;
        }
        let body = LoadedBody::load(without_frontmatter(&text), &BodySyntax::MDX);
        let imports = body.imports.list().iter().map(|import| &import.statement);
        let names = names(source, &page, imports);
        count(&body.doc, &names, &mut inside);
    }
    inside
}

fn find_pages(folder: &Path, pages: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let skipped = ["node_modules", "dist", "build", "public", "target"];
        if pages.len() >= PAGES || name.starts_with('.') || skipped.contains(&&*name) {
            continue;
        }
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => find_pages(&entry.path(), pages),
            Ok(_) if name.ends_with(".mdx") => {
                use posto_backend::paths::PathExt as _;
                pages.push(entry.path().to_text());
            }
            _ => {}
        }
    }
}

fn without_frontmatter(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("---\n") else {
        return text;
    };
    match rest.find("\n---") {
        Some(end) => rest[end + 4..].trim_start_matches('-'),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::{names, read_others, BodySyntax, LoadedBody, Usage};
    use posto_backend::paths::PathExt as _;
    use posto_core::project::astro::ASTRO_COMPONENT_BLOCKS;

    #[test]
    fn learns_what_goes_in_what_from_other_pages() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, text).unwrap();
            path.to_text()
        };
        for name in ["Shelf", "Cup", "Plate"] {
            write(&format!("{name}.astro"), "<slot />");
        }
        // Another name for the same component, in another page.
        write(
            "one.mdx",
            "---\ntitle: One\n---\nimport Rack from './Shelf.astro';\nimport Cup from './Cup.astro';\nimport Plate from './Plate.astro';\n\n<Rack>\n<Plate />\n\n<Cup />\n\n<Cup />\n</Rack>\n",
        );
        let two = write("two.mdx", "Nothing here yet.");
        let imports = ["import Shelf from './Shelf.astro';".to_string()];
        let root = dir.path().to_text();
        let mut usage = Usage::default();
        usage.set_names(names(&ASTRO_COMPONENT_BLOCKS, &two, &imports));
        usage.set_others(read_others(&ASTRO_COMPONENT_BLOCKS, &root, &two));
        let inside = usage.of_name("Shelf");
        let found: Vec<_> = inside.iter().map(|component| &*component.name).collect();
        assert_eq!(found, ["Cup", "Plate"]);
        assert!(usage.of_name("Cup").is_empty());

        // What this document holds counts as it is, and only for as long.
        let doc = |body: &str| LoadedBody::load(body, &BodySyntax::MDX).doc;
        usage.names.insert("Cup".into(), inside[0].clone());
        usage.read_own(&doc("<Cup>\n<Shelf />\n</Cup>"));
        assert_eq!(usage.of_name("Cup")[0].name, "Shelf");
        usage.read_own(&doc("<Cup />"));
        assert!(usage.of_name("Cup").is_empty());
    }
}
