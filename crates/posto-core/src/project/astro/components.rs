//! The components that an Astro site's MDX can have, with their props as
//! fields.

use super::config_source::source_folder;
use crate::js::ast::{Arena, Import};
use crate::js::modules::Modules;
use crate::js::JsValue;
use crate::mdx::{
    astro_prop_field, component_props, content_data_fields, is_prop_name, parse_astro_slots,
    AstroPropTypeContext, PropDef, PropDefault, PropDefaults,
};
use crate::project::adapter::{ComponentFields, ComponentRef, ComponentSchemaSource};
use crate::project::js_components::{components_in, import_statement, imported_component};
use crate::shortcodes::TagForm;
use crate::types::{CollectionSchema, Diagnostic, Field, FieldOptions, ProjectIo, SiteConfig};
use serde_json::Value;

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

/// Where a site's components are, by convention.
fn component_dirs(root: &str, io: &dyn ProjectIo) -> Vec<String> {
    let own = source_folder(root, io)
        .filter(|folder| !folder.is_empty())
        .map(|folder| format!("{root}/{folder}/components"));
    own.into_iter()
        .chain([format!("{root}/components")])
        .collect()
}

impl ComponentSchemaSource for AstroComponentBlocks {
    fn form(&self) -> TagForm {
        TagForm::Jsx
    }

    fn list_components(&self, root: &str, io: &dyn ProjectIo) -> Result<Vec<ComponentRef>, String> {
        let mut components = Vec::new();
        for dir in component_dirs(root, io) {
            let types = ["astro", "tsx", "jsx", "vue", "svelte"];
            components.extend(components_in(&dir, &types, io)?);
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
                        files: None,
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
        Some(import_statement(component, document_path, local, io))
    }

    fn imported_component(
        &self,
        document_path: &str,
        import: &Import,
        io: &dyn ProjectIo,
    ) -> Option<ComponentRef> {
        imported_component(document_path, import, io)
    }
}
