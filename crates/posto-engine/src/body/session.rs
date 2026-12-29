//! An open body, for apps whose interface isn't written in Rust. It keeps the
//! document and does everything to it, and hands out what to draw. The app sends
//! [`Request`]s and draws the parts of the page that each [`Update`] brings.

use super::components::{self, Act, Choice, Components, Spot};
use super::slash::{self, slash_items, Adds, SlashIcon, SlashItem};
use super::view::{Block, BlockKind, Chip, ChipKind, ComponentView, Image, Run, Slot, TableView};
use super::{facts::read_facts, usage, Facts, NodeId, NodeIds, Usage};
use crate::component_props::{
    children_source, edited_props, inline_source, prop_rows, prop_values, slot_texts,
    split_content, with_content, PropRow, SlotText,
};
use crate::form::{Control, Form, FormContext};
use crate::media::files::Reference;
use crate::media::image_library_assets::load_library;
use crate::media::mentions::normalized;
use posto_backend::NativeIo;
use posto_core::mdx::{import_info, scan_html_element, MdxProp};
use posto_core::media::sources::is_remote_media_url;
use posto_core::project::adapter::{ComponentFields, ComponentRef, ComponentSchemaSource};
use posto_core::project::{Project, ProjectComponents, SiteView};
use posto_core::shortcodes::{component_params, inline_component, TagForm};
use posto_core::{Collection, Field, FileGroup, SiteConfig};
use posto_richtext::clipboard::{self, PasteInput};
use posto_richtext::commands::active::{active_state, ActiveState};
use posto_richtext::commands::keymap::handle_key;
use posto_richtext::commands::media::{media_editor_content, MediaPick};
use posto_richtext::commands::{self, Command, Content, InsertOptions};
use posto_richtext::document::{LoadedBody, ManagedImports};
use posto_richtext::input_rules::handle_text_input;
use posto_richtext::markdown::{read_table, BodySyntax, ColumnAlign, Original};
use posto_richtext::model::{text, Attrs, MarkKind, Node, NodeKind};
use posto_richtext::search;
use posto_richtext::state::{gap_valid, EditorConfig, EditorState, Selection, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

/// The site and file that a body is of, as the app has them.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BodyContext {
    pub root: String,
    pub project: Project,
    pub config: SiteConfig,
    pub path: String,
    /// The collection the file is in, by name.
    #[serde(default)]
    pub collection: Option<String>,
    /// The frontmatter, which media folders can be named after.
    #[serde(default)]
    pub values: Map<String, Value>,
}

impl BodyContext {
    fn view(&self) -> SiteView<'_> {
        SiteView {
            root: &self.root,
            config: &self.config,
            io: &NativeIo,
        }
    }

    fn entry(&self) -> Option<&Collection> {
        let name = self.collection.as_ref()?;
        self.config.content.iter().find(|entry| entry.name == *name)
    }

    fn component_source(&self, syntax: &BodySyntax) -> Option<&'static dyn ComponentSchemaSource> {
        let source = self.project.component_source(&self.view(), &self.path)?;
        let imported = source.form() == TagForm::Jsx;
        (syntax.has_components() && imported == syntax.is_mdx()).then_some(source)
    }
}

/// What a body needs to know of the site around it. Reading it takes a while.
#[derive(Default)]
pub struct Surroundings {
    imports: Vec<String>,
    components: Components,
    names: HashMap<String, ComponentRef>,
    listed: Vec<ComponentRef>,
    /// Only read the first time, and when the site changed.
    others: Option<usage::Inside>,
    groups: Option<Vec<FileGroup>>,
    pictures: Option<Pictures>,
}

/// A block, and a hash of what the nodes in it are called.
type Drawn = (Arc<Node>, u64);

/// The images of each library by their entries' ids.
type Pictures = HashMap<String, HashMap<String, String>>;

/// What to read, taken from a session so that it needn't wait.
pub struct Reading {
    context: Arc<BodyContext>,
    shortcodes: Arc<ProjectComponents>,
    syntax: BodySyntax,
    imports: Vec<String>,
    all: bool,
}

impl Reading {
    /// Blocks.
    pub fn read(self) -> Surroundings {
        let BodyContext {
            root, config, path, ..
        } = &*self.context;
        let mut read = Surroundings {
            imports: self.imports,
            ..Surroundings::default()
        };
        let Some(source) = self.context.component_source(&self.syntax) else {
            return read;
        };
        read.listed = source.list_components(root, &NativeIo).unwrap_or_default();
        if source.form() == TagForm::Jsx {
            read.components = components::load(source, path, &read.imports, config, &NativeIo);
            read.names = usage::names(source, path, &read.imports);
            read.others = (self.all).then(|| usage::read_others(source, root, path));
        } else {
            let view = self.context.view();
            let own = (self.context.project).components_at(&view, path, &self.shortcodes);
            read.components = own.map(|own| own.fields.clone()).unwrap_or_default();
        }
        if self.all {
            read.groups = crate::file_groups::load_physical_groups(root, config).ok();
            let libraries = config.media_libraries.iter().flatten();
            let pictures = libraries.map(|library| {
                let assets = load_library(root, library).map(|(assets, _)| assets);
                let pictures = assets.unwrap_or_default().into_iter().filter_map(|asset| {
                    let path = asset.image_path.or(asset.image_url)?;
                    Some((asset.entry_id, path))
                });
                (library.collection.clone(), pictures.collect())
            });
            read.pictures = Some(pictures.collect());
        }
        read
    }
}

/// Something in a body that can't be written as it is. The file opens as text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Lost {
    /// Of the body, from 1.
    pub line: usize,
    pub source: String,
}

struct Slash {
    /// Where the "/" is.
    start: usize,
    items: Vec<SlashItem>,
    query: String,
}

pub struct BodySession {
    context: Arc<BodyContext>,
    /// The site's own shortcodes, which the syntax depends on.
    shortcodes: Arc<ProjectComponents>,
    syntax: BodySyntax,
    state: EditorState,
    ids: NodeIds,
    imports: ManagedImports,
    original: Original,
    loss: Option<Lost>,
    /// The last text given out, to tell it from an outside change when it comes
    /// back.
    composed: Option<String>,
    around: Surroundings,
    read_once: bool,
    usage: Usage,
    /// By the node's address, which stays its own while the node is kept.
    facts: HashMap<usize, (Arc<Node>, Facts)>,
    slash: Option<Slash>,
    composing: Option<Range<usize>>,
    composition: u64,
    /// The blocks the app has, with what their nodes are called.
    drawn: Vec<Drawn>,
    /// They all look different now, as what they show was read again.
    stale: bool,
    events: Vec<Event>,
    /// Of the last [`Update`].
    version: u64,
}

