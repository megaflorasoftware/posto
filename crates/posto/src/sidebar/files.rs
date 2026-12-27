use crate::preview::WebPreview;
use crate::theme::{ActiveColors as _, Token, RADIUS, RADIUS_SMALL};
use crate::ui::{row_muted, RowStates as _};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_core::project::layout::SiteLayout;
use posto_core::{Collection, FileEntry, FileGroup, SiteConfig};
use posto_engine::notices::Notice;
use posto_engine::sidebar_tree::{
    can_create_file_in_group, menu_rows, orderable_collections, tree_cursor, tree_step,
    visible_rows, DisplayGroup, DisplayGroupNode, MenuRow, OpenFolders, TreeKey, TreeRow,
    TreeRowContent, TreeStep,
};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

const ROW_HEIGHT: Pixels = px(28.);
const INDENT: Pixels = px(14.);

pub enum FilesEvent {
    Open(Arc<FileEntry>),
    Delete(Arc<FileEntry>),
    NewFile(FileGroup),
    CollectionSettings(Arc<Collection>, Vec<FileEntry>),
    /// Developer mode: the order of collections.
    CollectionOrder,
}

/// The site's files as a tree.
pub struct FilesSidebar {
    root: String,
    layout: SiteLayout,
    tree: Arc<Vec<DisplayGroupNode>>,
    open: OpenFolders,
    rows: Rc<Vec<TreeRow>>,
    /// Key of the file being edited.
    active: Option<String>,
    /// The row whose delete button was pressed once.
    confirming_delete: Option<Arc<FileEntry>>,
    developer_mode: bool,
    /// How many collections the order dialog would list.
    orderable: usize,
    /// What there is to know about the project and its schemas.
    notices: Vec<Notice>,
    scroll: UniformListScrollHandle,
    /// The tree takes one stop of Tab; arrow keys move between its rows.
    focus: FocusHandle,
    /// Key of the row the keyboard is on.
    cursor: Option<String>,
    /// The "Delete?" button, which a keyboard user lands on.
    confirm_focus: FocusHandle,
}

impl EventEmitter<FilesEvent> for FilesSidebar {}

