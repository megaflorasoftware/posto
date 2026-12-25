//! The Astro adapter: derived config from generated collection schemas,
//! component blocks from `.astro` props, and page routes.

use crate::astro::collections::{astro_media, build_astro_config};
use crate::astro::config_source::{load_content_config, ASTRO_CONFIGS, CONTENT_CONFIGS};
use crate::astro::content_config::Location;
use crate::astro::json_schema::schema_fields;
use crate::body_syntax::{BodySyntax, TemplateSyntax};
use crate::frontmatter::scalar_frontmatter;
use crate::js::ast::ast::Declaration;
use crate::js::ast::{Arena, ExportName, ExportSource, Import, Module};
use crate::js::modules::Modules;
use crate::js::JsValue;
use crate::mdx::{
    astro_prop_field, component_name_from_file, component_props, content_data_fields, is_prop_name,
    parse_astro_slots, relative_import_path, AstroPropTypeContext, PropDef, PropDefault,
    PropDefaults,
};
use crate::project::adapter::{
    Capabilities, ComponentFields, ComponentRef, ComponentSchemaSource, DerivedConfig, FileRoute,
    IgnoreRule, InvalidationRule, InvalidationScope, PathMatcher, ProjectAdapter, SchemaSources,
    SiteUrlSource,
};
use crate::project::detect::ProjectType;
use crate::project::dev_server::FrameworkServer;
use crate::project::entry_ids::PATH_ENTRY_IDS;
use crate::project::generic::project_type_rules;
use crate::project::serving::{astro_output, astro_server, js_string_field};
use crate::shortcodes::{Shortcodes, TagForm};
use crate::types::{
    CollectionSchema, Diagnostic, Field, FieldOptions, MediaEntry, ProjectIo, SiteConfig,
};
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

pub struct AstroComponentBlocks;

pub static ASTRO_COMPONENT_BLOCKS: AstroComponentBlocks = AstroComponentBlocks;

fn component_diagnostic(code: &str, message: String) -> Diagnostic {
    Diagnostic {
        feature: "component-blocks".into(),
        collection: None,
        code: code.into(),
        message,
    }
}

/// The field a declared prop is edited as.
fn declared_field(prop: &PropDef, default: PropDefault, context: &AstroPropTypeContext) -> Field {
    let Some(mut field) = astro_prop_field(prop, Some(context)) else {
        return Field {
            name: prop.name.clone(),
            kind: "text".into(),
            required: Some(!prop.optional),
            options: FieldOptions {
                mdx_raw_type: Some(prop.text.clone()),
                mdx_declared_type: Some(prop.text.clone()),
                mdx_text: prop.kind.accepts_text().then_some(true),
                ..FieldOptions::default()
            },
            ..Field::default()
        };
    };
    field.options.mdx_declared_type = Some(prop.text.clone());
    let explicit = match &default {
        PropDefault::Value(JsValue::Array(items)) if field.is_list() => !items.is_empty(),
        _ if field.is_list() || field.kind != "boolean" => false,
        PropDefault::Value(JsValue::Bool(value)) => {
            field.default = Some(Value::Bool(*value));
            *value
        }
        PropDefault::Value(_) | PropDefault::None => false,
        PropDefault::Unknown => true,
    };
    field.options.mdx_explicit = explicit.then_some(true);
    field
}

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

impl ComponentSchemaSource for AstroComponentBlocks {
    fn form(&self) -> TagForm {
        TagForm::Jsx
    }

    fn component_dirs(&self, root: &str) -> Vec<String> {
        vec![
            format!("{root}/src/components"),
            format!("{root}/components"),
        ]
    }