/// What only the app can do.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum Event {
    EditLink,
    PickMedia,
    /// Ask which component to add there.
    PickComponent {
        place: Option<Place>,
        /// The component around it.
        inside: Option<String>,
    },
    /// Was just added: show it, with its props.
    Added {
        id: u64,
    },
    /// Was moved: show it.
    Moved {
        id: u64,
    },
}

/// Beside or in a component that's there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub id: u64,
    pub spot: Spot,
}

/// The parts of the page that changed, and where the caret is.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    /// Counts them. Updates can arrive in another order than they were made in, and
    /// one only goes with the page that the one before it left. Ask for `draw` when
    /// one is missing.
    pub version: u64,
    /// These take the place of the blocks from `from` up to `to`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocks: Option<Patch>,
    pub selection: Selection,
    pub composing: Option<(usize, usize)>,
    pub active: ActiveState,
    pub can_undo: bool,
    pub can_redo: bool,
    /// The document isn't as it was before the request, so save it.
    pub edited: bool,
    pub slash: Option<Vec<Insertable>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<Event>,
    /// It has components that weren't read yet.
    pub unread: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Patch {
    pub from: usize,
    pub to: usize,
    pub with: Vec<Block>,
}

/// Something that can be put in the page.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Insertable {
    pub index: usize,
    pub label: String,
    pub icon: SlashIcon,
}

/// What a form about a node shows.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeForm {
    pub name: String,
    pub fields: Vec<Field>,
    pub values: Map<String, Value>,
    /// What to show in an empty field, by its name.
    pub placeholders: HashMap<String, String>,
    pub read_only: Vec<String>,
    pub required: Vec<String>,
    /// Why there may be more props than these.
    pub unknown: Option<String>,
    /// Edited as text: HTML, a template tag, or props that can't be read.
    pub source: Option<String>,
    /// That source is only to be read: it's of props that Posto doesn't understand.
    pub fixed: bool,
    /// What's in a component that's among text, by slot.
    pub slots: Vec<SlotText>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase", untagged)]
pub enum Answer {
    Update(Box<Update>),
    Text { text: String },
    Body { body: String },
    Form(Box<NodeForm>),
    Items { items: Vec<Insertable> },
    Choices { choices: Vec<Choice> },
    Clip { text: String, html: String },
    Ranges { ranges: Vec<(usize, usize)> },
    Places { places: Vec<usize> },
}

#[derive(Clone, Debug, Deserialize)]
pub struct NamedCommand {
    pub name: String,
    #[serde(default)]
    pub args: Vec<Value>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "op")]
pub enum Request {
    /// All of it, as for a view that has nothing yet.
    Draw,
    /// What changed since the last one, as after the site was read.
    Refresh,
    /// `typed` by hand, which may turn into formatting.
    Insert {
        #[serde(default)]
        range: Option<(usize, usize)>,
        text: String,
        #[serde(default)]
        typed: bool,
    },
    /// Text that an input method may still change.
    Compose {
        text: String,
        /// The part of it that's selected, in bytes.
        selected: (usize, usize),
    },
    EndComposing,
    Key {
        key: String,
    },
    Select {
        anchor: usize,
        head: usize,
    },
    SelectNode {
        id: u64,
    },
    Run {
        commands: Vec<NamedCommand>,
    },
    SetLink {
        href: String,
    },
    CheckTask {
        position: usize,
        checked: bool,
    },
    /// Makes room to write between two blocks that have none.
    WriteAt {
        position: usize,
    },
    Act {
        id: u64,
        act: Act,
    },
    Add {
        place: Place,
        #[serde(default)]
        component: Option<ComponentRef>,
    },
    /// Where a node can be put.
    Places {
        id: u64,
    },
    Move {
        id: u64,
        to: usize,
    },
    /// What can be inserted at the caret.
    Insertables {
        #[serde(default)]
        query: String,
    },
    /// One of those, or of the slash menu's.
    Pick {
        index: usize,
    },
    CloseSlash,
    Components {
        #[serde(default)]
        inside: Option<String>,
    },
    InsertComponent {
        component: ComponentRef,
    },
    InsertHtml,
    InsertMedia {
        picks: Vec<MediaPick>,
    },
    Form {
        id: u64,
    },
    SetForm {
        id: u64,
        #[serde(default)]
        values: Option<Map<String, Value>>,
        #[serde(default)]
        slots: Option<Vec<SlotText>>,
        #[serde(default)]
        source: Option<String>,
    },
    SetImage {
        id: u64,
        src: String,
        alt: String,
    },
    Copy,
    Cut,
    Paste {
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        html: Option<String>,
        #[serde(default)]
        plain: bool,
    },
    Find {
        query: String,
    },
    /// The text to save.
    Body,
    /// The file has this now.
    SetBody {
        body: String,
    },
}

fn attr<'a>(node: &'a Node, name: &str) -> &'a str {
    let value = node.attrs.get(name).and_then(Value::as_str);
    value.unwrap_or_default()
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

/// How a component is written, and the props it has unless they can't be read.
fn written(node: &Node) -> (TagForm, Option<Vec<MdxProp>>, Option<String>) {
    let form = node.attrs.get("form");
    let form = form.and_then(|form| TagForm::deserialize(form).ok());
    let content = node.attrs.get("content").and_then(Value::as_str);
    let props = match node.attrs.get("props") {
        None | Some(Value::Null) => None,
        Some(props) => {
            let props: Vec<MdxProp> = serde_json::from_value(props.clone()).unwrap_or_default();
            Some(with_content(&props, content))
        }
    };
    (form.unwrap_or_default(), props, content.map(str::to_string))
}

/// The values with their keys in the order that `like` has them. Apps can lose it.
fn ordered(values: Map<String, Value>, like: &Map<String, Value>) -> Map<String, Value> {
    let order = |(key, value): (String, Value)| {
        let value = match (value, like.get(&key)) {
            (Value::Object(value), Some(Value::Object(like))) => ordered(value, like).into(),
            (Value::Array(items), Some(Value::Array(like))) => {
                let mut like = like.iter();
                let items = items.into_iter().map(|item| match (item, like.next()) {
                    (Value::Object(item), Some(Value::Object(like))) => ordered(item, like).into(),
                    (item, _) => item,
                });
                items.collect()
            }
            (value, _) => value,
        };
        (key, value)
    };
    let place = |key: &String| like.keys().position(|other| other == key);
    let mut values: Vec<_> = values.into_iter().map(order).collect();
    values.sort_by_key(|(key, _)| (place(key).unwrap_or(usize::MAX), key.clone()));
    values.into_iter().collect()
}

