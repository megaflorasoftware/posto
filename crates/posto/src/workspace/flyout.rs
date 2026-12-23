//! The menus of the editor pane's two buttons, which choose what it shows: one
//! of the site's files, a folder at a time, or a media library.

use super::Workspace;
use crate::sidebar::SidebarView;
use crate::theme::GUTTER;
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_engine::sidebar_tree::MenuRow;
use std::time::Duration;

/// Before it shows, so that passing over a button doesn't.
const OPEN_DELAY: Duration = Duration::from_millis(120);
/// Before it goes, for the pointer to get from the button to it.
const CLOSE_DELAY: Duration = Duration::from_millis(220);
/// Before another folder takes the place of the one shown, for the pointer to
/// get to that one across the rows between.
const FOLDER_DELAY: Duration = Duration::from_millis(110);
const ROW_HEIGHT: Pixels = px(28.);
const COLUMN_WIDTH: Pixels = px(220.);
const MIN_COLUMN_WIDTH: Pixels = px(120.);
const PADDING: Pixels = px(4.);

/// The flyout as it is, and what it's about to do.
#[derive(Default)]
pub struct Flyout {
    pub view: Option<SidebarView>,
    /// The folders shown, each within the one before.
    path: Vec<usize>,
    /// Where the pointer is. Going from one to the other, it may be on the new
    /// one before it's off the old one.
    over_button: Option<SidebarView>,
    over_flyout: bool,
    /// Opens or closes it.
    toggling: Option<Task<()>>,
    /// Shows another folder, on behalf of the column and row it was pointed at.
    pointing: Option<((usize, usize), Task<()>)>,
}

impl Flyout {
    /// Shows a button's menu, or none.
    fn show(&mut self, view: Option<SidebarView>) {
        *self = Self {
            view,
            over_button: self.over_button,
            ..Self::default()
        };
    }

    pub fn close(&mut self) {
        self.show(None);
    }

    fn show_folder(&mut self, column: usize, folder: Option<usize>) {
        self.path.truncate(column);
        self.path.extend(folder);
        self.pointing = None;
    }
}

impl Workspace {
    /// The pointer went onto a button, or off it.
    pub(super) fn hover_chooser(&mut self, view: SidebarView, on: bool, cx: &mut Context<Self>) {
        let over = &mut self.flyout.over_button;
        if on {
            *over = Some(view);
        } else if *over == Some(view) {
            *over = None;
        }
        self.follow_pointer(cx);
    }

    pub(super) fn press_chooser(&mut self, view: SidebarView, cx: &mut Context<Self>) {
        if self.flyout.view != Some(view) {
            self.flyout.show(Some(view));
            cx.notify();
        }
    }

    /// Opens or closes the flyout for where the pointer is now, in a moment.
    fn follow_pointer(&mut self, cx: &mut Context<Self>) {
        self.flyout.toggling = None;
        let wanted = self.flyout.over_button;
        let shown = self.flyout.view;
        let delay = match (shown, wanted) {
            _ if self.flyout.over_flyout || shown == wanted => return,
            (None, _) => OPEN_DELAY,
            // From one button to the other there's nothing to wait for.
            (Some(_), Some(_)) => {
                self.flyout.show(wanted);
                return cx.notify();
            }
            (Some(_), None) => CLOSE_DELAY,
        };
        self.flyout.toggling = Some(Self::later(delay, cx, move |this| this.flyout.show(wanted)));
    }

