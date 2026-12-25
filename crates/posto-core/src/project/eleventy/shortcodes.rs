//! An Eleventy site's own shortcodes, with the parameters of the functions that
//! its config adds them with. Those that a package adds, or that are named while
//! the config runs, aren't found.

use crate::body_syntax::TemplateSyntax;
use crate::js::ast::Parameter;
use crate::js::JsValue;
use crate::project::adapter::{ComponentFields, ComponentRef, ComponentSchemaSource};
use crate::project::detect::{marker_paths, ProjectEvidence};
use crate::project::js_config::{added_shortcodes, AddedShortcode};
use crate::shortcodes::{Content, TagForm};
use crate::types::{Field, Label, PathKind, ProjectIo, SiteConfig};
use serde_json::json;

pub(super) struct EleventyShortcodes;

pub(super) static ELEVENTY_SHORTCODES: EleventyShortcodes = EleventyShortcodes;

/// Parameters are given by their position. The function's names for them say
/// what they are.
fn field((at, (name, default)): (usize, Parameter)) -> Field {
    let kind = match &default {
        Some(JsValue::Bool(_)) => "boolean",
        Some(JsValue::Number(_)) => "number",
        _ => "string",
    };
    let mut field = Field {
        name: at.to_string(),
        kind: kind.into(),
        label: Some(Label::Text(
            name.unwrap_or_else(|| format!("Parameter {}", at + 1)),
        )),
        ..Field::default()
    };
    if let Some(JsValue::Bool(default)) = default {
        field.default = Some(json!(default));
        // Whatever comes after it moves up if it's left out.
        field.options.mdx_explicit = Some(true);
    }
    field
}

impl ComponentSchemaSource for EleventyShortcodes {
    fn form(&self) -> TagForm {
        TagForm::Tag
    }

    fn list_components(&self, root: &str, io: &dyn ProjectIo) -> Result<Vec<ComponentRef>, String> {
        let paths = marker_paths(ProjectEvidence::EleventyConfig).into_iter();
        let mut paths = paths.map(|name| format!("{root}/{name}"));
        let config = paths.find(|path| io.path_exists(path, Some(PathKind::File)) == Ok(true));
        let Some(config) = config else {
            return Ok(Vec::new());
        };
        let mut components: Vec<ComponentRef> = Vec::new();
        for AddedShortcode { name, .. } in added_shortcodes(&config, io) {
            if !components.iter().any(|known| known.name == name) {
                components.push(ComponentRef {
                    name,
                    path: config.clone(),
                    export: None,
                });
            }
        }
        Ok(components)
    }

    fn component_fields(
        &self,
        component: &ComponentRef,
        io: &dyn ProjectIo,
        _: Option<&SiteConfig>,
    ) -> Result<Option<ComponentFields>, String> {
        let mut added = added_shortcodes(&component.path, io).into_iter();
        let Some(shortcode) = added.find(|added| added.name == component.name) else {
            return Ok(None);
        };
        // The first one is what's between the tags. It's Markdown before the
        // rest of the page is, unless its name says otherwise.
        let parameters = shortcode.parameters.into_iter();
        let parameters = parameters.skip(usize::from(shortcode.paired));
        let is_code = TemplateSyntax::ELEVENTY
            .verbatim
            .contains(&&*shortcode.name);
        let content = match shortcode.paired {
            false => Content::None,
            true if is_code => Content::Verbatim,
            true => Content::Markdown,
        };
        let fields = parameters.enumerate().map(field).collect();
        Ok(Some(ComponentFields::of_shortcode(fields, content)))
    }
}