impl BodySession {
    /// Reads the site's shortcodes if it has any. Blocks.
    pub fn new(context: BodyContext, body: &str) -> Self {
        let shortcodes = context.project.components(&context.view());
        let syntax = (context.project).body_syntax(&context.view(), &context.path, &shortcodes);
        let loaded = LoadedBody::load(body, &syntax);
        let loss = loaded.loss().map(|loss| Lost {
            line: loss.line,
            source: loss.source,
        });
        let config = EditorConfig {
            syntax: syntax.clone(),
            ..EditorConfig::default()
        };
        let mut session = Self {
            loss,
            context: Arc::new(context),
            shortcodes: Arc::new(shortcodes),
            syntax,
            state: EditorState::new(loaded.doc, config),
            ids: NodeIds::default(),
            imports: loaded.imports,
            original: loaded.original,
            composed: None,
            around: Surroundings::default(),
            read_once: false,
            usage: Usage::default(),
            facts: HashMap::new(),
            slash: None,
            composing: None,
            composition: 0,
            drawn: Vec::new(),
            stale: false,
            events: Vec::new(),
            version: 0,
        };
        session.ids.update(&session.state.doc);
        session.start_in_text();
        session
    }

    /// Puts the caret in the first text. A page that starts with a component or only has
    /// those opens with that or all of it selected, and typing would replace it.
    fn start_in_text(&mut self) {
        if self.state.selection.is_text() {
            return;
        }
        // Any transaction adds the paragraph that a page ends with.
        let mut transaction = self.state.tr();
        transaction.meta.add_to_history = Some(false);
        self.dispatch(transaction);
        let mut first = None;
        self.state.doc.descendants(|node, position, _, _| {
            if first.is_none() && node.is_textblock() {
                first = Some(position + 1);
            }
            first.is_none()
        });
        if let Some(position) = first {
            let mut transaction = self.state.tr();
            transaction.set_selection(Selection::cursor(position));
            transaction.meta.add_to_history = Some(false);
            self.dispatch(transaction);
        }
    }

    /// The line that would change if the body were edited here, if one would.
    pub fn loss(&self) -> Option<Lost> {
        self.loss.clone()
    }

    fn statements(&self) -> Vec<String> {
        let imports = self.imports.list().iter();
        imports.map(|import| import.statement.clone()).collect()
    }

    /// The file moved, or it or its site changed. Returns what to read then.
    pub fn set_context(&mut self, context: BodyContext) -> Reading {
        let shortcodes = context.project.components(&context.view());
        let syntax = (context.project).body_syntax(&context.view(), &context.path, &shortcodes);
        self.context = Arc::new(context);
        self.shortcodes = Arc::new(shortcodes);
        self.facts.clear();
        self.stale = true;
        if syntax != self.syntax {
            let body = self.body();
            let loaded = LoadedBody::load(&body, &syntax);
            let config = EditorConfig {
                syntax: syntax.clone(),
                ..EditorConfig::default()
            };
            self.syntax = syntax;
            self.imports = loaded.imports;
            self.original = loaded.original;
            self.slash = None;
            self.composing = None;
            self.set_state(EditorState::new(loaded.doc, config));
        }
        self.reading(true)
    }

    pub fn reading(&self, all: bool) -> Reading {
        Reading {
            context: self.context.clone(),
            shortcodes: self.shortcodes.clone(),
            syntax: self.syntax.clone(),
            imports: self.statements(),
            all: all || !self.read_once,
        }
    }

    /// Takes what was read. That isn't an edit.
    pub fn set_surroundings(&mut self, mut read: Surroundings) {
        self.usage.set_names(std::mem::take(&mut read.names));
        if let Some(others) = read.others.take() {
            self.usage.set_others(others);
        }
        read.groups = read.groups.or(self.around.groups.take());
        read.pictures = read.pictures.or(self.around.pictures.take());
        self.around = read;
        self.read_once = true;
        self.facts.clear();
        self.stale = true;
        let mut transaction = self.state.tr();
        let slots = components::slots(&self.around.components);
        transaction.meta.mdx_schemas = Some(Arc::new(slots));
        // Nor is it one to undo.
        transaction.meta.add_to_history = Some(false);
        let state = self.state.apply(transaction);
        self.set_state(state);
        self.usage.read_own(&self.state.doc);
        self.slash = None;
        // Text can be there only now.
        if self.state.selection.is_all() {
            self.start_in_text();
        }
    }

    fn set_state(&mut self, state: EditorState) {
        let changed = !Arc::ptr_eq(&state.doc, &self.state.doc) && state.doc != self.state.doc;
        self.state = state;
        if changed {
            self.ids.update(&self.state.doc);
            self.usage.read_own(&self.state.doc);
        }
        self.follow_slash();
    }

    fn dispatch(&mut self, transaction: Transaction) {
        let state = self.state.apply(transaction);
        self.set_state(state);
    }

    fn run_all(&mut self, chain: &[Command]) {
        if let (_, Some(transaction)) = commands::run_chain(&self.state, chain) {
            self.dispatch(transaction);
        }
    }

    fn node(&self, id: u64) -> Option<(usize, Arc<Node>)> {
        let position = self.ids.position(NodeId(id))?;
        Some((position, self.state.doc.node_at(position)?.clone()))
    }

    fn set_attrs(&mut self, id: u64, attrs: Vec<(&str, Value)>) {
        let Some((position, _)) = self.node(id) else {
            return;
        };
        let mut transaction = self.state.tr();
        let set = attrs.into_iter().try_for_each(|(name, value)| {
            let set = transaction.set_node_attribute(position, name, value);
            set.map(drop)
        });
        if set.is_ok() {
            self.dispatch(transaction);
        }
    }

    /// The text to save, imports included.
    fn body(&mut self) -> String {
        let body = self.imports.compose(&self.original.write(&self.state.doc));
        self.composed = Some(body.clone());
        body
    }

    fn set_body(&mut self, body: &str) {
        // The file's line endings are only known once it has more than one line.
        let lines = |text: &str| text.replace("\r\n", "\n");
        if self.composed.as_deref().map(lines) == Some(lines(body)) {
            return;
        }
        let loaded = LoadedBody::load(body, &self.syntax);
        let before = std::mem::replace(&mut self.imports, loaded.imports);
        self.composed = None;
        if loaded.body != self.original.write(&self.state.doc) {
            self.original = loaded.original;
            self.slash = None;
            self.composing = None;
            let state = self.state.reset_doc(loaded.doc);
            // What someone was about to do with a component isn't for one that only
            // took its place.
            self.ids.forget();
            self.set_state(state);
            self.start_in_text();
        } else {
            self.imports.keep_dropped(before);
        }
    }
}

