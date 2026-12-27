//! Forms for what the body doesn't show as text: a component's props, and
//! the source behind an inline chip.

use crate::form::{FieldForm, FormEvent, FormLayout, Hint, ImageRequest, MediaReference};
use crate::site::SiteSession;
use crate::theme::{ActiveColors as _, Token};
use crate::ui::ThemedField as _;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::{v_flex, ActiveTheme as _};
use gpui_kit::{prelude::*, *};
use posto_core::mdx::{JsxBlock, MdxProp};
use posto_core::project::adapter::ComponentFields;
use posto_core::shortcodes::{component_params, ComponentTag, TagForm};
use posto_core::{Collection, Field};
use posto_engine::component_props::{
    children_source, edited_props, inline_source, prop_rows, prop_values, slot_texts, PropRow,
};
use posto_engine::form::Form;
use serde_json::{Map, Value};

/// What a props form needs to know about the document around it.
#[derive(Clone)]
pub struct DocumentContext {
    pub site: Entity<SiteSession>,
    pub path: String,
    pub entry: Option<Collection>,
    /// The frontmatter, which media folders can be named after.
    pub frontmatter: Map<String, Value>,
}

pub enum PropsEvent {
    Changed(Vec<MdxProp>),
    PickImage(Box<ImageRequest>),
    OpenMedia(MediaReference),
}

pub struct PropsForm {
    /// How the component they're for is written.
    tag: TagForm,
    props: Vec<MdxProp>,
    rows: Vec<PropRow>,
    /// What the form showed before its next edit.
    values: Map<String, Value>,
    form: Entity<FieldForm>,
}

impl EventEmitter<PropsEvent> for PropsForm {}

impl PropsForm {
    pub fn new(
        document: &DocumentContext,
        tag: TagForm,
        layout: FormLayout,
        cx: &mut Context<Self>,
    ) -> Self {
        let form = Form::props(&document.path, Vec::new(), Map::new());
        let form =
            cx.new(|cx| FieldForm::new(document.site.clone(), form, layout, cx).opens_media());
        cx.subscribe(&form, |this, _, event, cx| match event {
            FormEvent::Changed(_) => this.changed(cx),
            FormEvent::PickImage(request) => cx.emit(PropsEvent::PickImage(request.clone())),
            FormEvent::OpenMedia(image) => cx.emit(PropsEvent::OpenMedia(image.clone())),
            FormEvent::EditTemplate(_) | FormEvent::EditRows(_) => {}
        })
        .detach();
        Self {
            tag,
            props: Vec::new(),
            rows: Vec::new(),
            values: Map::new(),
            form,
        }
    }

    /// Shows these props, unless the form already does.
    pub fn show(
        &mut self,
        document: &DocumentContext,
        schema: Option<&ComponentFields>,
        props: &[MdxProp],
        cx: &mut Context<Self>,
    ) {
        let given = props.iter().map(|prop| prop.name.clone()).collect();
        self.form.update(cx, |form, _| form.set_given(given));
        let rows = prop_rows(schema, props, self.tag);
        let values = prop_values(&rows, props, self.tag);
        // An expression that isn't complete yet is in the form alone.
        let same_props = self.props == props;
        self.props = props.to_vec();
        let same_fields = self.rows == rows;
        if same_fields && (self.values == values || same_props) {
            return;
        }
        let fields: Vec<Field> = rows.iter().map(|row| row.field.clone()).collect();
        let declared = schema.map_or(&[][..], |schema| &schema.fields);
        let hints = rows.iter().map(|row| {
            let field = declared.iter().find(|field| field.name == row.field.name);
            let hint = Hint {
                placeholder: row.declared.clone(),
                expression: row.is_expression(),
                read_only: row.is_read_only(),
                required: field.is_some_and(|field| field.required == Some(true)),
            };
            (row.field.name.clone(), hint)
        });
        let hints = hints.collect();
        self.form.update(cx, |form, cx| {
            if same_fields {
                form.update_form(cx, |form| form.set_values(values.clone()));
                return;
            }
            let mut next = Form::props(&document.path, fields, values.clone());
            next.set_entry(document.entry.clone());
            next.set_template_values(Some(document.frontmatter.clone()));
            form.replace_form(next, hints, cx);
        });
        self.rows = rows;
        self.values = values;
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn fields(&self) -> &Entity<FieldForm> {
        &self.form
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        let values = self.form.read(cx).form().values().clone();
        let props = edited_props(&self.rows, &self.props, &self.values, &values, self.tag);
        self.values = values;
        if self.props == props {
            return;
        }
        self.props = props.clone();
        cx.emit(PropsEvent::Changed(props));
    }
}

impl Render for PropsForm {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.form.clone()
    }
}

/// The props of a tag that no form could be made from.
pub fn unparsed_props(source: &str, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.color(Token::TextMuted))
        .font_family(cx.theme().mono_font_family.clone())
        .child(source.trim().to_string())
}

pub enum ChipEvent {
    /// The chip's whole new source.
    Changed(String),
    PickImage(Box<ImageRequest>),
    OpenMedia(MediaReference),
}

