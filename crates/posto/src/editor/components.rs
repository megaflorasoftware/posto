//! Components in the body: reading what they take, and inserting them.

use super::body::BodyEditor;
use crate::rich_text::AddComponent;
use crate::ui::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::*;
use posto_backend::NativeIo;
use posto_core::mdx::import_bindings;
use posto_core::project::adapter::{ComponentFields, ComponentRef, ComponentSchemaSource};
use posto_core::shortcodes::{inline_tags, TagForm};
use posto_core::SiteConfig;
use posto_engine::spotlight::SpotlightItem;
use posto_richtext::commands::{Command, Content, InsertOptions};
use serde_json::{json, Value};
use std::collections::HashMap;

/// The schemas of the components these statements import. Blocks.
pub fn load_components(
    source: &dyn ComponentSchemaSource,
    document_path: &str,
    imports: &[String],
    config: &SiteConfig,
) -> HashMap<String, ComponentFields> {
    let mut components = HashMap::new();
    for import in imports
        .iter()
        .flat_map(|statement| import_bindings(statement))
    {
        let component = source.imported_component(document_path, &import, &NativeIo);
        let Some(component) = component else {
            continue;
        };
        // One broken import doesn't hide the schemas of the rest.
        if let Ok(Some(fields)) = source.component_fields(&component, &NativeIo, Some(config)) {
            components.insert(import.local, fields);
        }
    }
    components
}

