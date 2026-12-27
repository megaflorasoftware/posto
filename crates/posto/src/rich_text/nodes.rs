//! The parts of a document that aren't text: images, components and HTML.

use super::components::{ComponentView, Facts};
use super::document::{Frame, TextStyle};
use super::node_ids::NodeId;
use super::text_block::InlineContent;
use super::view::{RichText, RichTextEvent};
use crate::media::MediaDrag;
use crate::ui::ImagePreview;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_core::mdx::{import_info, scan_html_element};
use posto_core::project::adapter::ComponentRef;
use posto_richtext::markdown::{read_table, ColumnAlign};
use posto_richtext::model::{Node, NodeKind};
use posto_richtext::state::Selection;
use serde_json::Value;

const KNOWN_FIELDS: &str =
    "We've verified these fields represent all the possible configuration options.";

/// What the page around the editor knows about the document's other nodes.
pub trait NodeHost {
    /// Where to load an image from.
    fn image(&self, src: &str, window: &mut Window, cx: &mut App) -> ImagePreview;
    /// What to say when a component's source doesn't tell all about its props.
    fn unknown_fields(&self, component: &str, cx: &App) -> Option<SharedString>;
    /// The name of the component that an inline node's source is, if it is one.
    fn inline_component(&self, source: &str) -> Option<String>;
    /// A card's form for its component's props, when it has any.
    fn card_form(
        &self,
        target: NodeRef,
        node: &Node,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement>;
    /// What a chip's popover holds.
    fn chip_form(
        &self,
        target: NodeRef,
        node: &Node,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement;
    /// What a component's props say about it.
    fn facts(&self, target: NodeRef, node: &Node, window: &mut Window, cx: &mut App) -> Facts;
    /// The components that one has in it elsewhere on the site, the most
    /// frequent first.
    fn usual(&self, component: &str) -> Vec<ComponentRef>;
    /// What the file has, or will have, for a component.
    fn source(&self, node: &Node) -> String;
}

/// A node that a form outside the document edits.
#[derive(Clone)]
pub struct NodeRef {
    pub editor: WeakEntity<RichText>,
    pub id: NodeId,
}

impl NodeRef {
    pub fn set_attrs(&self, attrs: Vec<(&'static str, Value)>, cx: &mut App) {
        self.editor
            .update(cx, |editor, cx| editor.set_node_attrs(self.id, attrs, cx))
            .ok();
    }
}

/// A node being dragged to another place in the document.
#[derive(Clone)]
pub struct DraggedNode {
    pub source: NodeRef,
    pub label: SharedString,
    /// An image can also be dropped on a field that takes one.
    pub image: Option<MediaDrag>,
}

/// The label that follows the pointer.
impl Render for DraggedNode {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .gap_1p5()
            .px_2()
            .py_1()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .shadow_md()
            .text_sm()
            .child(Icon::new(IconName::Blocks).small())
            .child(self.label.clone())
    }
}

/// The start of a source, on one line.
fn short(source: &str) -> String {
    const LONGEST: usize = 40;
    let words: Vec<&str> = source.split_whitespace().collect();
    let line = words.join(" ");
    match line.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

fn attr<'a>(node: &'a Node, name: &str) -> &'a str {
    node.attrs
        .get(name)
        .and_then(Value::as_str)
        .unwrap_or_default()
}

impl Frame<'_> {
    /// A block other than text, or `None` for the kinds `document` draws.
    pub(super) fn special_block(
        &self,
        node: &Node,
        position: usize,
        style: &TextStyle,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let element = match node.kind {
            NodeKind::BlockImage => div()
                .flex()
                .child(self.image(node, position, window, cx).0)
                .into_any_element(),
            NodeKind::MdxComponent => match self.view {
                ComponentView::Current => self.card(node, position, style, window, cx),
                ComponentView::Cards => self.card_a(node, position, style, window, cx),
                ComponentView::Page => self.page_component(node, position, style, window, cx),
                ComponentView::Outline => self.outline_component(node, position, style, window, cx),
            },
            NodeKind::HtmlBlock => div()
                .flex()
                .child(self.chip(node, position, cx))
                .into_any_element(),
            NodeKind::MarkdownBlock => self.markdown_block(node, position, cx),
            NodeKind::RawBlock => self.raw_block(node, position, cx),
            NodeKind::MdxImport => {
                let statement = attr(node, "statement").to_string();
                let names = import_info(&statement).names;
                let label = if names.is_empty() {
                    statement
                } else {
                    names.join(", ")
                };
                div()
                    .flex()
                    .child(
                        self.selectable(("import", position), position, cx)
                            .rounded_full()
                            .child(pill(IconName::SquareArrowDownRight, label, cx)),
                    )
                    .into_any_element()
            }
            NodeKind::HorizontalRule => self
                .selectable(("rule", position), position, cx)
                .w_full()
                .py_2()
                .child(div().h(px(1.)).w_full().bg(cx.theme().border))
                .into_any_element(),
            _ => return None,
        };
        Some(element)
    }

