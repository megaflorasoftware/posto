use crate::preview::WebPreview;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_core::{ContentEntry, Diagnostic, FileEntry, FileGroup, PagesConfig};
use posto_engine::sidebar_tree::{
    can_create_file_in_group, orderable_collections, sidebar_display_tree, visible_rows,
    DisplayGroup, DisplayGroupNode, OpenFolders, TreeRow, TreeRowContent,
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
    CollectionSettings(Arc<ContentEntry>, Vec<FileEntry>),
    /// Developer mode: the order of collections.
    CollectionOrder,
}

/// The site's files as a tree.
pub struct FilesSidebar {
    root: String,
    tree: Vec<DisplayGroupNode>,
    open: OpenFolders,
    rows: Rc<Vec<TreeRow>>,
    /// Key of the file being edited.
    active: Option<String>,
    /// Key of the row whose delete button was pressed once.
    confirming_delete: Option<String>,
    developer_mode: bool,
    /// How many collections the order dialog would list.
    orderable: usize,
    /// What reading the site's schemas had to say.
    notices: Rc<Vec<Diagnostic>>,
    scroll: UniformListScrollHandle,
}

impl EventEmitter<FilesEvent> for FilesSidebar {}

impl FilesSidebar {
    pub fn new(_: &mut Context<Self>) -> Self {
        Self {
            root: String::new(),
            tree: Vec::new(),
            open: OpenFolders::default(),
            rows: Rc::default(),
            active: None,
            confirming_delete: None,
            developer_mode: false,
            orderable: 0,
            notices: Rc::default(),
            scroll: UniformListScrollHandle::new(),
        }
    }

    pub fn set_files(
        &mut self,
        root: &str,
        groups: &[FileGroup],
        config: Option<&PagesConfig>,
        cx: &mut Context<Self>,
    ) {
        if self.root != root {
            self.root = root.to_string();
            self.open = OpenFolders::default();
        }
        self.tree = sidebar_display_tree(groups, config, root);
        self.orderable = orderable_collections(config).len();
        self.notices = Rc::new(
            config
                .and_then(|config| config.diagnostics.clone())
                .unwrap_or_default(),
        );
        self.refresh_rows(cx);
    }

    pub fn set_active(&mut self, key: Option<String>, cx: &mut Context<Self>) {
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

    fn render_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let rows = self.rows.clone();
        rows[range]
            .iter()
            .map(|row| match &row.content {
                TreeRowContent::Directory { display, open } => {
                    self.directory(row, display, *open, cx).into_any_element()
                }
                TreeRowContent::File { file, pinned, .. } => {
                    self.file(row, file, *pinned, cx).into_any_element()
                }
            })
            .collect()
    }

