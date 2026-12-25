//! Components that a site has in JavaScript modules, for frameworks whose
//! documents import them.

use crate::js::ast::ast::Declaration;
use crate::js::ast::{Arena, ExportName, ExportSource, Import, Module};
use crate::js::modules::Modules;
use crate::mdx::{component_name_from_file, relative_import_path};
use crate::project::adapter::ComponentRef;
use crate::types::ProjectIo;
use serde_json::Value;

/// The components a script file exports, by the names it exports them with
/// (`None` for the default export). Several named ones are all components; a
/// default export is the one the file is for.
fn exported_components(module: &Module) -> Vec<Option<String>> {
    let exports = module.exports();
    if !module.valid || exports.iter().any(|e| e.name == ExportName::Default) {
        return vec![None];
    }
    let types: Vec<String> = module
        .declarations()
        .filter_map(|declaration| match declaration {
            Declaration::TSTypeAliasDeclaration(alias) => Some(alias.id.name.to_string()),
            Declaration::TSInterfaceDeclaration(interface) => Some(interface.id.name.to_string()),
            Declaration::TSEnumDeclaration(declaration) => Some(declaration.id.name.to_string()),
            _ => None,
        })
        .collect();
    let is_type = |source: &ExportSource| match source {
        ExportSource::Local(name) => types.contains(name),
        _ => false,
    };
    exports
        .into_iter()
        .filter(|export| !is_type(&export.source))
        .filter_map(|export| match export.name {
            ExportName::Named(name) => Some(name),
            _ => None,
        })
        // Capitalized, and not a CONSTANT.
        .filter(|name| {
            name.starts_with(|first: char| first.is_ascii_uppercase())
                && (name.len() == 1 || name.contains(|c: char| c.is_ascii_lowercase()))
        })
        .map(Some)
        .collect()
}

/// A name for what a file in the components folder `dir` exports by default.
/// `Tabs/index.astro` is `Tabs`, as it's the folder that was named.
fn default_export_name(dir: &str, path: &str) -> String {
    let inside = path.strip_prefix(dir).unwrap_or(path);
    let mut parts = inside.trim_start_matches('/').rsplit('/');
    let file = parts.next().unwrap_or_default();
    match parts.next() {
        Some(folder) if file.starts_with("index.") => {
            component_name_from_file(&format!("{folder}.astro"))
        }
        _ => component_name_from_file(file),
    }
}

/// The components in the files of these types in a folder.
pub(crate) fn components_in(
    dir: &str,
    types: &[&str],
    io: &dyn ProjectIo,
) -> Result<Vec<ComponentRef>, String> {
    let arena = Arena::default();
    let modules = Modules::new(&arena, io);
    let mut components = Vec::new();
    let listed = io.list_dir_files_optional(dir, types)?;
    for file in listed.unwrap_or_default() {
        let is_script = file.name.ends_with("sx");
        let module = is_script.then(|| modules.module(&file.path)).flatten();
        let exports = module.map_or(vec![None], |module| exported_components(&module));
        components.extend(exports.into_iter().map(|export| {
            let name = export.clone();
            ComponentRef {
                name: name.unwrap_or_else(|| default_export_name(dir, &file.path)),
                path: file.path.clone(),
                export,
            }
        }));
    }
    Ok(components)
}

/// The statement that imports a component into a document as `local`.
pub(crate) fn import_statement(
    component: &ComponentRef,
    document_path: &str,
    local: &str,
    io: &dyn ProjectIo,
) -> String {
    let binding = match component.export.as_deref() {
        None => local.to_string(),
        Some(name) if name == local => format!("{{ {name} }}"),
        Some(name) => format!("{{ {name} as {local} }}"),
    };
    let mut path = relative_import_path(document_path, &component.path);
    // A script's folder stands for its index, but Vite only looks for
    // scripts there: any other index has to be written out.
    let folder = ["/index.tsx", "/index.jsx"]
        .iter()
        .find_map(|index| path.strip_suffix(index));
    if let Some(folder) = folder {
        let arena = Arena::default();
        let found = Modules::new(&arena, io).resolve(document_path, folder);
        if found.as_ref() == Some(&component.path) {
            path.truncate(folder.len());
        }
    }
    // A quote in a folder's name would end the string.
    match path.contains('\'') {
        true => format!("import {binding} from {};", Value::String(path)),
        false => format!("import {binding} from '{path}';"),
    }
}

/// The component an import in a document binds, or `None` when it binds
/// something else or its file can't be found.
pub(crate) fn imported_component(
    document_path: &str,
    import: &Import,
    io: &dyn ProjectIo,
) -> Option<ComponentRef> {
    if import.type_only {
        return None;
    }
    let arena = Arena::default();
    let modules = Modules::new(&arena, io);
    let located = modules.import(document_path, &import.spec, &import.export)?;
    Some(ComponentRef {
        name: import.local.clone(),
        path: located.path,
        export: match located.export {
            ExportName::Named(name) => Some(name),
            _ => None,
        },
    })
}
