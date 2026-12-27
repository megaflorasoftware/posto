//! What the body editor can't know from the document alone: where images
//! are, and which props its components take.

use super::body::{BodyEditor, BodyEvent};
use super::components::unknown_fields;
use super::facts::read_facts;
use super::props::{unparsed_props, ChipEvent, ChipForm, DocumentContext, PropsEvent, PropsForm};
use super::slash::slash_items;
use super::usage::Usage;
use crate::form::FormLayout;
use crate::media::MediaIndex;
use crate::rich_text::components::Facts;
use crate::rich_text::{NodeHost, NodeId, NodeRef, SlashItem};
use crate::ui::{preview_image, ImagePreview};
use gpui_kit::{prelude::*, *};
use posto_core::mdx::MdxProp;
use posto_core::media::sources::is_remote_media_url;
use posto_core::project::adapter::{ComponentFields, ComponentRef};
use posto_core::shortcodes::{inline_component, TagForm};
use posto_core::{BodySyntax, Field};
use posto_engine::component_props::{split_content, with_content};
use posto_engine::form::Control;
use posto_engine::media::files::Reference;
use posto_richtext::model::{Node, NodeKind};
use serde::Deserialize as _;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// The longest side images in the body are prepared for, in pixels.
const IMAGE_RESOLUTION: u32 = 1600;

/// Component schemas by the name this document imports them as.
pub type Components = Rc<HashMap<String, ComponentFields>>;

pub struct BodyHost {
    body: WeakEntity<BodyEditor>,
    document: RefCell<DocumentContext>,
    components: RefCell<Components>,
    cards: RefCell<HashMap<NodeId, Entity<PropsForm>>>,
    chips: RefCell<HashMap<NodeId, Entity<ChipForm>>>,
    syntax: RefCell<BodySyntax>,
    usage: RefCell<Rc<Usage>>,
    /// The components the site has.
    listed: RefCell<Vec<ComponentRef>>,
}

impl BodyHost {
    pub fn new(
        body: WeakEntity<BodyEditor>,
        document: DocumentContext,
        syntax: BodySyntax,
    ) -> Self {
        Self {
            body,
            document: RefCell::new(document),
            components: RefCell::default(),
            cards: RefCell::default(),
            chips: RefCell::default(),
            syntax: RefCell::new(syntax),
            usage: RefCell::default(),
            listed: RefCell::default(),
        }
    }

    pub fn set_document(&self, document: DocumentContext) {
        *self.document.borrow_mut() = document;
    }

    pub fn set_syntax(&self, syntax: BodySyntax) {
        *self.syntax.borrow_mut() = syntax;
        self.cards.borrow_mut().clear();
        self.chips.borrow_mut().clear();
    }

    pub fn set_components(&self, components: Components) {
        *self.components.borrow_mut() = components;
        // Their slots depend on the component, so start them over.
        self.chips.borrow_mut().clear();
    }

    pub fn set_listed(&self, components: Vec<ComponentRef>) {
        *self.listed.borrow_mut() = components;
    }

    /// Changes what's known of which components go in which.
    pub fn update_usage(&self, update: impl FnOnce(&mut Usage)) {
        update(Rc::make_mut(&mut self.usage.borrow_mut()));
    }

    /// Counts what's in the document's components again.
    pub fn count_usage(&self, doc: &Node) {
        self.update_usage(|usage| usage.read_own(doc));
    }

    pub fn usage(&self) -> Rc<Usage> {
        self.usage.borrow().clone()
    }

    pub fn components(&self) -> Components {
        self.components.borrow().clone()
    }

    /// The file an image in the document is, or its address on the web.
    pub fn image_path(&self, src: &str, cx: &App) -> Option<String> {
        if src.is_empty() || src.starts_with("data:") {
            return None;
        }
        if is_remote_media_url(src) {
            return Some(src.to_string());
        }
        let document = self.document.borrow();
        let site = document.site.read(cx);
        Reference {
            root: &site.root(),
            config: &site.data.schemas.config,
            document: Some(&document.path),
            field: &Field::default(),
            values: &document.frontmatter,
            value: src,
        }
        .file()
    }

    fn emit(body: &WeakEntity<BodyEditor>, event: BodyEvent, cx: &mut App) {
        body.update(cx, |_, cx| cx.emit(event)).ok();
    }
}

impl NodeHost for BodyHost {
    fn facts(&self, target: NodeRef, node: &Node, window: &mut Window, cx: &mut App) -> Facts {
        let id = target.id;
        // The form knows what each prop is, so it's made for every component.
        let shown = self.card_form(target, node, window, cx).is_some();
        let form = self.cards.borrow().get(&id).cloned();
        let name = node.attrs.get("name").and_then(Value::as_str);
        let name = name.unwrap_or_default().to_string();
        let Some(form) = form else {
            return Facts {
                name: name.into(),
                has_props: shown,
                ..Facts::default()
            };
        };
        let fields = form.read(cx).fields().clone();
        let components = self.components();
        let (rows, mut facts) = {
            let fields = fields.read(cx);
            let facts = read_facts(&name, components.get(&name), fields);
            (fields.rows(), facts)
        };
        let site = self.document.borrow().site.clone();
        facts.has_props = shown;
        // By what a prop takes, not by its name. The one shown isn't said too.
        let pictured = rows.iter().find_map(|row| {
            let (path, picks) = match &row.control {
                Control::Image(image) => (image.preview_path.clone()?, image.media.is_some()),
                Control::ImageLibraryReference { value, library } => {
                    let entry = value.as_ref()?.as_str()?;
                    let index = site.read(cx).media.clone();
                    let library = MediaIndex::library(&index, library, cx);
                    let mut assets = library.assets.iter();
                    let asset = assets.find(|asset| asset.entry_id == entry)?;
                    let path = asset.image_path.clone().or(asset.image_url.clone())?;
                    (path, true)
                }
                _ => return None,
            };
            Some((row.name.clone(), path, picks))
        });
        if let Some((prop, path, picks)) = pictured {
            facts.picks_picture = picks;
            facts.values.retain(|(name, _)| **name != *prop);
            facts.picture = Some((prop, path));
        }
        facts
    }