/// Text, keys and selections.
impl BodySession {
    /// Whether typing would replace a whole component, which it must not.
    fn component_is_selected(&self) -> bool {
        let selection = self.state.selection;
        selection.is_node() && components::is_component(&self.state.doc, selection.from())
    }

    fn insert(&mut self, range: Option<(usize, usize)>, text: &str, typed: bool) {
        if self.component_is_selected() {
            return;
        }
        let selection = self.state.selection;
        // What's being composed makes way for what it became.
        let composed = self.composing.take().map(|range| (range.start, range.end));
        let range = range.or(composed);
        let (from, to) = range.unwrap_or((selection.from(), selection.to()));
        let ruled = (typed && selection.is_text())
            .then(|| handle_text_input(&self.state, from, to, text))
            .flatten();
        let transaction = ruled.or_else(|| {
            let mut transaction = self.state.tr();
            transaction.insert_text(text, range).ok()?;
            Some(transaction)
        });
        let Some(transaction) = transaction else {
            return;
        };
        self.dispatch(transaction);
        if typed && text == "/" {
            self.open_slash();
        }
    }

    fn compose(&mut self, text: &str, selected: (usize, usize)) {
        if self.component_is_selected() {
            return;
        }
        if self.composing.is_none() {
            self.composition += 1;
        }
        let range = self.composing.clone();
        let mut transaction = self.state.tr();
        let within = range.clone().map(|range| (range.start, range.end));
        if transaction.insert_text(text, within).is_err() {
            return;
        }
        let end = match range {
            Some(range) => range.start + text.len(),
            None => transaction.selection().to(),
        };
        let start = end.saturating_sub(text.len());
        let doc = transaction.doc().clone();
        let selection = Selection::text(&doc, start + selected.0, start + selected.1);
        transaction.set_selection(selection);
        transaction.meta.composition = Some(self.composition);
        self.dispatch(transaction);
        self.composing = (!text.is_empty()).then_some(start..end);
    }

    fn key(&mut self, key: &str) {
        if self.component_is_selected() && !matches!(key, "Mod-z" | "Mod-Shift-z") {
            if matches!(key, "Backspace" | "Delete") {
                self.run_all(&[Command::DeleteSelection]);
            }
            return;
        }
        let result = handle_key(&self.state, key);
        self.set_state(result.state);
        if result.edit_link {
            self.events.push(Event::EditLink);
        }
        if result.handled {
            return;
        }
        let selection = self.state.selection;
        let doc = &self.state.doc;
        let other = match key {
            "Backspace" => text::prev_grapheme(doc, selection.head),
            "Delete" => text::next_grapheme(doc, selection.head),
            _ => return,
        };
        let range = match other {
            _ if !selection.empty() => selection.from()..selection.to(),
            Some(other) => other.min(selection.head)..other.max(selection.head),
            None => return,
        };
        let mut transaction = self.state.tr();
        if transaction.delete(range.start, range.end).is_ok() {
            self.dispatch(transaction);
        }
    }

    fn select(&mut self, selection: Selection) {
        let mut transaction = self.state.tr();
        transaction.set_selection(selection);
        self.dispatch(transaction);
    }

    fn set_link(&mut self, href: String) {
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
        self.run_all(&[whole, change]);
    }

    fn write_at(&mut self, position: usize) {
        let doc = &self.state.doc;
        let valid = doc.resolve(position).is_ok_and(|at| gap_valid(&at));
        if !valid {
            return;
        }
        let paragraph = Node::new(NodeKind::Paragraph, Attrs::new(), Vec::new());
        let mut transaction = self.state.tr();
        let blank = vec![Arc::new(paragraph)];
        if transaction.replace_with(position, position, blank).is_ok() {
            transaction.set_selection(Selection::cursor(position + 1));
            self.dispatch(transaction);
        }
    }

    fn paste(&mut self, input: &PasteInput) {
        if self.component_is_selected() {
            return;
        }
        if let (_, Some(transaction)) = clipboard::paste(&self.state, input) {
            self.dispatch(transaction);
        }
    }
}

/// Inserting things.
impl BodySession {
    fn insertable(&self) -> Vec<SlashItem> {
        let holder = components::holder(&self.state.doc, self.state.selection.from());
        let usual = holder.map_or(Vec::new(), |holder| self.usage.of_name(&holder));
        slash_items(&usual, &self.around.listed)
    }

    fn open_slash(&mut self) {
        let Some(start) = slash::opened(&self.state) else {
            return;
        };
        self.slash = Some(Slash {
            start,
            items: self.insertable(),
            query: String::new(),
        });
    }

    fn follow_slash(&mut self) {
        let Some(open) = &mut self.slash else {
            return;
        };
        match slash::query(&self.state, open.start) {
            Some(query) => open.query = query,
            None => self.slash = None,
        }
    }

    fn found(items: &[SlashItem], query: &str) -> Vec<Insertable> {
        let index = |item: &SlashItem| items.iter().position(|other| std::ptr::eq(other, item));
        let found = slash::found(items, query).into_iter();
        let found = found.filter_map(|item| {
            Some(Insertable {
                index: index(item)?,
                label: item.label.clone(),
                icon: item.icon,
            })
        });
        found.collect()
    }

    fn pick(&mut self, index: usize) {
        let open = self.slash.take();
        let typed = open.as_ref().map(|open| open.start);
        let items = open.map_or_else(|| self.insertable(), |open| open.items);
        let Some(item) = items.into_iter().nth(index) else {
            return;
        };
        let head = self.state.selection.head;
        let remove = typed.map(|start| Command::DeleteRange {
            from: start,
            to: head,
        });
        match item.adds {
            Adds::Block(command) => {
                let chain: Vec<_> = remove.into_iter().chain([command]).collect();
                self.run_all(&chain);
            }
            Adds::Media => {
                self.run_all(remove.as_slice());
                self.events.push(Event::PickMedia);
            }
            Adds::Html => {
                self.run_all(remove.as_slice());
                self.insert_html();
            }
            Adds::Component(component) => {
                let typed = match typed {
                    Some(start) => slash::typed(&self.state, start),
                    None => head..head,
                };
                self.add_typed(&component, typed);
            }
        }
    }

    /// Adds a component for what was typed, which goes.
    fn add_typed(&mut self, component: &ComponentRef, typed: Range<usize>) {
        let selection = self.state.selection;
        let place = match selection.is_node() || selection.is_gap() {
            true => Some((selection.to()..selection.to(), true)),
            false => slash::block_place(&self.state, &typed),
        };
        let Some((place, whole)) = place else {
            return;
        };
        if !whole && !typed.is_empty() {
            let (from, to) = (typed.start, typed.end);
            self.run_all(&[Command::DeleteRange { from, to }]);
        }
        self.add_component(component, place);
    }