    pub(super) fn special_inline(
        &self,
        node: &Node,
        position: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<InlineContent> {
        let element = match node.kind {
            NodeKind::Image => {
                let (element, shrinks) = self.image(node, position, window, cx);
                return Some(if shrinks {
                    InlineContent::Picture(element)
                } else {
                    InlineContent::Element(element)
                });
            }
            NodeKind::HtmlInline | NodeKind::RawInline => self.chip(node, position, cx),
            _ => return None,
        };
        Some(InlineContent::Element(element))
    }

    /// Selects the whole node on click, and shows when it is selected.
    fn selectable(&self, id: impl Into<ElementId>, position: usize, cx: &App) -> Stateful<Div> {
        let selected = self.selection.is_node() && self.selection.from() == position;
        let editor = self.editor.clone();
        let ring = cx.theme().ring;
        div()
            .id(id)
            .relative()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                editor
                    .update(cx, |editor, cx| editor.select_node(position, window, cx))
                    .ok();
            })
            .when(selected, |node| {
                node.child(
                    div()
                        .absolute()
                        .inset(px(-2.))
                        .rounded(px(6.))
                        .border_2()
                        .border_color(ring),
                )
            })
    }

    /// Syntax that's kept as it is, such as a template tag.
    fn raw_block(&self, node: &Node, position: usize, cx: &App) -> AnyElement {
        let target = self.reference(position);
        let source = attr(node, "source").to_string();
        let dragged = DraggedNode {
            label: short(&source).into(),
            source: target.clone(),
            image: None,
        };
        self.selectable(("raw", target.id.0), position, cx)
            .child(self.nodes.record(position, false))
            .when(self.dragged == Some(target.id), faded)
            .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .w_full()
            .px_3()
            .py_2()
            .rounded(cx.theme().radius)
            .border_1()
            .border_dashed()
            .border_color(cx.theme().border)
            .font_family(cx.theme().mono_font_family.clone())
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(source)
            .into_any_element()
    }

    /// A table to look at, or other Markdown as it is. It's edited in the Raw
    /// tab.
    fn markdown_block(&self, node: &Node, position: usize, cx: &App) -> AnyElement {
        let source = attr(node, "source");
        let border = cx.theme().border;
        let selectable = self
            .selectable(("table", position), position, cx)
            .w_full()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(border)
            .text_sm();
        let Some(table) = read_table(source) else {
            return selectable
                .px_3()
                .py_2()
                .font_family(cx.theme().mono_font_family.clone())
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(source.to_string())
                .into_any_element();
        };
        let row = |cells: &[String]| {
            let cells = table.columns.iter().zip(cells).enumerate();
            h_flex()
                .w_full()
                .items_stretch()
                .children(cells.map(|(index, (align, text))| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .px_2()
                        .py_1()
                        .when(index > 0, |cell| cell.border_l_1().border_color(border))
                        .map(|cell| match align {
                            ColumnAlign::Left => cell,
                            ColumnAlign::Center => cell.text_center(),
                            ColumnAlign::Right => cell.text_right(),
                        })
                        .child(text.clone())
                }))
        };
        let header = row(&table.header)
            .font_weight(FontWeight::MEDIUM)
            .bg(cx.theme().muted);
        let rows = table
            .rows
            .iter()
            .map(|cells| row(cells).border_t_1().border_color(border));
        selectable.child(header).children(rows).into_any_element()
    }

    pub(super) fn reference(&self, position: usize) -> NodeRef {
        NodeRef {
            editor: self.editor.clone(),
            id: self.ids.at(position).unwrap_or(NodeId(0)),
        }
    }

    /// The second value is whether there is a picture, which can shrink, rather
    /// than a label standing in for one.
    fn image(
        &self,
        node: &Node,
        position: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> (AnyElement, bool) {
        let target = self.reference(position);
        let (src, alt) = (attr(node, "src"), attr(node, "alt"));
        let name = src.rsplit('/').next().unwrap_or(src);
        let label: SharedString = match (alt, name) {
            ("", "") => "Image".into(),
            ("", name) => name.to_string().into(),
            (alt, _) => alt.to_string().into(),
        };
        let stand_in = {
            let label = label.clone();
            move |icon: IconName, cx: &App| {
                h_flex()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_dashed()
                    .border_color(cx.theme().border)
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(Icon::new(icon).small())
                    .child(label.clone())
            }
        };
        let mut icon = IconName::ImageOff;
        let mut picture = None;
        match self.host.image(src, window, cx) {
            ImagePreview::Ready(ImageSource::Resource(resource)) => {
                match window.use_asset::<ImgResourceLoader>(&resource, cx) {
                    Some(Ok(image)) => {
                        let natural = image.size(0).map(|side| px(side.0 as f32));
                        picture = Some((ImageSource::Resource(resource), natural));
                    }
                    Some(Err(_)) => {}
                    None => icon = IconName::Image,
                }
            }
            ImagePreview::Loading => icon = IconName::Image,
            ImagePreview::Ready(_) | ImagePreview::Missing => {}
        }
        let shrinks = picture.is_some();
        let group = SharedString::from(format!("image-{}", target.id.0));
        let action = |id: &'static str, icon, label: &'static str| {
            Button::new(SharedString::from(format!("{id}-{}", target.id.0)))
                .icon(icon)
                .small()
                .bg(cx.theme().popover)
                .tooltip(label)
                .accessibility_label(label)
                .tab_stop(false)
        };
        let (edit, remove) = (target.clone(), target.clone());
        let dragged = DraggedNode {
            source: target.clone(),
            image: Some(MediaDrag::body_image(src, alt, &label)),
            label,
        };
        let element = self
            .selectable(("image", target.id.0), position, cx)
            .group(group.clone())
            .cursor_grab()
            .child(self.nodes.record(position, false))
            .when(self.dragged == Some(target.id), faded)
            .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .map(|frame| match picture {
                Some((source, natural)) => frame
                    .w(natural.width)
                    .max_w_full()
                    .aspect_ratio(natural.width / natural.height)
                    .child(img(source).size_full()),
                None => frame.child(stand_in(icon, cx)),
            })
            .child(
                h_flex()
                    .absolute()
                    .top_2()
                    .left_2()
                    .right_2()
                    .justify_between()
                    .invisible()
                    .group_hover(group, |actions| actions.visible())
                    .child(
                        action("edit-image", IconName::Pencil, "Edit image").on_click(
                            move |_, _, cx| {
                                let id = edit.id;
                                edit.editor
                                    .update(cx, |_, cx| cx.emit(RichTextEvent::EditImage(id)))
                                    .ok();
                            },
                        ),
                    )
                    .child(
                        action(
                            "remove-image",
                            IconName::Trash,
                            "Remove image from document",
                        )
                        .danger()
                        .on_click(move |_, _, cx| {
                            let id = remove.id;
                            remove
                                .editor
                                .update(cx, |editor, cx| editor.delete_node(id, cx))
                                .ok();
                        }),
                    ),
            )
            .into_any_element();
        (element, shrinks)
    }

    /// A pill for source the document doesn't show, with a popover to edit it.
    fn chip(&self, node: &Node, position: usize, cx: &App) -> AnyElement {
        let target = self.reference(position);
        let source = attr(node, "source").to_string();
        let is_raw = node.kind == NodeKind::RawInline;
        let component = self.host.inline_component(&source).filter(|_| is_raw);
        let is_component = component.is_some();
        let (icon, title, label) = if let Some(component) = component {
            (IconName::Component, component.clone(), component)
        } else if node.kind == NodeKind::RawInline {
            (IconName::Braces, "Source".to_string(), short(&source))
        } else {
            let trimmed = source.trim();
            let name = scan_html_element(trimmed)
                .filter(|element| element.raw == trimmed)
                .map_or_else(|| "HTML".to_string(), |element| element.name);
            (IconName::CodeXml, "HTML".to_string(), name)
        };
        let dragged = DraggedNode {
            source: target.clone(),
            label: label.clone().into(),
            image: None,
        };
        let trigger = Button::new(("chip-button", target.id.0))
            .outline()
            .xsmall()
            .rounded(px(999.))
            .icon(icon)
            .label(label)
            .tooltip(source)
            .tab_stop(false)
            .font_family(cx.theme().mono_font_family.clone());
        let host = self.host.clone();
        let node = node.clone();
        div()
            .id(("chip", target.id.0))
            .relative()
            .child(self.nodes.record(position, false))
            .when(self.dragged == Some(target.id), faded)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .child(
                Popover::new(("chip-popover", target.id.0))
                    .trigger(trigger)
                    .content(move |_, window, cx| {
                        let status = is_component
                            .then(|| fields_status(target.id, host.unknown_fields(&title, cx), cx));
                        v_flex()
                            .w(px(300.))
                            .gap_2()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .child(component_name(title.clone(), cx))
                                    .children(status),
                            )
                            .child(host.chip_form(target.clone(), &node, window, cx))
                    }),
            )
            .into_any_element()
    }

    /// A component as a card: its props, then a section for each slot's content.
    fn card(
        &self,
        node: &Node,
        position: usize,
        style: &TextStyle,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let target = self.reference(position);
        let id = target.id;
        let name = attr(node, "name").to_string();
        let status = fields_status(id, self.host.unknown_fields(&name, cx), cx);
        let form = self.host.card_form(target.clone(), node, window, cx);
        let folded = self.folded.contains(&id);
        let toggle = target.editor.clone();
        let remove = target.clone();
        let theme = cx.theme();
        let (border, radius, muted) = (theme.border, theme.radius, theme.muted_foreground);
        let dragged = DraggedNode {
            source: target,
            label: name.clone().into(),
            image: None,
        };
        let has_form = form.is_some();
        let title = h_flex()
            .id(("card-title", id.0))
            .gap_1p5()
            .px_1p5()
            .py_0p5()
            .rounded(radius)
            .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .when(has_form, |title| {
                let hover = theme.muted;
                let label = if folded { "Show props" } else { "Hide props" };
                title
                    .role(Role::Button)
                    .aria_label(format!("{label}: {name}"))
                    .hover(|title| title.bg(hover))
                    .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                    .on_click(move |_, _, cx| {
                        toggle
                            .update(cx, |editor, cx| editor.toggle_fold(id, cx))
                            .ok();
                    })
            })
            .child(Icon::new(IconName::Component).small().text_color(muted))
            .child(component_name(name, cx));
        let header = h_flex()
            .relative()
            .child(self.nodes.record(position, true))
            .px_1p5()
            .py_1()
            .child(title)
            .child(div().flex_1())
            .child(status)
            .child(
                Button::new(("delete-card", id.0))
                    .ghost()
                    .xsmall()
                    .icon(IconName::X)
                    .tooltip("Delete component")
                    .accessibility_label("Delete component")
                    .tab_stop(false)
                    .on_click(move |_, _, cx| {
                        remove
                            .editor
                            .update(cx, |editor, cx| editor.delete_node(id, cx))
                            .ok();
                    }),
            );

        let mut slots = Vec::with_capacity(node.content.len());
        let mut slot_position = position + 1;
        for slot in &node.content {
            let content = self.slot_content(slot, slot_position + 1, style, window, cx);
            let label = slot
                .attrs
                .get("slot")
                .and_then(Value::as_str)
                .map(str::to_string);
            slots.push(
                v_flex()
                    .w_full()
                    .border_1()
                    .border_dashed()
                    .border_color(border)
                    .rounded(radius)
                    .bg(cx.theme().background)
                    .px_2p5()
                    .py_1p5()
                    .children(label.map(|label| {
                        div()
                            .pb_1()
                            .text_xs()
                            .text_color(muted)
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(label)
                    }))
                    .child(content),
            );
            slot_position += slot.node_size();
        }
        let selected = self.selection.is_node() && self.selection.from() == position;
        v_flex()
            .w_full()
            .border_1()
            .border_color(if selected { cx.theme().ring } else { border })
            .rounded(radius)
            .bg(cx.theme().group_box)
            .relative()
            .child(self.nodes.record(position, false))
            .when(self.dragged == Some(id), faded)
            .child(
                // Clicks on the card's own controls leave the caret alone, and
                // its fields have their own context menus.
                div()
                    .cursor_default()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(header)
                    .children(
                        form.filter(|_| !folded)
                            .map(|form| div().px_3().pb_2().child(form)),
                    ),
            )
            .when(!slots.is_empty(), |card| {
                card.child(v_flex().gap_1p5().px_2().pb_2().children(slots))
            })
            .into_any_element()
    }

    /// Space between two blocks, where a caret can stand when neither side
    /// takes text.
    pub(super) fn gap(&self, position: usize, height: Pixels, valid: bool, cx: &App) -> Div {
        let gap = div().relative().w_full().h(height);
        if !valid {
            return gap;
        }
        let editor = self.editor.clone();
        let here = self.selection.is_gap() && self.selection.head == position;
        let caret = cx.theme().caret;
        gap.child(
            // Easier to hit than the gap alone.
            div()
                .absolute()
                .left_0()
                .right_0()
                .top((height - px(14.)) / 2.)
                .h(px(14.))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    editor
                        .update(cx, |editor, cx| {
                            editor.focus_handle(cx).focus(window, cx);
                            editor.select(Selection::gap(position), cx);
                        })
                        .ok();
                })
                .when(here && self.caret_visible, |strip| {
                    strip.child(
                        div()
                            .absolute()
                            .top(px(6.))
                            .left_0()
                            .w(px(20.))
                            .h(px(1.5))
                            .bg(caret),
                    )
                }),
        )
    }
}