    fn usual(&self, component: &str) -> Vec<ComponentRef> {
        self.usage.borrow().of_name(component)
    }

    fn pick_image(&self, component: NodeId, prop: &str, cx: &mut App) {
        let form = self.cards.borrow().get(&component).cloned();
        if let Some(form) = form {
            let fields = form.read(cx).fields().clone();
            fields.update(cx, |fields, cx| fields.pick_image(prop, cx));
        }
    }

    fn slash_items(&self, inside: Option<&str>) -> Vec<SlashItem> {
        let usage = self.usage.borrow();
        let usual = inside.map_or(Vec::new(), |inside| usage.of_name(inside));
        slash_items(&usual, &self.listed.borrow())
    }

    fn image(&self, src: &str, window: &mut Window, cx: &mut App) -> ImagePreview {
        match self.image_path(src, cx) {
            Some(path) => preview_image(&path, IMAGE_RESOLUTION, window, cx),
            None => ImagePreview::Missing,
        }
    }

    fn unknown_fields(&self, component: &str, _: &App) -> Option<SharedString> {
        unknown_fields(self.components.borrow().get(component))
    }

    fn inline_component(&self, source: &str) -> Option<String> {
        let component = inline_component(source, &self.syntax.borrow())?;
        Some(component.block.name)
    }

    fn card_form(
        &self,
        target: NodeRef,
        node: &Node,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let attr = |name: &str| node.attrs.get(name);
        let props: Vec<MdxProp> = match attr("props") {
            None | Some(Value::Null) => {
                let source = attr("propsSource")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                return Some(unparsed_props(source, cx).into_any_element());
            }
            Some(props) => serde_json::from_value(props.clone()).unwrap_or_default(),
        };
        let name = attr("name").and_then(Value::as_str).unwrap_or_default();
        let form = attr("form").and_then(|form| TagForm::deserialize(form).ok());
        let tag = form.unwrap_or_default();
        let content = attr("content").and_then(Value::as_str).map(str::to_string);
        let props = with_content(&props, content.as_deref());
        let document = self.document.borrow();
        let form = self
            .cards
            .borrow_mut()
            .entry(target.id)
            .or_insert_with(|| {
                let form = cx.new(|cx| PropsForm::new(&document, tag, FormLayout::Card, cx));
                let body = self.body.clone();
                cx.subscribe(&form, move |_, event, cx| match event {
                    PropsEvent::Changed(props) => {
                        let (props, content) = split_content(props, content.as_deref());
                        let props = serde_json::to_value(props).unwrap_or(Value::Null);
                        let mut attrs = vec![("props", props), ("raw", Value::Null)];
                        attrs.extend(content.map(|content| ("content", content.into())));
                        target.set_attrs(attrs, cx);
                    }
                    PropsEvent::PickImage(request) => {
                        Self::emit(&body, BodyEvent::PickFieldImage(request.clone()), cx)
                    }
                    PropsEvent::OpenMedia(image) => {
                        Self::emit(&body, BodyEvent::OpenMedia(image.clone()), cx)
                    }
                })
                .detach();
                form
            })
            .clone();
        let components = self.components();
        form.update(cx, |form, cx| {
            form.show(&document, components.get(name), &props, cx)
        });
        (!form.read(cx).is_empty()).then(|| form.into_any_element())
    }

    fn chip_form(
        &self,
        target: NodeRef,
        node: &Node,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        // The popover may be open for a chip that has changed since.
        let current = target
            .editor
            .read_with(cx, |editor, _| editor.node(target.id))
            .ok()
            .flatten();
        let node = current.as_ref().map_or(node, |(_, node)| node);
        let source = node
            .attrs
            .get("source")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let existing = self.chips.borrow().get(&target.id).cloned();
        if let Some(chip) = existing.filter(|chip| chip.read(cx).is_for(source)) {
            return chip.into_any_element();
        }
        let is_raw = node.kind == NodeKind::RawInline;
        let component = inline_component(source, &self.syntax.borrow()).filter(|_| is_raw);
        let chip = component.map(|component| {
            let components = self.components();
            let schema = components.get(&component.block.name);
            ChipForm::component(&self.document.borrow(), schema, component, window, cx)
        });
        let chip = chip.unwrap_or_else(|| cx.new(|cx| ChipForm::source(source, window, cx)));
        let body = self.body.clone();
        let id = target.id;
        cx.subscribe(&chip, move |_, event, cx| match event {
            ChipEvent::Changed(source) => {
                target.set_attrs(vec![("source", source.clone().into())], cx)
            }
            ChipEvent::PickImage(request) => {
                Self::emit(&body, BodyEvent::PickFieldImage(request.clone()), cx)
            }
            ChipEvent::OpenMedia(image) => {
                Self::emit(&body, BodyEvent::OpenMedia(image.clone()), cx)
            }
        })
        .detach();
        self.chips.borrow_mut().insert(id, chip.clone());
        chip.into_any_element()
    }
}