    /// The name for a component here, once it's imported, and how it's written.
    fn import(&mut self, component: &ComponentRef) -> Option<(String, TagForm)> {
        let source = self.context.component_source(&self.syntax)?;
        let (path, doc) = (&self.context.path, self.state.doc.clone());
        let name = (self.imports).add_component(component, source, path, &doc, &NativeIo);
        Some((name, source.form()))
    }

    fn add_component(&mut self, component: &ComponentRef, place: Range<usize>) {
        let Some((name, form)) = self.import(component) else {
            return;
        };
        let node = components::new_block(&name, form, self.around.components.get(&name));
        if let Ok(node) = serde_json::from_value(node) {
            self.insert_component_node(place, Arc::new(node));
        }
    }

    fn insert_component_node(&mut self, place: Range<usize>, node: Arc<Node>) {
        let at = place.start;
        let Some(transaction) = components::insertion(&self.state, place, node) else {
            return;
        };
        self.dispatch(transaction);
        if let Some(id) = self.ids.at(at) {
            self.events.push(Event::Added { id: id.0 });
        }
    }

    fn insert_content(&mut self, content: Value) {
        let insert = Command::InsertContent {
            content: Content::Json(content),
            options: InsertOptions {
                update_selection: true,
            },
        };
        self.run_all(&[Command::Focus { pos: None }, insert]);
    }

    fn insert_html(&mut self) {
        let before = self.ids.newest();
        self.insert_content(components::new_html(components::inserts_inline(
            &self.state,
        )));
        self.show_added(before);
    }

    /// Opens what was just inserted, if it has a name of its own.
    fn show_added(&mut self, before: NodeId) {
        let id = self.ids.newest();
        if id != before && self.ids.position(id).is_some() {
            self.events.push(Event::Added { id: id.0 });
        }
    }

    /// Where the caret is: in the text, or as a block.
    fn insert_component(&mut self, component: &ComponentRef) {
        if !components::inserts_inline(&self.state) {
            let head = self.state.selection.head;
            return self.add_typed(component, head..head);
        }
        let Some((name, form)) = self.import(component) else {
            return;
        };
        let schema = self.around.components.get(&name);
        let before = self.ids.newest();
        self.insert_content(components::new_inline(&name, form, schema));
        self.show_added(before);
    }

    fn insert_media(&mut self, picks: Vec<MediaPick>) {
        for pick in picks {
            self.insert_content(media_editor_content(&pick));
        }
    }
}

/// Components and other nodes.
impl BodySession {
    fn act(&mut self, id: u64, act: Act) {
        let Some((position, node)) = self.node(id) else {
            return;
        };
        let end = position + node.node_size();
        match act {
            Act::Delete => {
                let mut transaction = self.state.tr();
                if transaction.delete(position, end).is_ok() {
                    self.dispatch(transaction);
                }
            }
            Act::MoveUp | Act::MoveDown => {
                let down = act == Act::MoveDown;
                if let Some(target) = components::step(&self.state.doc, position, down) {
                    self.move_node(id, target);
                }
            }
            Act::Duplicate => self.insert_component_node(end..end, node),
        }
    }

    fn add(&mut self, place: Place, component: Option<ComponentRef>) {
        let Some((position, node)) = self.node(place.id) else {
            return;
        };
        match component {
            Some(component) => {
                if let Some(range) = components::place(&node, position, place.spot) {
                    self.add_component(&component, range);
                }
            }
            // Which one is asked first. What's there may change until it's chosen.
            None => self.events.push(Event::PickComponent {
                place: Some(place),
                inside: match place.spot {
                    Spot::Inside(_) => Some(attr(&node, "name").to_string()),
                    Spot::Above | Spot::Below => components::holder(&self.state.doc, position),
                },
            }),
        }
    }

    /// The places between blocks that take this node, and where it wouldn't stay
    /// where it is.
    fn places(&self, id: u64) -> Vec<usize> {
        let Some((position, node)) = self.node(id) else {
            return Vec::new();
        };
        let kind = match node.is_inline() {
            true => NodeKind::Paragraph,
            false => node.kind,
        };
        let own = position..=position + node.node_size();
        let mut places = Vec::new();
        self.find_places(&self.state.doc, 0, kind, &own, &mut places);
        places
    }

    fn find_places(
        &self,
        parent: &Node,
        start: usize,
        kind: NodeKind,
        own: &std::ops::RangeInclusive<usize>,
        places: &mut Vec<usize>,
    ) {
        // Lists and quotes are text to most people, who drop beside them.
        let open = matches!(parent.kind, NodeKind::Doc | NodeKind::MdxSlot);
        let mut position = start;
        for (index, child) in parent.content.iter().enumerate() {
            if open && !own.contains(&position) && parent.can_replace_with(index, index, kind, None)
            {
                places.push(position);
            }
            let holds = matches!(child.kind, NodeKind::MdxComponent | NodeKind::MdxSlot);
            if holds && position != *own.start() {
                self.find_places(child, position + 1, kind, own, places);
            }
            position += child.node_size();
        }
        let count = parent.content.len();
        if open && !own.contains(&position) && parent.can_replace_with(count, count, kind, None) {
            places.push(position);
        }
    }

    fn move_node(&mut self, id: u64, to: usize) {
        let Some((position, _)) = self.node(id) else {
            return;
        };
        let Some((transaction, now)) = components::movement(&self.state, position, to) else {
            return;
        };
        self.dispatch(transaction);
        if let Some(id) = self.ids.at(now) {
            self.events.push(Event::Moved { id: id.0 });
        }
    }

    fn rows(&self, node: &Node) -> Option<(Vec<PropRow>, Vec<MdxProp>, TagForm)> {
        let (form, props, _) = written(node);
        let props = props?;
        let schema = self.around.components.get(attr(node, "name"));
        Some((prop_rows(schema, &props, form), props, form))
    }