    fn list_components(&self, root: &str, io: &dyn ProjectIo) -> Result<Vec<ComponentRef>, String> {
        let arena = Arena::default();
        let modules = Modules::new(&arena, io);
        let mut components = Vec::new();
        for dir in self.component_dirs(root) {
            let listed =
                io.list_dir_files_optional(&dir, &["astro", "tsx", "jsx", "vue", "svelte"])?;
            for file in listed.unwrap_or_default() {
                let is_script = file.name.ends_with("sx");
                let module = is_script.then(|| modules.module(&file.path)).flatten();
                let exports = module.map_or(vec![None], |module| exported_components(&module));
                components.extend(exports.into_iter().map(|export| {
                    let name = export.clone();
                    ComponentRef {
                        name: name.unwrap_or_else(|| default_export_name(&dir, &file.path)),
                        path: file.path.clone(),
                        export,
                    }
                }));
            }
        }
        Ok(components)
    }

    fn component_fields(
        &self,
        component: &ComponentRef,
        io: &dyn ProjectIo,
        config: Option<&SiteConfig>,
    ) -> Result<Option<ComponentFields>, String> {
        // Astro owns schemas only for .astro components. Framework islands
        // remain available in the insertion palette without being parsed as
        // Astro files.
        if !component.path.ends_with(".astro") {
            return Ok(None);
        }
        let Some(source) = io.read_text_file_optional(&component.path)? else {
            return Ok(Some(ComponentFields {
                fields: Vec::new(),
                diagnostics: vec![component_diagnostic(
                    "component-not-found",
                    format!("Component source not found: {}", component.path),
                )],
                ..ComponentFields::default()
            }));
        };
        let empty = SiteConfig::default();
        let config = config.unwrap_or(&empty);
        let context = AstroPropTypeContext {
            collections: config.collection_schemas.clone().unwrap_or_else(|| {
                config
                    .content
                    .iter()
                    .map(|entry| CollectionSchema {
                        name: entry.name.clone(),
                        fields: entry.fields.clone(),
                    })
                    .collect()
            }),
            editable_collections: Some(config.content.clone()),
            media_libraries: config.media_libraries.clone(),
        };
        let arena = Arena::default();
        let modules = Modules::new(&arena, io);
        let declared = component_props(&component.path, &modules);
        let defaults = modules.module(&component.path).map(PropDefaults::read);
        let mut fields: Vec<Field> = declared
            .props
            .iter()
            .filter(|prop| is_prop_name(&prop.name))
            .map(|prop| {
                let default = defaults.as_ref().map(|defaults| defaults.get(&prop.name));
                declared_field(prop, default.unwrap_or(PropDefault::Unknown), &context)
            })
            .collect();
        for data in &declared.data {
            for field in content_data_fields(data, Some(&context)) {
                if !fields.iter().any(|known| known.name == field.name) {
                    fields.push(field);
                }
            }
        }
        let name = &component.name;
        let mut diagnostics = Vec::new();
        if declared.invalid {
            diagnostics.push(component_diagnostic(
                "component-not-parsed",
                format!("{name} has a syntax error, so its props couldn't all be read."),
            ));
        } else if !declared.declared && source.contains("Astro.props") {
            diagnostics.push(component_diagnostic(
                "component-props-not-found",
                format!("{name} doesn't declare its props. Those it's given are edited as text."),
            ));
        }
        if !declared.unresolved.is_empty() {
            let names = declared.unresolved.join(", ");
            diagnostics.push(component_diagnostic(
                "component-type-not-found",
                format!("Types used by the props of {name} weren't found: {names}. Props with these types are edited as text."),
            ));
        }
        if declared.partial {
            diagnostics.push(component_diagnostic(
                "component-props-partial",
                format!("Part of the Props type of {name} couldn't be read. Props from it are only shown once they're used."),
            ));
        }
        let slots = parse_astro_slots(&source);
        Ok(Some(ComponentFields {
            fields,
            diagnostics,
            slots: Some(slots.named),
            has_default_slot: Some(slots.has_default),
            verbatim_content: false,
        }))
    }

    fn import_for(
        &self,
        component: &ComponentRef,
        document_path: &str,
        local: &str,
        io: &dyn ProjectIo,
    ) -> Option<String> {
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
        Some(match path.contains('\'') {
            true => format!("import {binding} from {};", Value::String(path)),
            false => format!("import {binding} from '{path}';"),
        })
    }