/// What to say when a component's props aren't all known.
pub fn unknown_fields(schema: Option<&ComponentFields>) -> Option<SharedString> {
    let Some(schema) = schema else {
        return Some(
            "We're not sure what the fields for this component should be. \
             If you're a developer, add a type definition to this component."
                .into(),
        );
    };
    let reasons = schema.diagnostics.iter().map(|reason| &*reason.message);
    let reasons = reasons.collect::<Vec<_>>().join("\n\n");
    (!reasons.is_empty()).then(|| reasons.into())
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

    /// Inserts a component where the caret is, adding its import when the
    /// document lacks one.
    fn insert_component(
        &mut self,
        component: &ComponentRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((name, form)) = self.import_component(component, cx) else {
            return;
        };
        let content = if self.inserts_inline(cx) {
            let schema = self.host.components().get(&name).cloned();
            let schema = schema.as_ref();
            let verbatim = schema.is_some_and(|schema| schema.verbatim_content);
            let markdown = schema.is_some_and(|schema| schema.has_default_slot == Some(true));
            let tags = inline_tags(&name, form, verbatim || markdown);
            let tag = |source: String| json!({"type": "mdxRawInline", "attrs": {"source": source}});
            tags.into_iter().map(tag).collect()
        } else {
            self.new_component(&name, form)
        };
        self.insert(content, window, cx);
    }

    /// The name for a component here, once it's imported, and how it's written.
    fn import_component(
        &mut self,
        component: &ComponentRef,
        cx: &App,
    ) -> Option<(String, TagForm)> {
        let source = self.component_source(cx)?;
        let doc = self.rich.read(cx).state().doc.clone();
        let name = self
            .imports
            .add_component(component, source, &self.path, &doc, &NativeIo);
        Some((name, source.form()))
    }

    /// An empty component as a block, with a section for each of its slots.
    fn new_component(&self, name: &str, form: TagForm) -> Value {
        let empty = |slot: Option<&str>| {
            json!({
                "type": "mdxSlot",
                "attrs": {"slot": slot},
                "content": [{"type": "paragraph"}]
            })
        };
        let schema = self.host.components().get(name).cloned();
        // Until its source has been read, assume it takes children. The
        // editor matches the sections to the component once it has.
        let slots = match &schema {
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
        let mut attrs = json!({"name": name, "props": [], "propsSource": "", "raw": null});
        if form != TagForm::Jsx {
            attrs["form"] = json!(form);
        }
        if schema.is_some_and(|schema| schema.verbatim_content) {
            attrs["content"] = json!("");
        }
        json!({"type": "mdxComponent", "attrs": attrs, "content": slots})
    }

    /// Adds a component at a place in the page, or asks which one first.
    pub(super) fn add_component(
        &mut self,
        add: &AddComponent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(component) = &add.component else {
            self.pick(Some(add.clone()), window, cx);
            return;
        };
        let Some((name, form)) = self.import_component(component, cx) else {
            return;
        };
        let Ok(node) = serde_json::from_value(self.new_component(&name, form)) else {
            return;
        };
        self.rich.update(cx, |rich, cx| {
            rich.add_component(add.range.clone(), node, window, cx)
        });
    }

    pub(super) fn pick_component(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick(None, window, cx);
    }

    /// Lists the site's components, to insert at the caret or in a place.
    fn pick(&mut self, add: Option<AddComponent>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.component_source(cx) else {
            return;
        };
        let root = self.site.read(cx).root();
        let listed = cx.background_executor().spawn({
            let root = root.clone();
            async move { source.list_components(&root, &NativeIo).unwrap_or_default() }
        });
        let nothing = match source.form() {
            TagForm::Jsx => "No components found in the site's components folder",
            _ => "No shortcodes found in the site",
        };
        let html = || SpotlightItem {
            id: "html".to_string(),
            label: "HTML".to_string(),
            description: "Custom HTML element".to_string(),
            target: None,
        };
        let usage = self.host.usage();
        // What's usual there comes first.
        let usual = add.as_ref().and_then(|add| add.inside.as_deref());
        let usual_in = usual.map(str::to_string);
        let usual = usual.map_or(Vec::new(), |inside| usage.of_name(inside));
        let first = add.is_none().then(html).into_iter().collect();
        let has_html = add.is_none();
        let framework = self.site.read(cx).data.info.kind.framework();
        let this = cx.weak_entity();
        // It opens at once, with a spinner until the components are listed.
        let palette = Palette::build("Search components…", nothing.to_string(), first, {
            move |component: &Option<ComponentRef>, window, cx| {
                this.update(cx, |this, cx| match component {
                    Some(component) if add.is_some() => {
                        let place = add.clone().map(|add| AddComponent {
                            component: Some(component.clone()),
                            ..add
                        });
                        if let Some(place) = place {
                            this.add_component(&place, window, cx);
                        }
                    }
                    Some(component) => this.insert_component(component, window, cx),
                    None => this.insert_html(window, cx),
                })
                .ok();
            }
        })
        .icon(|component| match component {
            Some(_) => IconName::Blocks,
            None => IconName::CodeXml,
        })
        .loading()
        .open(window, cx);
        let palette = palette.downgrade();
        cx.spawn(async move |_, cx| {
            let mut components = listed.await;
            let rank = |component: &ComponentRef| {
                let same = |known: &ComponentRef| known.path == component.path;
                usual.iter().position(same).unwrap_or(usize::MAX)
            };
            components.sort_by_key(|component| rank(component));
            let items = components.into_iter().map(|component| {
                let path = component.path.strip_prefix(&root);
                let path = path.unwrap_or(&component.path).trim_start_matches('/');
                let description = match (path, framework) {
                    ("", Some(framework)) => format!("Comes with {framework}"),
                    (path, _) => path.to_string(),
                };
                let holds = usage.of(&component);
                let holds: Vec<_> = holds.iter().take(2).map(|holds| &*holds.name).collect();
                let description = match &usual_in {
                    Some(inside) if rank(&component) != usize::MAX => {
                        format!("Often in {inside} · {description}")
                    }
                    _ if !holds.is_empty() => {
                        format!("Holds {} · {description}", holds.join(", "))
                    }
                    _ => description,
                };
                SpotlightItem {
                    id: format!("{}#{}", component.path, component.name),
                    label: component.name.clone(),
                    description,
                    target: Some(component),
                }
            });
            let items = has_html.then(html).into_iter().chain(items).collect();
            palette
                .update(cx, |palette, cx| palette.set_items(items, cx))
                .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{load_components, unknown_fields, SiteConfig};
    use posto_backend::paths::PathExt as _;
    use posto_core::project::astro::ASTRO_COMPONENT_BLOCKS;

    #[test]
    fn a_components_unread_props_are_explained() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, script: &str| {
            let source = format!("---\n{script}\n---\n<slot />");
            std::fs::write(dir.path().join(name), source).unwrap();
        };
        write("Known.astro", "type Props = { title: string };");
        write("Plain.astro", "");
        write(
            "Card.astro",
            "import type { Size } from 'ui';\ntype Props = { size: Size };",
        );
        let imports = ["Known", "Plain", "Card", "Gone"]
            .map(|name| format!("import {name} from './{name}.astro';"));
        let components = load_components(
            &ASTRO_COMPONENT_BLOCKS,
            &dir.path().join("post.mdx").to_text(),
            &imports,
            &SiteConfig::default(),
        );
        let said = |name| unknown_fields(components.get(name));
        assert_eq!([said("Known"), said("Plain")], [None, None]);
        let card = said("Card").unwrap();
        assert!(
            card.contains("props of Card weren't found: Size."),
            "{card}"
        );
        assert!(said("Gone").unwrap().starts_with("We're not sure"));
    }
}