    fn form(&self, id: u64) -> Option<NodeForm> {
        let (_, node) = self.node(id)?;
        if node.kind == NodeKind::MdxComponent {
            let name = attr(&node, "name");
            return Some(match self.rows(&node) {
                Some((rows, props, form)) => self.props_form(name, &rows, &props, form),
                None => NodeForm {
                    name: name.to_string(),
                    source: Some(attr(&node, "propsSource").trim().to_string()),
                    fixed: true,
                    ..NodeForm::default()
                },
            });
        }
        let source = attr(&node, "source");
        let component =
            inline_component(source, &self.syntax).filter(|_| node.kind == NodeKind::RawInline);
        let Some(component) = component else {
            let name = match node.kind {
                NodeKind::HtmlBlock | NodeKind::HtmlInline => "HTML",
                _ => "Source",
            };
            return Some(NodeForm {
                name: name.to_string(),
                source: Some(source.to_string()),
                ..NodeForm::default()
            });
        };
        let (block, tag) = (component.block, component.form);
        let schema = self.around.components.get(&block.name);
        let Some(props) = component_params(&block.props_source, tag) else {
            return Some(NodeForm {
                name: block.name,
                source: Some(source.to_string()),
                ..NodeForm::default()
            });
        };
        let rows = prop_rows(schema, &props, tag);
        let mut form = self.props_form(&block.name, &rows, &props, tag);
        // What a shortcode is around is in the text itself.
        if tag == TagForm::Jsx {
            form.slots = slot_texts(schema, block.children.as_deref());
        }
        Some(form)
    }

    fn props_form(
        &self,
        name: &str,
        rows: &[PropRow],
        props: &[MdxProp],
        form: TagForm,
    ) -> NodeForm {
        let schema = self.around.components.get(name);
        let declared = schema.map_or(&[][..], |schema| &schema.fields);
        let required = |row: &&PropRow| {
            let field = declared.iter().find(|field| field.name == row.field.name);
            field.is_some_and(|field| field.required == Some(true))
        };
        let name_of = |row: &PropRow| row.field.name.clone();
        let placeholders = rows
            .iter()
            .filter_map(|row| Some((name_of(row), row.declared.clone()?)));
        NodeForm {
            name: name.to_string(),
            fields: rows.iter().map(|row| row.field.clone()).collect(),
            values: prop_values(rows, props, form),
            placeholders: placeholders.collect(),
            read_only: (rows.iter().filter(|row| row.is_read_only()))
                .map(name_of)
                .collect(),
            required: rows.iter().filter(required).map(name_of).collect(),
            unknown: components::unknown_fields(schema),
            source: None,
            fixed: false,
            slots: Vec::new(),
        }
    }

    fn set_form(
        &mut self,
        id: u64,
        values: Option<Map<String, Value>>,
        slots: Option<Vec<SlotText>>,
        source: Option<String>,
    ) {
        let Some((_, node)) = self.node(id) else {
            return;
        };
        if node.kind == NodeKind::MdxComponent {
            let (Some(values), Some((rows, props, form))) = (values, self.rows(&node)) else {
                return;
            };
            let before = prop_values(&rows, &props, form);
            let values = ordered(values, &before);
            let edited = edited_props(&rows, &props, &before, &values, form);
            if edited == props {
                return;
            }
            let (_, _, content) = written(&node);
            let (props, content) = split_content(&edited, content.as_deref());
            let props = serde_json::to_value(props).unwrap_or(Value::Null);
            let mut attrs = vec![("props", props), ("raw", Value::Null)];
            attrs.extend(content.map(|content| ("content", content.into())));
            return self.set_attrs(id, attrs);
        }
        if let Some(source) = source {
            return self.set_attrs(id, vec![("source", source.into())]);
        }
        let Some(component) = inline_component(attr(&node, "source"), &self.syntax) else {
            return;
        };
        let (block, tag) = (component.block, component.form);
        let mut props = component_params(&block.props_source, tag);
        if let (Some(values), Some(given)) = (values, &props) {
            let rows = prop_rows(self.around.components.get(&block.name), given, tag);
            let before = prop_values(&rows, given, tag);
            let values = ordered(values, &before);
            props = Some(edited_props(&rows, given, &before, &values, tag));
        }
        let children = match slots {
            Some(slots) => children_source(&slots),
            None => block.children,
        };
        let (name, was) = (&block.name, &block.props_source);
        let source = inline_source(name, tag, props.as_deref(), was, children.as_deref());
        self.set_attrs(id, vec![("source", source.into())]);
    }
}

/// Drawing.
impl BodySession {
    /// The file that an image in the document is, or its address on the web.
    fn image_path(&self, src: &str) -> Option<String> {
        if src.is_empty() || src.starts_with("data:") {
            return None;
        }
        if is_remote_media_url(src) {
            return Some(src.to_string());
        }
        let reference = Reference {
            root: &self.context.root,
            config: &self.context.config,
            document: Some(&self.context.path),
            field: &Field::default(),
            values: &self.context.values,
            value: src,
        };
        // Nothing else is any of the page's business.
        let root = normalized(Path::new(&self.context.root));
        (reference.file()).filter(|file| normalized(Path::new(file)).starts_with(&root))
    }

    fn facts(&mut self, node: &Arc<Node>) -> Facts {
        let address = Arc::as_ptr(node) as usize;
        if let Some((_, facts)) = self.facts.get(&address) {
            return facts.clone();
        }
        let facts = self.read_facts(node);
        self.facts.insert(address, (node.clone(), facts.clone()));
        facts
    }

    fn read_facts(&self, node: &Node) -> Facts {
        let name = attr(node, "name");
        let Some((rows, props, tag)) = self.rows(node) else {
            return Facts {
                name: name.to_string(),
                has_props: true,
                ..Facts::default()
            };
        };
        let fields = rows.iter().map(|row| row.field.clone()).collect();
        let values = prop_values(&rows, &props, tag);
        let context = &*self.context;
        let mut form = Form::props(&context.path, fields, values);
        form.set_entry(context.entry().cloned());
        form.set_template_values(Some(context.values.clone()));
        let shown = form.rows(&FormContext {
            config: &context.config,
            root: &context.root,
            groups: self.around.groups.as_deref().unwrap_or_default(),
            project: &context.project,
            developer_mode: false,
            choices: None,
        });
        let given = |name: &str| props.iter().any(|prop| prop.name == name);
        let schema: Option<&ComponentFields> = self.around.components.get(name);
        let mut facts = read_facts(name, schema, &shown, given);
        facts.has_props = !shown.is_empty();
        let pictured = shown.iter().find_map(|row| {
            let (path, picks) = match &row.control {
                Control::Image(image) => (image.preview_path.clone()?, image.media.is_some()),
                Control::ImageLibraryReference { value, library } => {
                    let entry = value.as_ref()?.as_str()?;
                    let pictures = self.around.pictures.as_ref()?.get(&library.collection)?;
                    (pictures.get(entry)?.clone(), true)
                }
                _ => return None,
            };
            Some((row.name.clone(), path, picks))
        });
        if let Some((prop, path, picks)) = pictured {
            facts.show_picture(prop, path, picks);
        }
        facts
    }