    fn directory(
        &self,
        row: &TreeRow,
        display: &Arc<DisplayGroup>,
        open: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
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
        row_base(row, cx)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(cx.theme().muted_foreground)
            .aria_expanded(open)
            .on_click(cx.listener({
                let key = row.key.clone();
                move |this, _, _, cx| {
                    this.open.set(&key, !open);
                    this.refresh_rows(cx);
                }
            }))
            .child(row_icon(icon, cx))
            .child(row_label(row))
            .when(can_create_file_in_group(&self.root, group), |line| {
                let label = format!("New file in {}", group.label);
                line.child(
                    row_action("new", IconName::Plus, label, cx).on_click(cx.listener({
                        let display = display.clone();
                        move |_, _, _, cx| {
                            cx.stop_propagation();
                            cx.emit(FilesEvent::NewFile(display.group.clone()));
                        }
                    })),
                )
            })
            .when_some(settings, |line, collection| {
                let label = format!("Settings for {}", group.label);
                let action = row_action("settings", IconName::SlidersHorizontal, label, cx);
                line.child(action.on_click(cx.listener({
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
        row: &TreeRow,
        file: &Arc<FileEntry>,
        pinned: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.active.as_deref() == Some(file.key());
        let confirming = self.confirming_delete.as_ref() == Some(&row.key);
        let theme = cx.theme();
        let (hover, selected) = (theme.list_hover, theme.sidebar_accent);
        let delete = if confirming {
            div()
                .id("confirm-delete")
                .role(Role::Button)
                .aria_label(format!("Confirm deleting {}", file.name))
                .flex_none()
                .px_1p5()
                .rounded(px(4.))
                .bg(theme.danger)
                .text_color(theme.danger_foreground)
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .child("Delete?")
                // The pointer is already here, since this replaces the ×.
                // Leaving without clicking cancels.
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    if !hovered {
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
            row_action("delete", IconName::X, format!("Delete {}", file.name), cx)
                .invisible()
                .group_hover("row", |style| style.visible())
                .on_click(cx.listener({
                    let key = row.key.clone();
                    move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.confirming_delete = Some(key.clone());
                        cx.notify();
                    }
                }))
        };
        row_base(row, cx)
            .when(active, |line| line.bg(selected))
            .when(!active, |line| line.hover(move |style| style.bg(hover)))
            .aria_selected(active)
            .on_click(cx.listener({
                let file = file.clone();
                move |_, _, _, cx| cx.emit(FilesEvent::Open(file.clone()))
            }))
            .child(row_icon(IconName::FileText, cx))
            .child(row_label(row))
            .when(pinned, |line| line.child(row_icon(IconName::Pin, cx)))
            .child(delete)
    }
}

impl FilesSidebar {
    /// Opens the order of collections, as the old sidebar's footer did.
    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let foreground = theme.foreground;
        h_flex()
            .id("collection-order")
            .role(Role::Button)
            .aria_label("Collection settings")
            .flex_none()
            .mx_2()
            .mb_2()
            .px_1()
            .py_1p5()
            .gap_1p5()
            .border_t_1()
            .border_color(theme.border)
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.muted_foreground)
            .hover(move |style| style.text_color(foreground))
            .child(Icon::new(IconName::SlidersHorizontal).size(px(13.)))
            .child("Collection settings")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(FilesEvent::CollectionOrder)))
    }
}

/// What to know about the site's schemas, in a popover.
fn schema_notices(notices: Rc<Vec<Diagnostic>>, cx: &App) -> impl IntoElement {
    let count = notices.len();
    let noun = if count == 1 { "notice" } else { "notices" };
    let label = SharedString::from(format!("{count} schema {noun}"));
    let trigger = Button::new("schema-notices-button")
        .ghost()
        .small()
        .icon(Icon::new(IconName::TriangleAlert).text_color(cx.theme().warning))
        .label(label.clone())
        .accessibility_label(label.clone());
    h_flex().flex_none().mx_2().mb_2().child(
        Popover::new("schema-notices")
            .anchor(Anchor::BottomLeft)
            .trigger(trigger)
            .content(move |_, _, cx| {
                let warning = cx.theme().warning;
                v_flex()
                    .id("schema-notices-list")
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
                        let subject = notice.collection.clone();
                        v_flex()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(warning)
                                    .child(subject.unwrap_or_else(|| "Project".to_string())),
                            )
                            .child(div().text_sm().child(notice.message.clone()))
                    }))
            }),
    )
}

/// A row's frame: its indentation, with a guide line per level above it.
fn row_base(row: &TreeRow, cx: &App) -> Stateful<Div> {
    let border = cx.theme().border;
    h_flex()
        .id(SharedString::from(row.key.clone()))
        .role(Role::TreeItem)
        .aria_label(row.label.clone())
        .group("row")
        .relative()
        .w_full()
        .h(ROW_HEIGHT)
        .pl(px(6.) + INDENT * row.depth as f32)
        .pr_1()
        .gap_1p5()
        .rounded(px(5.))
        .text_size(px(13.))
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

fn row_icon(icon: IconName, cx: &App) -> Icon {
    Icon::new(icon)
        .size(px(13.))
        .flex_none()
        .text_color(cx.theme().muted_foreground)
}

fn row_label(row: &TreeRow) -> Div {
    div().flex_1().min_w_0().truncate().child(row.label.clone())
}

fn row_action(id: &'static str, icon: IconName, label: String, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    let (foreground, hover) = (theme.foreground, theme.foreground.opacity(0.08));
    h_flex()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex_none()
        .size_5()
        .justify_center()
        .rounded(px(4.))
        .text_color(theme.muted_foreground)
        .hover(move |style| style.bg(hover).text_color(foreground))
        .child(Icon::new(icon).size(px(13.)))
}

impl Render for FilesSidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .child(
                v_flex()
                    .id("files")
                    .role(Role::Tree)
                    .aria_label("Files")
                    .flex_1()
                    .min_h_0()
                    .child(
                        uniform_list(
                            "file-rows",
                            self.rows.len(),
                            cx.processor(|this, range, _, cx| this.render_rows(range, cx)),
                        )
                        .track_scroll(&self.scroll)
                        .flex_1()
                        .px_2()
                        .pb_2(),
                    ),
            )
            .when(self.developer_mode && self.orderable > 1, |sidebar| {
                sidebar.child(self.render_footer(cx))
            })
            .when(self.developer_mode && !self.notices.is_empty(), |sidebar| {
                sidebar.child(schema_notices(self.notices.clone(), cx))
            })
    }
}