    fn imported_component(
        &self,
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
}

/// Reads `.astro/collections/*.schema.json` and the content config.
/// `None` when Astro hasn't generated anything for the site yet.
pub fn load_astro_derived_config(
    root: &str,
    io: &dyn ProjectIo,
) -> Result<Option<DerivedConfig>, String> {
    const SUFFIX: &str = ".schema.json";
    let Some(listed) =
        io.list_dir_files_optional(&format!("{root}/{GENERATED_SCHEMAS}"), &["json"])?
    else {
        return Ok(None);
    };
    let content_config = load_content_config(root, io)?;
    let mut schemas = BTreeMap::new();
    for file in listed {
        let Some(name) = file.name.strip_suffix(SUFFIX) else {
            continue;
        };
        let Some(source) = io.read_text_file_optional(&file.path)? else {
            continue;
        };
        let items = content_config
            .collections
            .get(name)
            .is_some_and(|source| matches!(source.location, Location::File { .. }));
        schemas.insert(name.to_string(), schema_fields(&source, items));
    }
    let config = build_astro_config(&schemas, &content_config);
    if config.content.is_empty() && config.collection_schemas.iter().flatten().next().is_none() {
        return Ok(None);
    }
    let diagnostics = config.diagnostics.clone().unwrap_or_default();
    Ok(Some(DerivedConfig {
        config,
        diagnostics,
    }))
}

const GENERATED_SCHEMAS: &str = ".astro/collections";

/// The site's own scripts, and the settings that say what an import means.
fn script_paths(root: &str) -> Vec<PathMatcher> {
    // `**/` needs at least one folder.
    ["src/", "src/**/"]
        .iter()
        .flat_map(|dir| {
            ["ts", "tsx", "mts", "js", "jsx", "mjs"]
                .map(|extension| PathMatcher::glob(format!("{root}/{dir}*.{extension}")))
        })
        .chain(
            ["tsconfig.json", "jsconfig.json"]
                .map(|name| PathMatcher::exact(format!("{root}/{name}"))),
        )
        .collect()
}

const CONFIG_EXTENSIONS: [&str; 5] = ["mjs", "ts", "js", "mts", "cjs"];

fn site_field(source: &str) -> Option<String> {
    js_string_field(source, "site")
}

fn frontmatter_slug(content: &str) -> Option<String> {
    scalar_frontmatter(content)?
        .into_iter()
        .find_map(|(name, value)| (name == "slug").then_some(value))
}

pub struct AstroAdapter;

pub static ASTRO_ADAPTER: AstroAdapter = AstroAdapter;

impl ProjectAdapter for AstroAdapter {
    fn kind(&self) -> ProjectType {
        ProjectType::Astro
    }

    fn default_media(&self) -> Vec<MediaEntry> {
        astro_media()
    }

