//! The formatted editor for a file's markdown body, with its toolbar.

use super::components::load_components;
use super::find::{FindBar, FIND_HEIGHT};
use super::host::BodyHost;
use super::props::DocumentContext;
use super::toolbar::TOOLBAR_HEIGHT;
use super::usage::{names, read_others};
use crate::form::{ImageRequest, MediaReference};
use crate::media::{path_strings, MediaDrag};
use crate::rich_text::{DropLocation, NodeRef, RichText, RichTextEvent};
use crate::site::{SiteEvent, SiteSession};
use crate::ui::sticky;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::v_flex;
use gpui_kit::{prelude::*, *};
use posto_backend::NativeIo;
use posto_core::project::adapter::{ComponentFields, ComponentSchemaSource};
use posto_core::project::layout::SiteLayout;
use posto_core::shortcodes::TagForm;
use posto_engine::media::dropped_images::dropped_image_paths;
use posto_engine::media::media_browser::{
    accepts_media_drop, MarkdownMediaPick, MediaDropCategory,
};
use posto_richtext::commands::active::active_state;
use posto_richtext::commands::media::{insert_media_at_location, media_editor_content, MediaPick};
use posto_richtext::commands::{Command, Content, InsertOptions};
use posto_richtext::document::{LoadedBody, ManagedImports};
use posto_richtext::markdown::{BodySyntax, Loss, Original};
use posto_richtext::model::{Attrs, MarkKind};
use posto_richtext::state::{ComponentSlots, EditorConfig, EditorState};
use std::collections::HashMap;
use std::rc::Rc;

pub enum BodyEvent {
    /// The user changed the body, which is now this markdown.
    Changed(String),
    /// Put an image or another file at the caret.
    PickMedia,
    /// Import images dropped from outside the app, and put them here.
    ImportImages(Vec<String>, DropLocation),
    /// A component's prop wants an image.
    PickFieldImage(Box<ImageRequest>),
    /// Show an image that a component's prop refers to in its library.
    OpenMedia(MediaReference),
    /// Edit the image behind this node.
    EditImage(NodeRef),
}

pub struct BodyEditor {
    pub(super) site: Entity<SiteSession>,
    pub(super) path: String,
    pub(super) host: Rc<BodyHost>,
    syntax: BodySyntax,
    /// Component imports, which the document itself doesn't show.
    pub(super) imports: ManagedImports,
    /// The body as it's in the file, for what isn't edited to stay that way.
    original: Original,
    /// What writing the body as the editor does would change in it.
    pub loss: Option<Loss>,
    /// The last markdown sent out, to tell it from an outside change when it
    /// comes back.
    emitted: Option<String>,
    /// What the component schemas were last read for.
    components_read: Option<(Vec<String>, usize)>,
    components: Task<()>,
    /// The same for which components go in which.
    usage_read: Option<usize>,
    usage: Task<()>,
    pub(super) rich: Entity<RichText>,
    pub(super) link_input: Entity<InputState>,
    pub(super) editing_link: bool,
    pub(super) find: Option<FindBar>,
}

impl EventEmitter<BodyEvent> for BodyEditor {}

