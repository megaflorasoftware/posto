//! One window: the open site and how its panes are arranged.

use crate::app::{self, *};
use crate::preview::PreviewPane;
use crate::sidebar::{FilesSidebar, SidebarView};
use crate::theme::{HEADER_HEIGHT, TRAFFIC_LIGHT_INSET};
use crate::ui::{divider, drag_layer, header, icon_button, icon_toggle, Split};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _};
use gpui_kit::{prelude::*, *};
use std::path::{Path, PathBuf};

/// The site a window is editing. `root` is inside `repo_root` when the
/// repository holds several projects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub repo_root: PathBuf,
    pub root: PathBuf,
}

impl Site {
    pub fn name(&self) -> String {
        let name = |path: &Path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        };
        name(&self.root)
            .or_else(|| name(&self.repo_root))
            .unwrap_or_default()
    }
}

pub struct Workspace {
    focus: FocusHandle,
    site: Option<Site>,
    sidebar_open: bool,
    sidebar_view: SidebarView,
    sidebar_split: Entity<Split>,
    editor_split: Entity<Split>,
    files: Entity<FilesSidebar>,
    preview: Entity<PreviewPane>,
    open_file: Option<PathBuf>,
    fullscreen_editor: bool,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let sidebar_split = cx.new(|_| Split::new(100. / 6., 10., 50.));
        let editor_split = cx.new(|_| Split::new(40., 15., 85.));
        for split in [&sidebar_split, &editor_split] {
            cx.observe(split, |_, _, cx| cx.notify()).detach();
        }
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        // Menus are shared by every window, so they follow the focused one.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.update_menus(cx);
            }
        })
        .detach();

        Self {
            focus,
            site: None,
            sidebar_open: true,
            sidebar_view: SidebarView::Files,
            sidebar_split,
            editor_split,
            files: cx.new(FilesSidebar::new),
            preview: cx.new(|cx| PreviewPane::new(window, cx)),
            open_file: None,
            fullscreen_editor: false,
        }
    }

    fn update_menus(&self, cx: &mut Context<Self>) {
        let state = MenuState {
            has_site: self.site.is_some(),
            ..Default::default()
        };
        app::set_menus(state, cx);
    }

    pub fn open_site(&mut self, site: Site, window: &mut Window, cx: &mut Context<Self>) {
        window.set_window_title(&site.name());
        self.site = Some(site);
        self.open_file = None;
        self.fullscreen_editor = false;
        self.update_menus(cx);
        cx.notify();
    }

    fn choose_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let site = Site {
                repo_root: path.clone(),
                root: path,
            };
            this.update_in(cx, |this, window, cx| this.open_site(site, window, cx))
                .ok();
        })
        .detach();
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        if self.site.is_some() {
            self.sidebar_open = !self.sidebar_open;
            cx.notify();
        }
    }

    fn toggle_fullscreen_editor(&mut self, cx: &mut Context<Self>) {
        if self.site.is_some() {
            self.fullscreen_editor = !self.fullscreen_editor;
            cx.notify();
        }
    }

    fn show(&mut self, view: SidebarView, cx: &mut Context<Self>) {
        self.sidebar_view = view;
        cx.notify();
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .child(header("window-header", cx).border_color(transparent_black()))
            .child(
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .pb(HEADER_HEIGHT)
                    .child(
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child("Open a repository from the File menu to get started."),
                    )
                    .child(
                        Button::new("choose-directory")
                            .primary()
                            .label("Choose directory")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.choose_repository(window, cx)
                            })),
                    ),
            )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.sidebar_view;
        v_flex()
            .flex_none()
            .w(self.sidebar_split.read(cx).width())
            .h_full()
            .overflow_hidden()
            .bg(cx.theme().sidebar)
            .child(
                header("sidebar-header", cx)
                    .pl(TRAFFIC_LIGHT_INSET)
                    .border_color(transparent_black())
                    .child(
                        icon_toggle(
                            "show-files",
                            IconName::Files,
                            "Show files",
                            view == SidebarView::Files,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.show(SidebarView::Files, cx))),
                    )
                    .child(
                        icon_toggle(
                            "show-media",
                            IconName::Image,
                            "Show media library",
                            view == SidebarView::Media,
                            cx,
                        )
                        .disabled(true)
                        .on_click(cx.listener(|this, _, _, cx| this.show(SidebarView::Media, cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        icon_button("hide-sidebar", IconName::PanelLeftClose, "Hide sidebar")
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
                    ),
            )
            .child(div().flex_1().min_h_0().child(self.files.clone()))
    }

    fn render_body(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // With the sidebar hidden, the next pane's header makes room for the
        // window controls and the button that brings the sidebar back.
        let reopen = (!self.sidebar_open && !self.fullscreen_editor).then(|| {
            h_flex().flex_none().pl(TRAFFIC_LIGHT_INSET - px(8.)).child(
                icon_button("show-sidebar", IconName::PanelLeftOpen, "Show sidebar")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
            )
        });
        self.preview
            .update(cx, |preview, _| preview.set_header_leading(reopen));

        h_flex()
            .relative()
            .size_full()
            .items_start()
            .when(self.sidebar_open && !self.fullscreen_editor, |body| {
                body.child(self.render_sidebar(cx)).child(divider(
                    "sidebar-divider",
                    &self.sidebar_split,
                    cx,
                ))
            })
            .child(
                h_flex()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.preview.clone()),
                    )
                    .child(drag_layer(&self.editor_split, cx)),
            )
            .child(drag_layer(&self.sidebar_split, cx))
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.site {
            Some(_) => self.render_body(cx).into_any_element(),
            None => self.render_empty(cx).into_any_element(),
        };
        div()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus)
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(|this, _: &OpenRepository, window, cx| {
                this.choose_repository(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(cx.listener(|this, _: &ToggleFullscreenEditor, _, cx| {
                this.toggle_fullscreen_editor(cx)
            }))
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .child(content)
    }
}