    fn load_derived_config(
        &self,
        root: &str,
        io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String> {
        load_astro_derived_config(root, io)
    }

    fn body_syntax(&self, path: &str, _: &Arc<Shortcodes>) -> BodySyntax {
        // Braces are only text in its Markdown.
        BodySyntax::for_markdown(path, TemplateSyntax::NONE, None)
    }

    fn schema_sources(&self) -> Option<SchemaSources> {
        Some(SchemaSources {
            definitions: &CONTENT_CONFIGS,
            generated: GENERATED_SCHEMAS,
        })
    }

    fn invalidations(&self, root: &str, config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let mut schema_paths = vec![PathMatcher::prefix(format!("{root}/{GENERATED_SCHEMAS}/"))];
        // The content config can be in any source folder, and import from any
        // script of the site.
        schema_paths.extend(
            CONTENT_CONFIGS
                .iter()
                .map(|path| path.trim_start_matches("src/"))
                .chain(ASTRO_CONFIGS)
                .flat_map(|name| {
                    [format!("{root}/{name}"), format!("{root}/**/{name}")].map(PathMatcher::glob)
                }),
        );
        schema_paths.extend(script_paths(root));
        let mut rules = vec![
            InvalidationRule {
                paths: schema_paths,
                refresh: InvalidationScope::DerivedConfig,
            },
            InvalidationRule {
                paths: ASTRO_COMPONENT_BLOCKS
                    .component_dirs(root)
                    .into_iter()
                    .map(|dir| PathMatcher::prefix(format!("{dir}/")))
                    // Where the types of their props may come from.
                    .chain(script_paths(root))
                    .collect(),
                refresh: InvalidationScope::ComponentSchemas,
            },
        ];
        rules.extend(project_type_rules(root));
        let mut site_paths = vec![
            PathMatcher::exact(format!("{root}/package.json")),
            PathMatcher::exact(format!("{root}/public/CNAME")),
        ];
        site_paths.extend(
            CONFIG_EXTENSIONS
                .iter()
                .map(|extension| PathMatcher::exact(format!("{root}/astro.config.{extension}"))),
        );
        rules.push(InvalidationRule {
            paths: site_paths,
            refresh: InvalidationScope::SiteUrl,
        });
        if let Some(config) = config {
            for library in config.media_libraries.iter().flatten() {
                rules.push(InvalidationRule {
                    paths: vec![PathMatcher::prefix(format!("{root}/{}/", library.base))],
                    refresh: InvalidationScope::MediaLibraries,
                });
            }
            for data_file in config
                .content
                .iter()
                .filter_map(|entry| entry.data_file.as_ref())
            {
                rules.push(InvalidationRule {
                    paths: vec![PathMatcher::exact(format!("{root}/{}", data_file.path))],
                    refresh: InvalidationScope::DataDocuments,
                });
            }
        }
        rules
    }

    fn route_for_file(&self, _root: &str, path: &str, content: &str) -> Option<FileRoute> {
        const MARKER: &str = "/src/pages/";
        static EXTENSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.[^/.]+$").unwrap());
        static COLLECTION: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"/src/(?:content/)?([^/]+)/([^/]+)\.(?:md|mdx|markdown)$").unwrap()
        });
        if let Some(index) = path.find(MARKER) {
            let mut rel = EXTENSION
                .replace(&path[index + MARKER.len()..], "")
                .into_owned();
            if rel.contains('[') {
                return None;
            }
            if rel == "index" || rel.ends_with("/index") {
                rel.truncate(rel.len() - "index".len());
            }
            let route = format!("/{rel}");
            let route = match route.strip_suffix('/') {
                Some(trimmed) if route.len() > 1 => trimmed.to_string(),
                _ => route,
            };
            return Some(FileRoute {
                route,
                certain: true,
            });
        }
        let captures = COLLECTION.captures(path)?;
        let (name, file) = (&captures[1], &captures[2]);
        if [
            "pages",
            "components",
            "layouts",
            "assets",
            "styles",
            "content",
        ]
        .contains(&name)
        {
            return None;
        }
        let slug = frontmatter_slug(content);
        Some(FileRoute {
            route: format!("/{name}/{}", slug.as_deref().unwrap_or(file)),
            certain: false,
        })
    }

    fn site_url_sources(&self, root: &str) -> Vec<SiteUrlSource> {
        CONFIG_EXTENSIONS
            .iter()
            .map(|extension| SiteUrlSource {
                path: format!("{root}/astro.config.{extension}"),
                extract: site_field,
            })
            .collect()
    }

    fn dev_server(&self, root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
        Ok(astro_server(root, io))
    }

    fn output_paths(&self, root: &str, io: &dyn ProjectIo) -> Vec<String> {
        astro_output(root, io)
    }

    fn watch_ignores(&self) -> Vec<IgnoreRule> {
        // The dev server rewrites most of it all the time. The schemas are
        // committed for the mobile app, which can't generate them.
        vec![IgnoreRule {
            path: ".astro".into(),
            except: vec![GENERATED_SCHEMAS.into()],
        }]
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            derives_collections: true,
            component_blocks: Some(&ASTRO_COMPONENT_BLOCKS),
            entry_ids: Some(&PATH_ENTRY_IDS),
        }
    }
}
