//! Components in the body: reading what they take, and inserting them.

use super::body::BodyEditor;
use crate::rich_text::components::Spot;
use crate::rich_text::{AddComponent, NodeId};
use crate::ui::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::*;
use posto_backend::NativeIo;
use posto_core::project::adapter::ComponentRef;
use posto_core::shortcodes::TagForm;
use posto_engine::body::components;
use posto_engine::spotlight::SpotlightItem;
use posto_richtext::commands::{Command, Content, InsertOptions};
use serde_json::Value;

impl BodyEditor {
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
        let content = components::new_html(self.inserts_inline(cx));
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
        let known = self.host.components();
        let schema = known.get(&name);
        let content = match self.inserts_inline(cx) {
            true => components::new_inline(&name, form, schema),
            false => components::new_block(&name, form, schema),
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

    fn inserts_inline(&self, cx: &App) -> bool {
        components::inserts_inline(self.rich.read(cx).state())
    }

    /// Adds a component at a place in the page.
    pub(super) fn add_component(
        &mut self,
        add: &AddComponent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((name, form)) = self.import_component(&add.component, cx) else {
            return;
        };
        let known = self.host.components();
        let node = components::new_block(&name, form, known.get(&name));
        let Ok(node) = serde_json::from_value(node) else {
            return;
        };
        self.rich.update(cx, |rich, cx| {
            rich.add_component(add.range.clone(), node, window, cx)
        });
    }

    pub(super) fn pick_component(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick(None, None, window, cx);
    }

    /// Lists the site's components, to insert at the caret or beside or in one
    /// that's there.
    pub(super) fn pick(
        &mut self,
        place: Option<(NodeId, Spot)>,
        inside: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        let inside = inside.map(str::to_string);
        let first = place.is_none().then(html).into_iter().collect();
        let has_html = place.is_none();
        let framework = self.site.read(cx).data.info.kind.framework();
        let this = cx.weak_entity();
        // It opens at once, with a spinner until the components are listed.
        let palette = Palette::build("Search components…", nothing.to_string(), first, {
            move |component: &Option<ComponentRef>, window, cx| {
                this.update(cx, |this, cx| match (component, place) {
                    // Where that is by now.
                    (Some(component), Some((id, spot))) => this.rich.update(cx, |rich, cx| {
                        rich.add_beside(id, spot, Some(component.clone()), cx)
                    }),
                    (Some(component), None) => this.insert_component(component, window, cx),
                    (None, _) => this.insert_html(window, cx),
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
            let inside = inside.as_deref();
            let choices = components::choices(listed.await, &root, framework, &usage, inside);
            let items = choices.into_iter().map(|choice| SpotlightItem {
                id: format!("{}#{}", choice.component.path, choice.component.name),
                label: choice.component.name.clone(),
                description: choice.description,
                target: Some(choice.component),
            });
            let items = has_html.then(html).into_iter().chain(items).collect();
            palette
                .update(cx, |palette, cx| palette.set_items(items, cx))
                .ok();
        })
        .detach();
    }
}