impl BodyEditor {
    /// `scroll` is the page the editor is part of.
    pub fn new(
        document: DocumentContext,
        body: &str,
        scroll: ScrollHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (site, path) = (document.site.clone(), document.path.clone());
        let syntax = site.read(cx).body_syntax(&path);
        let loaded = LoadedBody::load(body, &syntax);
        let loss = loaded.loss();
        let config = EditorConfig {
            syntax: syntax.clone(),
            ..EditorConfig::default()
        };
        let host = Rc::new(BodyHost::new(cx.weak_entity(), document, syntax.clone()));
        let rich = cx.new(|cx| RichText::new(loaded.doc, config, host.clone(), scroll, window, cx));
        cx.subscribe_in(&rich, window, |this, _, event, window, cx| match event {
            RichTextEvent::Changed => this.emit_change(cx),
            RichTextEvent::SelectionChanged => cx.notify(),
            RichTextEvent::EditLink => this.edit_link(window, cx),
            RichTextEvent::EditImage(id) => {
                let editor = this.rich.downgrade();
                cx.emit(BodyEvent::EditImage(NodeRef { editor, id: *id }));
            }
            RichTextEvent::AddComponent(add) => this.add_component(add, window, cx),
            RichTextEvent::PickComponent { id, spot, inside } => {
                this.pick(Some((*id, *spot)), inside.as_deref(), window, cx)
            }
            RichTextEvent::InsertMedia => cx.emit(BodyEvent::PickMedia),
            RichTextEvent::InsertHtml => this.insert_html(window, cx),
        })
        .detach();
        cx.subscribe(&site, |this, _, event, cx| {
            if let SiteEvent::Refreshed = event {
                this.read_syntax(cx);
                this.read_components(cx);
            }
        })
        .detach();
        let link_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://example.com/"));
        cx.subscribe_in(&link_input, window, |this, _, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.save_link(window, cx);
            }
        })
        .detach();
        let mut this = Self {
            site,
            path,
            host,
            syntax,
            imports: loaded.imports,
            original: loaded.original,
            loss,
            emitted: None,
            components_read: None,
            components: Task::ready(()),
            usage_read: None,
            usage: Task::ready(()),
            rich,
            link_input,
            editing_link: false,
            find: None,
        };
        this.read_components(cx);
        this
    }

    /// The file was renamed, or its frontmatter or schema changed.
    pub fn set_document(&mut self, document: DocumentContext, cx: &mut Context<Self>) {
        self.path = document.path.clone();
        self.host.set_document(document);
        self.read_syntax(cx);
        self.rich.update(cx, |_, cx| cx.notify());
    }

    /// Reads the body again if other syntax counts in it now: the file was
    /// renamed to MDX or from it, or the site has other shortcodes.
    fn read_syntax(&mut self, cx: &mut Context<Self>) {
        let syntax = self.site.read(cx).body_syntax(&self.path);
        if syntax == self.syntax {
            return;
        }
        let body = self.serialize(cx);
        let body = self.imports.compose(&body);
        let loaded = LoadedBody::load(&body, &syntax);
        self.syntax = syntax.clone();
        self.imports = loaded.imports;
        self.original = loaded.original;
        self.host.set_syntax(syntax.clone());
        self.rich
            .update(cx, |rich, cx| rich.reset_with(loaded.doc, syntax, cx));
        self.components_read = None;
        self.read_components(cx);
    }

    /// Where the project keeps components, when this document can use them.
    pub(super) fn component_source(&self, cx: &App) -> Option<&'static dyn ComponentSchemaSource> {
        let site = self.site.read(cx);
        let root = site.root();
        let view = site.data.view(&root);
        let source = site.data.project.component_source(&view, &self.path)?;
        let imported = source.form() == TagForm::Jsx;
        (self.syntax.has_components() && imported == self.syntax.is_mdx()).then_some(source)
    }

    /// Reads what the imported components take, if that may have changed.
    fn read_components(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.component_source(cx) else {
            // Nor does "/" offer any then.
            self.host.set_listed(Vec::new());
            return;
        };
        let data = self.site.read(cx).data.clone();
        let imports: Vec<_> = self
            .imports
            .list()
            .iter()
            .map(|import| import.statement.clone())
            .collect();
        let wanted = (imports, data.components_revision);
        if self.components_read.as_ref() == Some(&wanted) {
            return;
        }
        self.list_components(source, cx);
        if source.form() != TagForm::Jsx {
            self.components_read = Some(wanted);
            let root = self.site.read(cx).root();
            let view = data.view(&root);
            let own = data
                .project
                .components_at(&view, &self.path, &data.components);
            let fields = own.map(|own| own.fields.clone()).unwrap_or_default();
            self.show_components(fields, cx);
            return;
        }
        let (path, imports) = (self.path.clone(), wanted.0.clone());
        self.read_usage(source, wanted.1, cx);
        let components = cx.background_executor().spawn(async move {
            let config = &data.schemas.config;
            let components = load_components(source, &path, &imports, config);
            (components, names(source, &path, &imports))
        });
        self.components_read = Some(wanted);
        self.components = cx.spawn(async move |this, cx| {
            let (components, names) = components.await;
            this.update(cx, |this, cx| {
                this.host.update_usage(|usage| usage.set_names(names));
                this.host.count_usage(&this.rich.read(cx).state().doc);
                this.show_components(components, cx)
            })
            .ok();
        });
    }

    /// Reads which components the site's other pages have in which. That's all
    /// of them, so nothing waits for it.
    fn read_usage(
        &mut self,
        source: &'static dyn ComponentSchemaSource,
        revision: usize,
        cx: &mut Context<Self>,
    ) {
        if self.usage_read.replace(revision) == Some(revision) {
            return;
        }
        let (root, path) = (self.site.read(cx).root(), self.path.clone());
        let others = cx
            .background_executor()
            .spawn(async move { read_others(source, &root, &path) });
        self.usage = cx.spawn(async move |this, cx| {
            let others = others.await;
            this.update(cx, |this, cx| {
                this.host.update_usage(|usage| usage.set_others(others));
                this.rich.update(cx, |_, cx| cx.notify());
            })
            .ok();
        });
    }

    /// Reads which components the site has, for "/" to offer them at once.
    fn list_components(&self, source: &'static dyn ComponentSchemaSource, cx: &mut Context<Self>) {
        let root = self.site.read(cx).root();
        let listed = cx
            .background_executor()
            .spawn(async move { source.list_components(&root, &NativeIo).unwrap_or_default() });
        let host = self.host.clone();
        cx.spawn(async move |_, _| host.set_listed(listed.await))
            .detach();
    }

    fn show_components(
        &mut self,
        components: HashMap<String, ComponentFields>,
        cx: &mut Context<Self>,
    ) {
        let slots = components.iter().map(|(name, fields)| {
            let slots = ComponentSlots {
                slots: fields.slots.clone().unwrap_or_default(),
                has_default_slot: fields.has_default_slot.unwrap_or(false),
            };
            (name.clone(), slots)
        });
        let slots = slots.collect();
        self.host.set_components(Rc::new(components));
        self.rich
            .update(cx, |rich, cx| rich.set_component_schemas(slots, cx));
    }

    /// Takes the body from disk or the raw editor. Its own last change coming
    /// back is ignored, so the caret and undo history stay.
    pub fn set_body(&mut self, body: &str, cx: &mut Context<Self>) {
        // The file's line endings are only known once it has more than one line.
        let lines = |text: &str| text.replace("\r\n", "\n");
        if self.emitted.as_deref().map(lines) == Some(lines(body)) {
            return;
        }
        let loaded = LoadedBody::load(body, &self.syntax);
        self.imports = loaded.imports;
        self.emitted = None;
        if loaded.body != self.serialize(cx) {
            self.original = loaded.original;
            self.rich.update(cx, |rich, cx| rich.reset(loaded.doc, cx));
        }
        self.read_components(cx);
    }

    fn serialize(&self, cx: &App) -> String {
        self.original.write(&self.rich.read(cx).state().doc)
    }

    fn emit_change(&mut self, cx: &mut Context<Self>) {
        self.host.count_usage(&self.rich.read(cx).state().doc);
        let body = self.serialize(cx);
        let body = self.imports.compose(&body);
        self.emitted = Some(body.clone());
        cx.emit(BodyEvent::Changed(body));
        self.read_components(cx);
        cx.notify();
    }

    /// Runs commands on the text and gives it the keyboard back.
    pub(super) fn run(&mut self, chain: &[Command], window: &mut Window, cx: &mut Context<Self>) {
        self.rich.update(cx, |rich, cx| {
            rich.focus_handle(cx).focus(window, cx);
            rich.run_chain(chain, cx);
        });
    }

    /// Puts media where the text is selected.
    pub fn insert_media(
        &mut self,
        picks: &[MarkdownMediaPick],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.site.read(cx).root();
        let layout = self.site.read(cx).data.schemas.config.layout.clone();
        for pick in picks {
            let insert = Command::InsertContent {
                content: Content::Json(media_editor_content(&self.resolve(pick, &root, &layout))),
                options: InsertOptions::default(),
            };
            self.run(&[insert], window, cx);
        }
    }

    /// Puts media where it was dropped, in order.
    pub fn insert_media_at(
        &mut self,
        picks: &[MarkdownMediaPick],
        location: DropLocation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.site.read(cx).root();
        let layout = self.site.read(cx).data.schemas.config.layout.clone();
        let picks: Vec<_> = picks
            .iter()
            .map(|pick| self.resolve(pick, &root, &layout))
            .collect();
        self.rich.update(cx, |rich, cx| {
            rich.focus_handle(cx).focus(window, cx);
            let insert = |state: &EditorState| {
                let start = (state.clone(), location.position);
                let (state, _) = picks.iter().fold(start, |(state, position), pick| {
                    insert_media_at_location(&state, pick, position, location.block_boundary)
                });
                state
            };
            rich.edit(insert, cx);
        });
    }

    fn takes(drag: &MediaDrag) -> bool {
        accepts_media_drop(&drag.selection, MediaDropCategory::ImageList)
    }

    /// Images from outside the app go into a library first, so there has to be
    /// one.
    fn dropped_images(&self, files: &ExternalPaths, cx: &App) -> Vec<String> {
        let config = &self.site.read(cx).data.schemas.config;
        if config.media_libraries.iter().flatten().next().is_none() {
            return Vec::new();
        }
        dropped_image_paths(&path_strings(files.paths()))
    }

    fn drop_targets(&self, body: Div, cx: &mut Context<Self>) -> Div {
        let this = cx.weak_entity();
        body.on_drag_move(
            cx.listener(|this, event: &DragMoveEvent<MediaDrag>, _, cx| {
                if Self::takes(event.drag(cx)) {
                    let pointer = event.event.position;
                    this.rich
                        .update(cx, |rich, cx| rich.drag_over(pointer, None, cx));
                }
            }),
        )
        .on_drag_move(
            cx.listener(|this, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                if !this.dropped_images(event.drag(cx), cx).is_empty() {
                    let pointer = event.event.position;
                    this.rich
                        .update(cx, |rich, cx| rich.drag_over(pointer, None, cx));
                }
            }),
        )
        .can_drop(move |dragged, _, cx| {
            if let Some(drag) = dragged.downcast_ref::<MediaDrag>() {
                return Self::takes(drag);
            }
            let files = dragged.downcast_ref::<ExternalPaths>();
            files.zip(this.upgrade()).is_some_and(|(files, this)| {
                let this = this.read(cx);
                !this.dropped_images(files, cx).is_empty()
            })
        })
        .on_drop(cx.listener(|this, drag: &MediaDrag, window, cx| {
            if let Some(location) = this.rich.update(cx, |rich, cx| rich.take_drop(cx)) {
                this.insert_media_at(&drag.selection.media, location, window, cx);
            }
        }))
        .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| {
            let images = this.dropped_images(files, cx);
            if let Some(location) = this.rich.update(cx, |rich, cx| rich.take_drop(cx)) {
                cx.emit(BodyEvent::ImportImages(images, location));
            }
        }))
    }

    /// The pick as this document refers to it.
    fn resolve(&self, pick: &MarkdownMediaPick, root: &str, layout: &SiteLayout) -> MediaPick {
        let mut resolved = pick.to_media_pick();
        if let Some(source) = &pick.source_path {
            resolved.output_path = layout.reference(root, &self.path, source);
        }
        resolved
    }

    /// The file that an image in the document is, or its URL.
    pub fn image_path(&self, node: &NodeRef, cx: &App) -> Option<String> {
        let (_, image) = self.rich.read(cx).node(node.id)?;
        self.host.image_path(image.attrs.get("src")?.as_str()?, cx)
    }

    pub(super) fn edit_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let href = active_state(self.rich.read(cx).state())
            .link_href
            .unwrap_or_default();
        self.editing_link = true;
        self.link_input.update(cx, |input, cx| {
            input.set_value(href, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn close_link_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.editing_link) {
            self.rich.focus_handle(cx).focus(window, cx);
            cx.notify();
        }
    }

    pub(super) fn save_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let href = self.link_input.read(cx).value().to_string();
        self.close_link_editor(window, cx);
        // The whole link changes, even with the caret just somewhere inside it.
        let whole = Command::ExtendMarkRange {
            mark: MarkKind::Link,
            attrs: None,
        };
        let change = if href.is_empty() {
            Command::UnsetLink
        } else {
            let mut attrs = Attrs::new();
            attrs.insert("href".into(), href.into());
            Command::SetLink { attrs }
        };
        self.run(&[whole, change], window, cx);
    }
}

impl BodyEditor {
    /// See [`RichText::set_blur`].
    pub fn set_blur(&mut self, blur: Pixels, cx: &mut Context<Self>) {
        self.rich.update(cx, |rich, _| rich.set_blur(blur));
    }
}

impl Render for BodyEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let find = self.render_find(cx).map(IntoElement::into_any_element);
        let covered = match find {
            Some(_) => TOOLBAR_HEIGHT + FIND_HEIGHT,
            None => TOOLBAR_HEIGHT,
        };
        div()
            .id("body")
            .relative()
            .w_full()
            .min_h_full()
            .flex()
            .flex_col()
            .pt(covered)
            .child(self.drop_targets(super::column().flex_1().child(self.rich.clone()), cx))
            .child(sticky(
                v_flex()
                    .w_full()
                    .child(self.render_toolbar(cx))
                    .children(find),
            ))
    }
}