/// How a node looks where it was while it is dragged.
fn faded<E: Styled>(element: E) -> E {
    element.opacity(0.45)
}

/// Tells whether a component's form shows all of its props, and if not, why.
fn fields_status(id: NodeId, unknown: Option<SharedString>, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let (icon, color) = match unknown {
        None => (IconName::Check, theme.success),
        Some(_) => (IconName::CircleSlash, theme.muted_foreground),
    };
    let hint = unknown.unwrap_or(KNOWN_FIELDS.into());
    div()
        .id(("fields-status", id.0))
        .px_1()
        .role(Role::Image)
        .aria_label(hint.clone())
        .tooltip(move |window, cx| {
            let hint = hint.clone();
            Tooltip::element(move |_, _| div().max_w(px(260.)).child(hint.clone()))
                .build(window, cx)
        })
        .child(Icon::new(icon).small().text_color(color))
}

fn component_name(name: String, cx: &App) -> Div {
    div()
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .font_family(cx.theme().mono_font_family.clone())
        .child(name)
}

fn pill(icon: IconName, label: String, cx: &App) -> Div {
    h_flex()
        .gap_1()
        .px_2()
        .py_0p5()
        .rounded_full()
        .border_1()
        .border_color(cx.theme().border)
        .text_xs()
        .font_family(cx.theme().mono_font_family.clone())
        .child(
            Icon::new(icon)
                .xsmall()
                .text_color(cx.theme().muted_foreground),
        )
        .child(label)
}