    fn later(
        delay: Duration,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Self) + 'static,
    ) -> Task<()> {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update(cx, |this, cx| {
                change(this);
                cx.notify();
            })
            .ok();
        })
    }

    /// The pointer went onto a row, or off it. A folder's rows go beside it.
    fn point_at(
        &mut self,
        (column, row): (usize, usize),
        folder: Option<usize>,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        let flyout = &mut self.flyout;
        if !on {
            if flyout
                .pointing
                .as_ref()
                .is_some_and(|(of, _)| *of == (column, row))
            {
                flyout.pointing = None;
            }
            return;
        }
        flyout.pointing = None;
        if flyout.path.get(column).copied() == folder {
            return;
        }
        // Nothing would go away.
        if flyout.path.len() <= column {
            flyout.show_folder(column, folder);
            return cx.notify();
        }
        let change = Self::later(FOLDER_DELAY, cx, move |this| {
            this.flyout.show_folder(column, folder)
        });
        self.flyout.pointing = Some(((column, row), change));
    }

    pub(super) fn render_flyout(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let view = self.flyout.view?;
        let window_size = window.viewport_size();
        // Under its button.
        let button = self.editor.read(cx).chooser_bounds(view);
        let position = point(button.left(), button.bottom() + px(6.));
        let below = window_size.height - position.y - GUTTER;
        let columns = match view {
            SidebarView::Files => self.file_columns(below, cx),
            SidebarView::Media => vec![self.media_column(cx)],
        };
        let border = cx.theme().border;
        let menu = h_flex()
            .id("flyout")
            .role(Role::Menu)
            .aria_label(match view {
                SidebarView::Files => "Files",
                SidebarView::Media => "Media libraries",
            })
            .max_w(window_size.width - GUTTER * 2.)
            .items_start()
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_color(border)
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .shadow_lg()
            .overflow_hidden()
            .occlude()
            .on_hover(cx.listener(|this, on: &bool, _, cx| {
                this.flyout.over_flyout = *on;
                this.follow_pointer(cx);
            }))
            .children(columns.into_iter().enumerate().map(|(index, column)| {
                div()
                    .flex_shrink(1.)
                    .w(COLUMN_WIDTH)
                    .min_w(MIN_COLUMN_WIDTH)
                    // The columns are as tall as the tallest.
                    .self_stretch()
                    .p(PADDING)
                    .when(index > 0, |column| column.border_l_1().border_color(border))
                    .child(column)
            }));
        let place = anchored().position(position);
        Some(deferred(
            place.snap_to_window_with_margin(GUTTER).child(menu),
        ))
    }

    fn file_columns(&self, room: Pixels, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let path = &self.flyout.path;
        let files = self.files.read(cx);
        // A folder that's gone ends it.
        let columns: Vec<_> = (0..=path.len())
            .map_while(|depth| files.menu_rows(&path[..depth]))
            .collect();
        let entity = cx.entity();
        let room = room - PADDING * 2. - px(2.);
        let build = |(column, rows): (usize, Vec<MenuRow>)| {
            if rows.is_empty() {
                return row(("empty", column), None, "No files".into(), false, cx)
                    .text_color(cx.theme().muted_foreground)
                    .into_any_element();
            }
            let count = rows.len();
            let shown = path.get(column).copied();
            let entity = entity.clone();
            let id = SharedString::from(format!("flyout-files:{:?}", &path[..column]));
            uniform_list(id, count, move |range, _, cx| {
                entity.update(cx, |this, cx| {
                    range
                        .map(|index| this.file_row(column, index, &rows[index], shown, cx))
                        .collect::<Vec<_>>()
                })
            })
            .w_full()
            .h((ROW_HEIGHT * count as f32).min(room))
            .into_any_element()
        };
        columns.into_iter().enumerate().map(build).collect()
    }

    fn file_row(
        &self,
        column: usize,
        index: usize,
        menu_row: &MenuRow,
        shown: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = ("flyout-row", index);
        let place = (column, index);
        match menu_row {
            MenuRow::Folder { label, index } => {
                let folder = Some(*index);
                row(
                    id,
                    Some(IconName::Folder),
                    label.clone().into(),
                    shown == folder,
                    cx,
                )
                .aria_expanded(shown == folder)
                .child(
                    Icon::new(IconName::ChevronRight)
                        .with_size(px(13.))
                        .text_color(cx.theme().muted_foreground),
                )
                .on_hover(
                    cx.listener(move |this, on: &bool, _, cx| {
                        this.point_at(place, folder, *on, cx)
                    }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.flyout.show_folder(column, folder);
                    cx.notify();
                }))
                .into_any_element()
            }
            MenuRow::File { key, label, file } => {
                let active = self.files.read(cx).active() == Some(key.as_str());
                let file = file.clone();
                row(
                    id,
                    Some(IconName::FileText),
                    label.clone().into(),
                    active,
                    cx,
                )
                .on_hover(
                    cx.listener(move |this, on: &bool, _, cx| this.point_at(place, None, *on, cx)),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.flyout.close();
                    this.open_file((*file).clone(), true, window, cx);
                    cx.notify();
                }))
                .into_any_element()
            }
        }
    }

    fn media_column(&self, cx: &mut Context<Self>) -> AnyElement {
        let tabs = self.media.as_ref().map(|media| media.read(cx).tabs(cx));
        let shown = self.editor.read(cx).library(cx).map(str::to_string);
        let rows = tabs.unwrap_or_default().into_iter().enumerate();
        v_flex()
            .w_full()
            .children(rows.map(|(index, tab)| {
                row(
                    ("flyout-library", index),
                    Some(IconName::Images),
                    tab.label.clone().into(),
                    shown.as_deref() == Some(tab.value.as_str()),
                    cx,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_library(tab.clone(), None, window, cx)
                }))
            }))
            .into_any_element()
    }
}

fn row(
    id: impl Into<ElementId>,
    icon: Option<IconName>,
    label: SharedString,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let (hover, selected) = (theme.list_hover, theme.sidebar_accent);
    h_flex()
        .id(id)
        .role(Role::MenuItem)
        .aria_label(label.clone())
        .w_full()
        .h(ROW_HEIGHT)
        .px_2()
        .gap_1p5()
        .rounded(theme.radius)
        .text_size(px(13.))
        .cursor_pointer()
        .map(|row| match on {
            true => row.bg(selected),
            false => row.hover(move |row| row.bg(hover)),
        })
        .children(icon.map(|icon| {
            Icon::new(icon)
                .with_size(px(14.))
                .text_color(theme.muted_foreground)
        }))
        .child(div().flex_1().min_w_0().truncate().child(label))
}