    /// `base` is where the block at the top of the page starts that this is in.
    fn blocks(&mut self, parent: &Node, start: usize, base: usize) -> Vec<Block> {
        let mut position = start;
        let mut blocks = Vec::with_capacity(parent.content.len());
        for node in &parent.content {
            blocks.push(self.block(node, position, base));
            position += node.node_size();
        }
        blocks
    }

    fn block(&mut self, node: &Arc<Node>, position: usize, base: usize) -> Block {
        let kind = match node.kind {
            NodeKind::Paragraph => BlockKind::Paragraph,
            NodeKind::Heading => BlockKind::Heading,
            NodeKind::CodeBlock => BlockKind::Code,
            NodeKind::Blockquote => BlockKind::Quote,
            NodeKind::BulletList => BlockKind::BulletList,
            NodeKind::OrderedList => BlockKind::OrderedList,
            NodeKind::ListItem => BlockKind::ListItem,
            NodeKind::HorizontalRule => BlockKind::Rule,
            NodeKind::BlockImage => BlockKind::Image,
            NodeKind::MdxComponent => BlockKind::Component,
            NodeKind::HtmlBlock => BlockKind::Html,
            NodeKind::MdxImport => BlockKind::Import,
            NodeKind::MarkdownBlock => BlockKind::Table,
            NodeKind::RawBlock => BlockKind::Raw,
            _ => BlockKind::Group,
        };
        let mut block = Block {
            at: position - base,
            size: node.node_size(),
            kind,
            id: self.ids.at(position).map(|id| id.0),
            level: None,
            first: None,
            checked: node.attrs.get("checked").and_then(Value::as_bool),
            runs: Vec::new(),
            children: Vec::new(),
            image: None,
            label: None,
            source: None,
            table: None,
            component: None,
        };
        match kind {
            BlockKind::Paragraph | BlockKind::Heading | BlockKind::Code => {
                let level = node.attrs.get("level").and_then(Value::as_u64);
                block.level = level.map(|level| level.clamp(1, 6) as u8);
                block.runs = self.runs(node, position + 1);
            }
            BlockKind::OrderedList => {
                block.first = Some(node.attrs.get("start").and_then(Value::as_u64).unwrap_or(1));
                block.children = self.blocks(node, position + 1, base);
            }
            BlockKind::Image => block.image = Some(self.image(node, position)),
            BlockKind::Html => {
                block.label = Some(self.chip(node, position).label);
                block.source = Some(attr(node, "source").to_string());
            }
            BlockKind::Raw => block.source = Some(attr(node, "source").to_string()),
            BlockKind::Import => {
                let statement = attr(node, "statement");
                let names = import_info(statement).names;
                block.label = Some(match names.is_empty() {
                    true => statement.to_string(),
                    false => names.join(", "),
                });
            }
            BlockKind::Table => {
                let source = attr(node, "source");
                block.source = Some(source.to_string());
                block.table = read_table(source).map(|table| TableView {
                    columns: (table.columns.iter())
                        .map(|align| match align {
                            ColumnAlign::Left => "left",
                            ColumnAlign::Center => "center",
                            ColumnAlign::Right => "right",
                        })
                        .collect(),
                    header: table.header,
                    rows: table.rows,
                });
            }
            BlockKind::Component => block.component = Some(self.component(node, position, base)),
            BlockKind::Rule => {}
            BlockKind::Quote | BlockKind::BulletList | BlockKind::ListItem | BlockKind::Group => {
                block.children = self.blocks(node, position + 1, base);
            }
        }
        block
    }

    fn component(&mut self, node: &Arc<Node>, position: usize, base: usize) -> ComponentView {
        let facts = self.facts(node);
        let usual = self.usage.of_name(&facts.name);
        let container = components::is_container(node, !usual.is_empty());
        let title = components::title(&facts, node, container);
        let mut view = ComponentView::new(facts, title);
        view.container = container;
        view.usual = usual;
        let mut start = position + 1;
        for slot in &node.content {
            let mut children = self.blocks(slot, start + 1, base);
            // Their names only tell them apart when they aren't all the same.
            let named = !components::are_alike(slot);
            for component in children.iter_mut().filter_map(|b| b.component.as_mut()) {
                component.named = named;
            }
            view.slots.push(Slot {
                name: Some(attr(slot, "slot").to_string()).filter(|name| !name.is_empty()),
                at: start - base,
                size: slot.node_size(),
                empty: components::slot_is_empty(slot),
                children,
            });
            start += slot.node_size();
        }
        view
    }

    fn image(&self, node: &Node, position: usize) -> Image {
        let src = attr(node, "src");
        Image {
            id: self.ids.at(position).map_or(0, |id| id.0),
            src: src.to_string(),
            alt: attr(node, "alt").to_string(),
            path: self.image_path(src),
        }
    }

    fn chip(&self, node: &Node, position: usize) -> Chip {
        let source = attr(node, "source");
        let component =
            inline_component(source, &self.syntax).filter(|_| node.kind == NodeKind::RawInline);
        let (kind, label) = if let Some(component) = component {
            (ChipKind::Component, component.block.name)
        } else if node.kind == NodeKind::RawInline {
            (ChipKind::Source, short(source))
        } else {
            let trimmed = source.trim();
            let name = scan_html_element(trimmed)
                .filter(|element| element.raw == trimmed)
                .map_or_else(|| "HTML".to_string(), |element| element.name);
            (ChipKind::Html, name)
        };
        Chip {
            id: self.ids.at(position).map_or(0, |id| id.0),
            kind,
            label,
        }
    }

    fn runs(&self, block: &Node, start: usize) -> Vec<Run> {
        let mut position = start;
        let mut runs = Vec::with_capacity(block.content.len());
        for child in &block.content {
            let has = |kind| child.marks.iter().any(|mark| mark.kind == kind);
            let link = child.marks.iter().find(|mark| mark.kind == MarkKind::Link);
            let mut run = Run {
                text: child.text.as_deref().unwrap_or_default().to_string(),
                bold: has(MarkKind::Bold),
                italic: has(MarkKind::Italic),
                strike: has(MarkKind::Strike),
                code: has(MarkKind::Code),
                link: link.map(|link| {
                    let href = link.attrs.get("href").and_then(Value::as_str);
                    href.unwrap_or_default().to_string()
                }),
                ..Run::default()
            };
            match child.kind {
                NodeKind::Text => {}
                NodeKind::HardBreak => run.ends = true,
                NodeKind::Image => run.image = Some(self.image(child, position)),
                _ => run.chip = Some(self.chip(child, position)),
            }
            runs.push(run);
            position += child.node_size();
        }
        runs
    }

