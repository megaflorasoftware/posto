//! The Astro adapter: derived config from generated collection schemas,
//! component blocks from `.astro` props, and page routes.

use crate::astro::collections::{astro_media, build_astro_config};
use crate::astro::content_config::{ContentConfig, Location};
use crate::astro::json_schema::schema_fields;
use crate::astro::scan::scan_content_config;
use crate::jsext::js_pattern;
use crate::mdx::mdx::{
    component_name_from_file, parse_astro_exported_type, parse_astro_props, parse_astro_props_type,
    parse_astro_slots, relative_import_path, resolve_import_path, AstroPropDef,
};
use crate::mdx::prop_fields::{astro_prop_field, AstroPropTypeContext};
use crate::pagescms::frontmatter_scalars::scalar_frontmatter;
use crate::project::adapter::{
    Capabilities, ComponentFields, ComponentRef, ComponentSchemaSource, DerivedConfig, FileRoute,
    IgnoreRule, InvalidationRule, InvalidationScope, PathMatcher, ProjectAdapter, SiteUrlSource,
};
use crate::project::detect::ProjectType;
use crate::project::entry_ids::PATH_ENTRY_IDS;
use crate::project::generic::project_type_rules;
use crate::types::{
    CollectionSchema, Diagnostic, Field, FieldOptions, MediaEntry, ProjectIo, SiteConfig,
};
use regex::Regex;
use std::collections::BTreeMap;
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

/// Where Astro looks for the content config, in its order.
const CONTENT_CONFIGS: [&str; 8] = [
    "src/content.config.mjs",
    "src/content.config.js",
    "src/content.config.mts",
    "src/content.config.ts",
    "src/content/config.mjs",
    "src/content/config.js",
    "src/content/config.mts",
    "src/content/config.ts",
];

/// What the site's content config says. This is where a source that knows
/// more than its text, such as running it, comes first.
fn load_content_config(root: &str, io: &dyn ProjectIo) -> Result<ContentConfig, String> {
    for path in CONTENT_CONFIGS {
        if let Some(source) = io.read_text_file_optional(&format!("{root}/{path}"))? {
            return Ok(scan_content_config(&source));
        }
    }
    Ok(ContentConfig::default())
}

/// Reads `.astro/collections/*.schema.json` and the content config.
/// `None` when Astro hasn't generated anything for the site yet.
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

const CONFIG_EXTENSIONS: [&str; 5] = ["mjs", "ts", "js", "mts", "cjs"];

/// `(?:^|[\s,{(])site\s*:\s*(['"`])([^'"`]+)\1` with the `m` flag, the
/// backreference spelled out per quote.
fn site_field(source: &str) -> Option<String> {
    static SITE_FIELD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&js_pattern(
            r#"(?m)(?:^|[\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF},{(])site{s}*:{s}*(?:'([^'"`]+)'|"([^'"`]+)"|`([^'"`]+)`)"#,
        ))
        .unwrap()
    });
    let captures = SITE_FIELD.captures(source)?;
    (1..=3)
        .find_map(|group| captures.get(group))
        .map(|site| site.as_str().to_string())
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

    fn invalidations(&self, root: &str, config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let mut schema_paths = vec![PathMatcher::prefix(format!("{root}/.astro/collections/"))];
        schema_paths
            .extend(CONTENT_CONFIGS.map(|path| PathMatcher::exact(format!("{root}/{path}"))));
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

    fn watch_ignores(&self) -> Vec<IgnoreRule> {
        vec![IgnoreRule {
            prefix: Some(".astro/".into()),
            glob: None,
            except_prefixes: Some(vec![".astro/collections/".into()]),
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