impl FilesSidebar {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let confirm_focus = cx.focus_handle();
        // As the old one reset on blur: leaving "Delete?" for anything else
        // cancels it.
        cx.on_blur(&confirm_focus, window, |this, _, cx| {
            this.confirming_delete = None;
            cx.notify();
        })
        .detach();
        Self {
            root: String::new(),
            layout: SiteLayout::default(),
            tree: Arc::default(),
            open: OpenFolders::default(),
            rows: Rc::default(),
            active: None,
            confirming_delete: None,
            developer_mode: false,
            orderable: 0,
            notices: Vec::new(),
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle().tab_stop(true),
            cursor: None,
            confirm_focus,
        }
    }

    pub fn set_files(
        &mut self,
        root: &str,
        tree: Arc<Vec<DisplayGroupNode>>,
        config: &SiteConfig,
        cx: &mut Context<Self>,
    ) {
        if self.root != root {
            self.root = root.to_string();
            self.open = OpenFolders::default();
        }
        self.layout = config.layout.clone();
        self.tree = tree;
        self.orderable = orderable_collections(Some(config)).len();
        self.refresh_rows(cx);
    }

    pub fn set_notices(&mut self, notices: Vec<Notice>, cx: &mut Context<Self>) {
        self.notices = notices;
        cx.notify();
    }

    /// What's in the folder that `path` leads to.
    pub fn menu_rows(&self, path: &[usize]) -> Option<Vec<MenuRow>> {
        menu_rows(&self.tree, path)
    }

    /// Key of the file being edited.
    pub fn active(&self) -> Option<&str> {
        self.active.as_deref()
    }

    pub fn set_active(&mut self, key: Option<String>, cx: &mut Context<Self>) {
        if self.active != key {
            // The keyboard starts again from the file now open.
            self.cursor = None;
        }
        self.active = key;
        cx.notify();
    }

    pub fn set_developer_mode(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.developer_mode != enabled {
            self.developer_mode = enabled;
            cx.notify();
        }
    }

    fn refresh_rows(&mut self, cx: &mut Context<Self>) {
        self.rows = Rc::new(visible_rows(&self.tree, &self.open));
        cx.notify();
    }

    fn cursor_index(&self) -> Option<usize> {
        tree_cursor(&self.rows, self.cursor.as_deref(), self.active.as_deref())
    }

    fn render_rows(
        &self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let rows = self.rows.clone();
        let focused = self.focus.contains_focused(window, cx);
        // Marked only for the keyboard, as `:focus-visible` would.
        let cursor = self
            .cursor_index()
            .filter(|_| focused && window.last_input_was_keyboard());
        let start = range.start;
        rows[range]
            .iter()
            .enumerate()
            .map(|(offset, row)| {
                let line = Line {
                    row,
                    active: match &row.content {
                        TreeRowContent::File { file, .. } => {
                            self.active.as_deref() == Some(file.key())
                        }
                        TreeRowContent::Directory { .. } => false,
                    },
                    at_cursor: Some(start + offset) == cursor,
                    // Its buttons take Tab after the tree while it has the keyboard.
                    tabbable: focused && Some(start + offset) == self.cursor_index(),
                };
                match &row.content {
                    TreeRowContent::Directory { display, open } => {
                        self.directory(line, display, *open, cx).into_any_element()
                    }
                    TreeRowContent::File { file, pinned, .. } => {
                        self.file(line, file, *pinned, cx).into_any_element()
                    }
                }
            })
            .collect()
    }

    /// Arrow keys, Home and End move between rows; Enter and Space open a
    /// file or a folder.
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.modified() {
            return;
        }
        let Some(cursor) = self.cursor_index() else {
            return;
        };
        let key = match event.keystroke.key.as_str() {
            "up" => TreeKey::Up,
            "down" => TreeKey::Down,
            "left" => TreeKey::Left,
            "right" => TreeKey::Right,
            "home" => TreeKey::Home,
            "end" => TreeKey::End,
            "enter" | "space" if self.focus.is_focused(window) => {
                cx.stop_propagation();
                return self.activate(cursor, cx);
            }
            _ => return,
        };
        cx.stop_propagation();
        // From one of a row's buttons, the keyboard goes back to the rows,
        // which leaves a "Delete?" unanswered.
        self.focus.focus(window, cx);
        self.confirming_delete = None;
        match tree_step(&self.rows, cursor, key) {
            TreeStep::Focus(index) => {
                self.cursor = self.rows.get(index).map(|row| row.key.clone());
                self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
                cx.notify();
            }
            TreeStep::SetOpen(index, open) => self.set_open(index, open, cx),
            TreeStep::Stay => cx.notify(),
        }
    }

    fn activate(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        match &row.content {
            TreeRowContent::Directory { open, .. } => self.set_open(index, !open, cx),
            TreeRowContent::File { file, .. } => cx.emit(FilesEvent::Open(file.clone())),
        }
    }

    fn set_open(&mut self, index: usize, open: bool, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get(index) {
            let key = row.key.clone();
            self.open.set(&key, open);
            self.cursor = Some(key);
            self.refresh_rows(cx);
        }
    }

    fn directory(
        &self,
        line: Line,
        display: &Arc<DisplayGroup>,
        open: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let row = line.row;
        let group = &display.group;
        let icon = if open {
            IconName::FolderOpen
        } else {
            IconName::Folder
        };
        let settings = display
            .collection
            .clone()
            .filter(|_| self.developer_mode && display.exact);
        row_base(&line, cx)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(cx.color(Token::TextMuted))
            .aria_expanded(open)
            .on_click(cx.listener({
                let key = row.key.clone();
                move |this, _, _, cx| {
                    this.open.set(&key, !open);
                    this.cursor = Some(key.clone());
                    this.refresh_rows(cx);
                }
            }))
            .child(row_icon(icon, false, cx))
            .child(row_label(row, group.label.clone()))
            .when(
                can_create_file_in_group(&self.root, &self.layout, display),
                |row| {
                    let label = format!("New file in {}", group.label);
                    row.child(
                        row_action("new", IconName::Plus, label, "New file", &line, cx).on_click(
                            cx.listener({
                                let display = display.clone();
                                move |_, _, _, cx| {
                                    cx.stop_propagation();
                                    cx.emit(FilesEvent::NewFile(display.group.clone()));
                                }
                            }),
                        ),
                    )
                },
            )
            .when_some(settings, |row, collection| {
                let label = format!("Settings for {}", group.label);
                let action = row_action(
                    "settings",
                    IconName::SlidersHorizontal,
                    label,
                    "Collection settings",
                    &line,
                    cx,
                );
                row.child(action.on_click(cx.listener({
                    let display = display.clone();
                    move |_, _, _, cx| {
                        cx.stop_propagation();
                        let files = display.group.files.clone();
                        cx.emit(FilesEvent::CollectionSettings(collection.clone(), files));
                    }
                })))
            })
    }

    fn file(
        &self,
        line: Line,
        file: &Arc<FileEntry>,
        pinned: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let row = line.row;
        // Another entry can have the row since.
        let confirming = self.confirming_delete.as_ref();
        let confirming = confirming.is_some_and(|asked| asked.is_same(file));
        let delete = if confirming {
            div()
                .id("confirm-delete")
                .track_focus(&self.confirm_focus)
                .role(Role::Button)
                .aria_label(format!("Confirm deleting {}", file.name))
                .flex_none()
                .px_1p5()
                .rounded(RADIUS_SMALL)
                .bg(cx.color(Token::BackgroundModifierError))
                .text_color(cx.color_on(Token::BackgroundModifierError))
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .child("Delete?")
                // The pointer is already here, since this replaces the ×.
                // Leaving without clicking cancels.
                .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                    if !hovered {
                        if this.confirm_focus.is_focused(window) {
                            this.focus.focus(window, cx);
                        }
                        this.confirming_delete = None;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener({
                    let file = file.clone();
                    move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.confirming_delete = None;
                        cx.emit(FilesEvent::Delete(file.clone()));
                    }
                }))
        } else {
            let label = format!("Delete {}", file.name);
            row_action("delete", IconName::X, label.clone(), label, &line, cx)
                .when(!line.at_cursor && !line.tabbable, |action| {
                    action
                        .invisible()
                        .group_hover("row", |style| style.visible())
                })
                .on_click(cx.listener({
                    let file = file.clone();
                    move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.confirming_delete = Some(file.clone());
                        // A keyboard user lands on it, to press it again.
                        if window.last_input_was_keyboard() {
                            this.confirm_focus.focus(window, cx);
                        }
                        cx.notify();
                    }
                }))
        };
        row_base(&line, cx)
            .row_states(line.active, cx)
            .aria_selected(line.active)
            .on_click(cx.listener({
                let (file, key) = (file.clone(), row.key.clone());
                move |this, _, _, cx| {
                    this.cursor = Some(key.clone());
                    cx.emit(FilesEvent::Open(file.clone()))
                }
            }))
            .child(row_icon(IconName::FileText, line.active, cx))
            .child(row_label(row, file.name.clone()))
            .when(pinned, |row| {
                row.child(row_icon(IconName::Pin, line.active, cx))
            })
            .child(delete)
    }
}

