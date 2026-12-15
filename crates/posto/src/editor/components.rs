//! Components in the body: reading what they take, and inserting them.

use super::body::BodyEditor;
use crate::ui::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::*;
use posto_backend::NativeIo;
use posto_core::mdx::{import_info, resolve_import_path};
use posto_core::project::adapter::{ComponentFields, ComponentRef, ComponentSchemaSource};
use posto_core::PagesConfig;
use posto_engine::spotlight::SpotlightItem;
use posto_richtext::commands::{Command, Content, InsertOptions};
use serde_json::{json, Value};
use std::collections::HashMap;

/// The schemas of the components these statements import. Blocks.
pub fn load_components(
    source: &dyn ComponentSchemaSource,
    document_path: &str,
    imports: &[String],
    config: &PagesConfig,
) -> HashMap<String, ComponentFields> {
    let mut components = HashMap::new();
    for statement in imports {
        let import = import_info(statement);
        let (Some(name), Some(spec)) = (import.names.first(), &import.spec) else {
            continue;
        };
        let Some(path) = resolve_import_path(document_path, spec) else {
            continue;
        };
        let component = ComponentRef {
            name: name.clone(),
            path,
        };
        // One broken import doesn't hide the schemas of the rest.
        if let Ok(Some(fields)) = source.component_fields(&component, &NativeIo, Some(config)) {
            for name in import.names {
                components.insert(name, fields.clone());
            }
        }
    }
    components
}

impl BodyEditor {
    /// Whether the caret is inside written text, where an insertion has to be
    /// inline. An empty paragraph is replaced by a block instead.
    fn inserts_inline(&self, cx: &App) -> bool {
        let state = self.rich.read(cx).state();
        state
            .doc
            .resolve(state.selection.from())
            .is_ok_and(|position| {
                let parent = position.parent();
                parent.is_textblock() && parent.content_size() > 0
            })
    }

    pub(super) fn insert(&mut self, content: Value, window: &mut Window, cx: &mut Context<Self>) {
        let insert = Command::InsertContent {
            content: Content::Json(content),
            options: InsertOptions {
                update_selection: true,
            },
        };
        self.run(&[Command::Focus { pos: None }, insert], window, cx);
    }

    pub(super) fn insert_html(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let content = match self.inserts_inline(cx) {
            true => json!({"type": "htmlInline", "attrs": {"source": "<span></span>"}}),
            false => json!({"type": "htmlBlock", "attrs": {"source": "<div>\n</div>"}}),
        };
        self.insert(content, window, cx);
    }

    /// Inserts a component, adding its import when the document lacks one.
    fn insert_component(
        &mut self,
        component: &ComponentRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.component_source(cx) else {
            return;
        };
        let name = component.name.as_str();
        self.imports
            .add(source.import_for(component, &self.path), name);
        let content = if self.inserts_inline(cx) {
            json!({"type": "mdxRawInline", "attrs": {"source": format!("<{name} />")}})
        } else {
            let empty = |slot: Option<&str>| {
                json!({
                    "type": "mdxSlot",
                    "attrs": {"slot": slot},
                    "content": [{"type": "paragraph"}]
                })
            };
            // Until its source has been read, assume it takes children. The
            // editor matches the sections to the component once it has.
            let slots = match self.host.components().get(name) {
                Some(schema) => {
                    let default = schema
                        .has_default_slot
                        .unwrap_or(false)
                        .then(|| empty(None));
                    let named = schema.slots.iter().flatten().map(|slot| empty(Some(slot)));
                    default.into_iter().chain(named).collect()
                }
                None => vec![empty(None)],
            };
            json!({
                "type": "mdxComponent",
                "attrs": {"name": name, "props": [], "propsSource": "", "raw": null},
                "content": slots
            })
        };
        self.insert(content, window, cx);
    }

    pub(super) fn pick_component(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.component_source(cx) else {
            return;
        };
        let root = self.site.read(cx).root();
        let listed = cx.background_executor().spawn({
            let root = root.clone();
            async move { source.list_components(&root, &NativeIo).unwrap_or_default() }
        });
        let nothing = format!(
            "No components found in {}",
            source.component_dirs(&root).join(", ")
        );
        cx.spawn_in(window, async move |this, cx| {
            let components = listed.await;
            this.update_in(cx, |_, window, cx| {
                let html = SpotlightItem {
                    id: "html".to_string(),
                    label: "HTML".to_string(),
                    description: "Custom HTML element".to_string(),
                    target: None,
                };
                let items = components.into_iter().map(|component| {
                    let path = component
                        .path
                        .strip_prefix(&root)
                        .unwrap_or(&component.path);
                    SpotlightItem {
                        id: component.path.clone(),
                        label: component.name.clone(),
                        description: path.trim_start_matches('/').to_string(),
                        target: Some(component),
                    }
                });
                let this = cx.weak_entity();
                Palette::open(
                    "Search components…",
                    nothing,
                    std::iter::once(html).chain(items).collect(),
                    |component| match component {
                        Some(_) => IconName::Blocks,
                        None => IconName::CodeXml,
                    },
                    move |component, window, cx| {
                        this.update(cx, |this, cx| match component {
                            Some(component) => this.insert_component(component, window, cx),
                            None => this.insert_html(window, cx),
                        })
                        .ok();
                    },
                    window,
                    cx,
                );
            })
            .ok();
        })
        .detach();
    }
}
