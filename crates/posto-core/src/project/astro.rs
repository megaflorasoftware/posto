//! The Astro adapter: derived config from generated collection schemas,
//! component blocks from `.astro` props, and page routes.

use crate::astro::collections::{
    astro_media, build_astro_config, parse_collection_schema, parse_loader_config, LoaderConfig,
};
use crate::jsext::js_pattern;
use crate::mdx::mdx::{
    component_name_from_file, parse_astro_exported_type, parse_astro_props, parse_astro_props_type,
    parse_astro_slots, relative_import_path, resolve_import_path, AstroPropDef,
};
use crate::mdx::prop_fields::{astro_prop_field, AstroPropTypeContext};
use crate::pagescms::frontmatter_scalars::scalar_frontmatter;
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
use crate::types::{
    CollectionSchema, Diagnostic, Field, FieldOptions, MediaEntry, ProjectIo, SiteConfig,
};
use regex::Regex;
use std::sync::LazyLock;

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

static TYPE_IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&js_pattern(
        r#"import{s}+(type{s}+)?\{((?s:.)*?)\}{s}+from{s}+["']([^"']+)["']"#,
    ))
    .unwrap()
});
static IMPORTABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\.(?:astro|tsx?|jsx?)$").unwrap());
static IMPORT_MEMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&js_pattern(r"^(?:type{s}+)?({w}+)(?:{s}+as{s}+({w}+))?$")).unwrap()
});

/// Types imported from sibling components, by local name, for resolving
/// `import type { X } from './Other.astro'` in props.
fn imported_types(
    component: &ComponentRef,
    source: &str,
    io: &dyn ProjectIo,
) -> Result<Vec<(String, String)>, String> {
    let mut types: Vec<(String, String)> = Vec::new();
    for statement in TYPE_IMPORT.captures_iter(source) {
        let type_only = statement.get(1).is_some();
        let spec = &statement[3];
        if !spec.starts_with('.') || !IMPORTABLE.is_match(spec) {
            continue;
        }
        let Some(imported_path) = resolve_import_path(&component.path, spec) else {
            continue;
        };
        let Some(imported_source) = io.read_text_file_optional(&imported_path)? else {
            continue;
        };
        for raw in statement[2].split(',') {
            let member = crate::jsext::js_trim(raw);
            if !type_only && !member.starts_with("type ") {
                continue;
            }
            let Some(names) = IMPORT_MEMBER.captures(member) else {
                continue;
            };
            let Some(resolved) = parse_astro_exported_type(&imported_source, &names[1]) else {
                continue;
            };
            let local = names
                .get(2)
                .unwrap_or_else(|| names.get(1).expect("group 1 always matches"))
                .as_str();
            match types.iter_mut().find(|(name, _)| name == local) {
                Some(existing) => existing.1 = resolved,
                None => types.push((local.to_string(), resolved)),
            }
        }
    }
    Ok(types)
}

impl ComponentSchemaSource for AstroComponentBlocks {
    fn component_dirs(&self, root: &str) -> Vec<String> {
        vec![
            format!("{root}/src/components"),
            format!("{root}/components"),
        ]
    }