/// What an inline chip's popover edits.
pub struct ChipForm {
    source: String,
    content: ChipContent,
}

enum ChipContent {
    /// HTML, or a template tag.
    Source(Entity<TextareaState>),
    Component {
        block: JsxBlock,
        tag: TagForm,
        /// `None` when the tag's props can't be parsed.
        props: Option<Vec<MdxProp>>,
        form: Entity<PropsForm>,
        slots: Vec<(Option<String>, Entity<TextareaState>)>,
    },
}

impl EventEmitter<ChipEvent> for ChipForm {}

impl ChipForm {
    pub fn source(source: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let area = text_area(source, 4, window, cx);
        cx.subscribe(&area, |this, area, event, cx| {
            if let InputEvent::Change = event {
                this.source = area.read(cx).value().to_string();
                cx.emit(ChipEvent::Changed(this.source.clone()));
            }
        })
        .detach();
        Self {
            source: source.to_string(),
            content: ChipContent::Source(area),
        }
    }

    pub fn component(
        document: &DocumentContext,
        schema: Option<&ComponentFields>,
        component: ComponentTag,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let ComponentTag {
            block, form: tag, ..
        } = component;
        cx.new(|cx| {
            let props = component_params(&block.props_source, tag);
            let form = cx.new(|cx| PropsForm::new(document, tag, FormLayout::Page, cx));
            form.update(cx, |form, cx| {
                form.show(document, schema, props.as_deref().unwrap_or_default(), cx)
            });
            cx.subscribe(&form, |this: &mut Self, _, event, cx| match event {
                PropsEvent::Changed(next) => {
                    if let ChipContent::Component { props, .. } = &mut this.content {
                        *props = Some(next.clone());
                    }
                    this.write(cx);
                }
                PropsEvent::PickImage(request) => cx.emit(ChipEvent::PickImage(request.clone())),
                PropsEvent::OpenMedia(image) => cx.emit(ChipEvent::OpenMedia(image.clone())),
            })
            .detach();
            // What a shortcode is around is in the text itself.
            let slots = match tag {
                TagForm::Jsx => slot_texts(schema, block.children.as_deref()),
                _ => Vec::new(),
            };
            let slots = slots
                .into_iter()
                .map(|(name, text)| {
                    let area = text_area(&text, 1, window, cx);
                    cx.subscribe(&area, |this: &mut Self, _, event, cx| {
                        if let InputEvent::Change = event {
                            this.write_children(cx);
                        }
                    })
                    .detach();
                    (name, area)
                })
                .collect();
            let source = block.raw.clone();
            let content = ChipContent::Component {
                block,
                tag,
                props,
                form,
                slots,
            };
            Self { source, content }
        })
    }

    /// Whether this form is for the source as it is now, rather than as it
    /// was before something else changed it.
    pub fn is_for(&self, source: &str) -> bool {
        self.source == source
    }

    fn write_children(&mut self, cx: &mut Context<Self>) {
        if let ChipContent::Component { block, slots, .. } = &mut self.content {
            let texts: Vec<_> = slots
                .iter()
                .map(|(name, area)| (name.clone(), area.read(cx).value().to_string()))
                .collect();
            block.children = children_source(&texts);
        }
        self.write(cx);
    }

    fn write(&mut self, cx: &mut Context<Self>) {
        if let ChipContent::Component {
            block, tag, props, ..
        } = &self.content
        {
            let children = block.children.as_deref();
            self.source = inline_source(
                &block.name,
                *tag,
                props.as_deref(),
                &block.props_source,
                children,
            );
            cx.emit(ChipEvent::Changed(self.source.clone()));
        }
    }
}

fn text_area<T: 'static>(
    text: &str,
    rows: usize,
    window: &mut Window,
    cx: &mut Context<T>,
) -> Entity<TextareaState> {
    let text = text.to_string();
    cx.new(|cx| {
        TextareaState::new(window, cx)
            .auto_grow(rows, 12)
            .default_value(text)
    })
}

impl Render for ChipForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mono = cx.theme().mono_font_family.clone();
        let area = |area: &Entity<TextareaState>, label: String| {
            Textarea::new(area)
                .themed(cx)
                .aria_label(label)
                .font_family(mono.clone())
        };
        let form = v_flex().w_full().gap_2();
        match &self.content {
            ChipContent::Source(source) => form.child(area(source, "Source".into())),
            ChipContent::Component {
                block,
                props,
                form: fields,
                slots,
                ..
            } => form
                .map(|form| match props {
                    Some(_) if fields.read(cx).is_empty() => form,
                    Some(_) => form.child(fields.clone()),
                    None => form.child(unparsed_props(&block.props_source, cx)),
                })
                .children(slots.iter().map(|(name, text)| {
                    let label = match name {
                        Some(name) => format!("Slot: {name}"),
                        None => "Children".to_string(),
                    };
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(cx.color(Token::TextMuted))
                                .child(label.clone()),
                        )
                        .child(area(text, label))
                })),
        }
    }
}