    /// What's different from what the app has.
    fn patch(&mut self) -> Option<Patch> {
        let doc = self.state.doc.clone();
        let mut now = Vec::with_capacity(doc.content.len());
        let mut position = 0;
        for node in &doc.content {
            let end = position + node.node_size();
            let mut names = DefaultHasher::new();
            self.ids
                .within(position..end)
                .for_each(|id| id.hash(&mut names));
            now.push((node.clone(), names.finish()));
            position = end;
        }
        let stale = std::mem::take(&mut self.stale);
        let same = |(a, b): &(&Drawn, &Drawn)| !stale && Arc::ptr_eq(&a.0, &b.0) && a.1 == b.1;
        let head = self.drawn.iter().zip(&now).take_while(same).count();
        let rest = self.drawn.len().min(now.len()) - head;
        let tail = (self.drawn.iter().rev().zip(now.iter().rev()))
            .take(rest)
            .take_while(same)
            .count();
        let to = self.drawn.len() - tail;
        if head == to && head == now.len() - tail {
            return None;
        }
        let mut position: usize = now[..head].iter().map(|(node, _)| node.node_size()).sum();
        let mut with = Vec::with_capacity(now.len() - tail - head);
        for (node, _) in &now[head..now.len() - tail] {
            with.push(self.block(node, position, position));
            position += node.node_size();
        }
        self.drawn = now;
        Some(Patch {
            from: head,
            to,
            with,
        })
    }

    fn update(&mut self, before: Option<&Arc<Node>>) -> Update {
        let edited = before.is_some_and(|before| **before != *self.state.doc);
        let blocks = self.patch();
        self.version += 1;
        if self.facts.len() > 4 * self.drawn.len() + 400 {
            self.facts
                .retain(|_, (node, _)| Arc::strong_count(node) > 1);
        }
        Update {
            version: self.version,
            blocks,
            selection: self.state.selection,
            composing: self
                .composing
                .as_ref()
                .map(|range| (range.start, range.end)),
            active: active_state(&self.state),
            can_undo: self.state.undo_depth() > 0,
            can_redo: self.state.redo_depth() > 0,
            edited,
            slash: (self.slash.as_ref()).map(|open| Self::found(&open.items, &open.query)),
            events: std::mem::take(&mut self.events),
            unread: !self.read_once || self.statements() != self.around.imports,
        }
    }

    /// Does what's asked. Everything that can change the page answers with an
    /// [`Update`].
    pub fn handle(&mut self, request: Request) -> Result<Answer, String> {
        let before = self.state.doc.clone();
        let composes = matches!(request, Request::Compose { .. });
        match request {
            Request::Draw => self.drawn.clear(),
            Request::Refresh => {}
            Request::Insert { range, text, typed } => self.insert(range, &text, typed),
            Request::Compose { text, selected } => self.compose(&text, selected),
            Request::EndComposing => self.composing = None,
            Request::Key { key } => self.key(&key),
            Request::Select { anchor, head } => {
                let is_within = |range: &Range<usize>| {
                    [anchor, head]
                        .iter()
                        .all(|at| (range.start..=range.end).contains(at))
                };
                self.composing = self.composing.take().filter(is_within);
                self.select(Selection::text(&before, anchor, head));
            }
            Request::SelectNode { id } => {
                let at = self.ids.position(NodeId(id));
                if let Some(selection) = at.and_then(|at| Selection::node(&before, at)) {
                    self.select(selection);
                }
            }
            Request::Run { commands } => {
                let chain = commands.iter();
                let chain = chain.map(|command| Command::from_json(&command.name, &command.args));
                self.run_all(&chain.collect::<Result<Vec<_>, _>>()?);
            }
            Request::SetLink { href } => self.set_link(href),
            Request::CheckTask { position, checked } => {
                let mut transaction = self.state.tr();
                let set = transaction.set_node_attribute(position, "checked", checked.into());
                if set.is_ok() {
                    self.dispatch(transaction);
                }
            }
            Request::WriteAt { position } => self.write_at(position),
            Request::Act { id, act } => self.act(id, act),
            Request::Add { place, component } => self.add(place, component),
            Request::Places { id } => {
                return Ok(Answer::Places {
                    places: self.places(id),
                })
            }
            Request::Move { id, to } => self.move_node(id, to),
            Request::Insertables { query } => {
                let items = Self::found(&self.insertable(), &query);
                return Ok(Answer::Items { items });
            }
            Request::Pick { index } => self.pick(index),
            Request::CloseSlash => self.slash = None,
            Request::Components { inside } => {
                let framework = self.context.project.kind().framework();
                let listed = self.around.listed.clone();
                let root = &self.context.root;
                let inside = inside.as_deref();
                let choices = components::choices(listed, root, framework, &self.usage, inside);
                return Ok(Answer::Choices { choices });
            }
            Request::InsertComponent { component } => self.insert_component(&component),
            Request::InsertHtml => self.insert_html(),
            Request::InsertMedia { picks } => self.insert_media(picks),
            Request::Form { id } => {
                let form = self.form(id).ok_or("That's no longer in the page.")?;
                return Ok(Answer::Form(Box::new(form)));
            }
            Request::SetForm {
                id,
                values,
                slots,
                source,
            } => self.set_form(id, values, slots, source),
            Request::SetImage { id, src, alt } => {
                // Lines would be Markdown of their own.
                let alt = alt.split_whitespace().collect::<Vec<_>>().join(" ");
                self.set_attrs(id, vec![("src", src.into()), ("alt", alt.into())]);
            }
            Request::Copy => {
                let clip = clipboard::copy(&self.state).unwrap_or_default();
                return Ok(Answer::Clip {
                    text: clip.text,
                    html: clip.html,
                });
            }
            Request::Cut => {
                if let Some((_, transaction)) = clipboard::cut(&self.state) {
                    self.dispatch(transaction);
                }
            }
            Request::Paste { text, html, plain } => self.paste(&PasteInput { text, html, plain }),
            Request::Find { query } => {
                let ranges = search::find(&before, &query, Default::default());
                return Ok(Answer::Ranges { ranges });
            }
            Request::Body => return Ok(Answer::Body { body: self.body() }),
            Request::SetBody { body } => {
                self.set_body(&body);
                // It's what the file has, so there's nothing to save.
                return Ok(Answer::Update(Box::new(self.update(None))));
            }
        }
        // Anything else that changes the text can be where it's composed.
        if !composes && !Arc::ptr_eq(&before, &self.state.doc) {
            self.composing = None;
        }
        Ok(Answer::Update(Box::new(self.update(Some(&before)))))
    }
}

#[cfg(test)]
mod tests;