    fn list_components(&self, root: &str, io: &dyn ProjectIo) -> Result<Vec<ComponentRef>, String> {
        let mut components = Vec::new();
        for dir in self.component_dirs(root) {
            let listed =
                io.list_dir_files_optional(&dir, &["astro", "tsx", "jsx", "vue", "svelte"])?;
            for file in listed.unwrap_or_default() {
                components.push(ComponentRef {
                    name: component_name_from_file(&file.name),
                    path: file.path,
                });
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
                slots: None,
                has_default_slot: None,
            }));
        };
        let imported = imported_types(component, &source, io)?;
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
        let definitions = parse_astro_props(&source, &imported);
        let mut fields: Vec<Field> = definitions
            .iter()
            .map(|definition| {
                let mut field =
                    astro_prop_field(definition, Some(&context)).unwrap_or_else(|| Field {
                        name: definition.name.clone(),
                        kind: "text".into(),
                        required: Some(!definition.optional),
                        options: FieldOptions {
                            mdx_raw_type: Some(definition.kind.clone()),
                            ..FieldOptions::default()
                        },
                        ..Field::default()
                    });
                field.options.mdx_declared_type = Some(definition.kind.clone());
                field
            })
            .collect();
        let props_type = parse_astro_props_type(&source, &imported);
        if let Some(props_type) = &props_type {
            let whole = AstroPropDef {
                name: "Props".into(),
                kind: props_type.clone(),
                optional: false,
            };
            let nested = astro_prop_field(&whole, Some(&context))
                .filter(|field| field.kind == "object")
                .and_then(|field| field.fields)
                .unwrap_or_default();
            for field in nested {
                if !fields.iter().any(|candidate| candidate.name == field.name) {
                    fields.push(field);
                }
            }
        }
        let slots = parse_astro_slots(&source);
        let diagnostics = if definitions.is_empty() && props_type.is_none() {
            vec![component_diagnostic(
                "component-props-not-found",
                format!(
                    "Props interface not found in {}; existing props remain editable as text.",
                    component.path
                ),
            )]
        } else {
            Vec::new()
        };
        Ok(Some(ComponentFields {
            fields,
            diagnostics,
            slots: Some(slots.named),
            has_default_slot: Some(slots.has_default),
        }))
    }

    fn import_for(&self, component: &ComponentRef, document_path: &str) -> String {
        format!(
            "import {} from '{}';",
            component.name,
            relative_import_path(document_path, &component.path)
        )
    }
}

/// Reads `.astro/collections/*.schema.json` and the content config.
/// `None` when the site has no generated schemas yet.
pub fn load_astro_derived_config(
    root: &str,
    io: &dyn ProjectIo,
) -> Result<Option<DerivedConfig>, String> {
    const SUFFIX: &str = ".schema.json";
    let Some(listed) =
        io.list_dir_files_optional(&format!("{root}/.astro/collections"), &["json"])?
    else {
        return Ok(None);
    };
    let mut collections = Vec::new();
    for file in listed {
        let Some(name) = file.name.strip_suffix(SUFFIX) else {
            continue;
        };
        let Some(source) = io.read_text_file_optional(&file.path)? else {
            continue;
        };
        if let Some(fields) =
            parse_collection_schema(name, &source).filter(|fields| !fields.is_empty())
        {
            collections.push(CollectionSchema {
                name: name.to_string(),
                fields,
            });
        }
    }
    if collections.is_empty() {
        return Ok(None);
    }
    let mut scanned = LoaderConfig::default();
    for path in ["src/content.config.ts", "src/content/config.ts"] {
        if let Some(source) = io.read_text_file_optional(&format!("{root}/{path}"))? {
            scanned = parse_loader_config(&source);
            break;
        }
    }
    let config = build_astro_config(&collections, &scanned.loaders, &scanned.diagnostics);
    let diagnostics = config.diagnostics.clone().unwrap_or_default();
    Ok(Some(DerivedConfig {
        config,
        diagnostics,
    }))
}

const GENERATED_SCHEMAS: &str = ".astro/collections";

static CONTENT_CONFIGS: [&str; 8] = [
    "src/content.config.ts",
    "src/content.config.mts",
    "src/content.config.js",
    "src/content.config.mjs",
    "src/content/config.ts",
    "src/content/config.mts",
    "src/content/config.js",
    "src/content/config.mjs",
];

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

    fn schema_sources(&self) -> Option<SchemaSources> {
        Some(SchemaSources {
            definitions: &CONTENT_CONFIGS,
            generated: GENERATED_SCHEMAS,
        })
    }

    fn invalidations(&self, root: &str, config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let mut rules = vec![
            InvalidationRule {
                paths: vec![
                    PathMatcher::prefix(format!("{root}/.astro/collections/")),
                    PathMatcher::exact(format!("{root}/src/content.config.ts")),
                    PathMatcher::exact(format!("{root}/src/content/config.ts")),
                ],
                refresh: InvalidationScope::DerivedConfig,
            },
            InvalidationRule {
                paths: ASTRO_COMPONENT_BLOCKS
                    .component_dirs(root)
                    .into_iter()
                    .map(|dir| PathMatcher::prefix(format!("{dir}/")))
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
            data_documents: true,
            component_blocks: Some(&ASTRO_COMPONENT_BLOCKS),
            entry_ids: Some(&PATH_ENTRY_IDS),
        }
    }
}