impl FilesSidebar {
    /// Opens the order of collections, as the old sidebar's footer did.
    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let foreground = cx.color(Token::TextNormal);
        h_flex()
            .id("collection-order")
            .role(Role::Button)
            .aria_label("Collection settings")
            .focusable()
            .tab_index(0)
            .flex_none()
            .mb_2()
            .px_1()
            .py_1p5()
            .gap_1p5()
            .border_t_1()
            .border_color(cx.color(Token::BackgroundModifierBorder))
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(cx.color(Token::TextMuted))
            .hover(move |style| style.text_color(foreground))
            .child(Icon::new(IconName::SlidersHorizontal).size(px(13.)))
            .child("Collection settings")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(FilesEvent::CollectionOrder)))
    }
}

/// What to know about the site: one row that opens the list.
fn site_notices(notices: Rc<Vec<Notice>>, cx: &App) -> impl IntoElement {
    let count = notices.len();
    let noun = if count == 1 { "notice" } else { "notices" };
    let label = SharedString::from(format!("{count} site {noun}"));
    let trigger = Button::new("site-notices-button")
        .ghost()
        .small()
        .icon(Icon::new(IconName::TriangleAlert).text_color(cx.color(Token::TextWarning)))
        .label(label.clone())
        .accessibility_label(label.clone());
    h_flex().flex_none().mb_2().child(
        Popover::new("site-notices")
            .anchor(Anchor::BottomLeft)
            .trigger(trigger)
            .content(move |_, _, cx| {
                let warning = cx.color(Token::TextWarning);
                v_flex()
                    .id("site-notices-list")
                    .role(Role::Group)
                    .aria_label(label.clone())
                    // Where the preview covers menus, this stays off it.
                    .w(px(if WebPreview::ALWAYS_ON_TOP {
                        200.
                    } else {
                        340.
                    }))
                    .max_h(px(420.))
                    .overflow_y_scroll()
                    .gap_3()
                    .children(notices.iter().map(|notice| {
                        let subject = notice.diagnostic.collection.clone();
                        v_flex()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(warning)
                                    .child(subject.unwrap_or_else(|| "Project".to_string())),
                            )
                            .child(div().text_sm().child(notice.diagnostic.message.clone()))
                    }))
            }),
    )
}

/// One row as drawn: whether the keyboard is on it.
#[derive(Clone, Copy)]
struct Line<'a> {
    row: &'a TreeRow,
    /// It's the open file's.
    active: bool,
    /// The keyboard is on it, so it's marked.
    at_cursor: bool,
    /// Its buttons are in the Tab order.
    tabbable: bool,
}

/// A row's frame: its indentation, with a guide line per level above it.
fn row_base(line: &Line, cx: &App) -> Stateful<Div> {
    let row = line.row;
    let (border, ring) = (
        cx.color(Token::BackgroundModifierBorder),
        cx.color(Token::BackgroundModifierBorderFocus),
    );
    h_flex()
        .id(SharedString::from(row.key.clone()))
        .role(Role::TreeItem)
        .aria_label(row.label.clone())
        // The tree keeps the keyboard; VoiceOver follows this row.
        .when(line.at_cursor, |row| {
            row.aria_active_descendant().border_1().border_color(ring)
        })
        .group("row")
        .relative()
        .w_full()
        .h(ROW_HEIGHT)
        .pl(px(6.) + INDENT * row.depth as f32)
        .pr_1()
        .gap_1p5()
        .rounded(RADIUS)
        .text_sm()
        .children((0..row.depth).map(|level| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(12.) + INDENT * level as f32)
                .w(px(1.))
                .bg(border)
        }))
}

fn row_icon(icon: IconName, on: bool, cx: &App) -> Icon {
    Icon::new(icon)
        .size(px(13.))
        .flex_none()
        .text_color(row_muted(on, cx))
}

/// The row's name, with what it stands for in full on hover: a file's real
/// name, a folder's whole label.
fn row_label(row: &TreeRow, title: String) -> Stateful<Div> {
    let title = SharedString::from(title);
    div()
        .id("label")
        .flex_1()
        .min_w_0()
        .truncate()
        .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx))
        .child(row.label.clone())
}

/// A button on a row. Only the row the keyboard is on puts its buttons in
/// the Tab order, so the tree stays one stop.
fn row_action(
    id: &'static str,
    icon: IconName,
    label: String,
    tooltip: impl Into<SharedString>,
    line: &Line,
    cx: &App,
) -> Stateful<Div> {
    let (foreground, hover) = (
        cx.color(Token::TextNormal),
        cx.color(Token::BackgroundModifierHover),
    );
    let ring = cx.color(Token::BackgroundModifierBorderFocus);
    let tooltip = tooltip.into();
    h_flex()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .when(line.tabbable, |action| action.focusable().tab_index(0))
        .flex_none()
        .size_5()
        .justify_center()
        .rounded(RADIUS_SMALL)
        .text_color(row_muted(line.active, cx))
        .hover(move |style| style.bg(hover).text_color(foreground))
        .focus_visible(move |style| {
            style
                .bg(hover)
                .text_color(foreground)
                .border_1()
                .border_color(ring)
        })
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .child(Icon::new(icon).size(px(13.)))
}

impl Render for FilesSidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Someone who writes `.posto/` by hand needn't be in developer mode.
        let shown = |notice: &&Notice| notice.is_shown(self.developer_mode);
        let notices: Vec<_> = self.notices.iter().filter(shown).cloned().collect();
        v_flex()
            .size_full()
            .child(
                v_flex()
                    .id("files")
                    .role(Role::Tree)
                    .aria_label("Files")
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::on_key))
                    .flex_1()
                    .min_h_0()
                    .child(
                        uniform_list(
                            "file-rows",
                            self.rows.len(),
                            cx.processor(|this, range, window, cx| {
                                this.render_rows(range, window, cx)
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .flex_1()
                        .pb_2(),
                    ),
            )
            .when(self.developer_mode && self.orderable > 1, |sidebar| {
                sidebar.child(self.render_footer(cx))
            })
            .when(!notices.is_empty(), |sidebar| {
                sidebar.child(site_notices(Rc::new(notices), cx))
            })
    }
}
