//! One window: the open site and how its panes are arranged.

mod files;
mod palettes;
mod schema;

use crate::app::OWN_TITLE_BAR;
use crate::app::{self, *};
use crate::backend::run;
use crate::editor::EditorPane;
use crate::file_session::FileSession;
use crate::media::{import_dropped, MediaContext, MediaDrag, MediaSidebar};
use crate::preferences::{self, Preferences};
use crate::preview::{PreviewEvent, PreviewPane};
use crate::publish::{
    deployment_tab, BranchChooser, DeploymentPanel, GitAction, GitEvent, SiteGit,
};
use crate::seo::SeoSite;
use crate::sidebar::{FilesSidebar, SidebarView};
use crate::site::{self, Site, SiteData, SiteEvent, SiteSession};
use crate::theme::{GUTTER, HEADER_HEIGHT, TRAFFIC_LIGHT_INSET, WINDOW_HEADER_HEIGHT};
use crate::ui::notify_error;
use crate::ui::{divider, drag_layer, header, icon_button, strip_button, Slide, Split};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::AppMenuBar;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Selectable as _, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_backend::paths::PathExt as _;
use posto_backend::settings::{self, RootSelection};
use posto_core::project::detect::ProjectType;
use posto_core::project::workspace::{workspace_projects, ProjectCandidate, WorkspaceDecision};
use posto_engine::fullscreen_rails::{rail_layout, sidebars_toggle_shown, RailSide};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// What a new window starts with.
pub enum Open {
    Nothing,
    /// The site that was open when the app last quit.
    LastSite,
    Repository(PathBuf),
}

/// The projects of a repository, for the user to pick one.
struct ProjectChoice {
    repo_root: String,
    projects: Vec<ProjectCandidate>,
}

pub struct Workspace {
    focus: FocusHandle,
    /// Where the system has no menu bar of its own.
    menu_bar: Option<Entity<AppMenuBar>>,
    /// One of the menu bar's menus is open.
    menu_open: bool,
    site: Option<Entity<SiteSession>>,
    choice: Option<ProjectChoice>,
    /// Reading a repository or site that will replace this one.
    opening: Option<Task<()>>,
    recent: Vec<String>,
    has_sibling_projects: bool,
    sidebar: Slide,
    sidebar_view: SidebarView,
    sidebar_split: Entity<Split>,
    editor_split: Entity<Split>,
    files: Entity<FilesSidebar>,
    /// The open site's media.
    media: Option<Entity<MediaSidebar>>,
    session: Entity<FileSession>,
    editor: Entity<EditorPane>,
    /// Whether the file being opened takes the preview to its page.
    show_opened_page: bool,
    preview: Entity<PreviewPane>,
    git: Entity<SiteGit>,
    branch_chooser: Entity<BranchChooser>,
    /// The Publish button.
    git_action: Entity<GitAction>,
    /// What's in the right sidebar, while any of it shows.
    deployments: Option<Entity<DeploymentPanel>>,
    deployments_slide: Slide,
    deployments_split: Entity<Split>,
    fullscreen_editor: bool,
    /// Fullscreen, whether the sidebars float over the editor.
    fullscreen_sidebar_open: bool,
    files_rail: Rail,
    media_rail: Rail,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let sidebar_split = cx.new(|_| Split::new(100. / 6., 10., 50.));
        let editor_split = cx.new(|_| Split::new(40., 15., 85.));
        let deployments_split = cx.new(|_| Split::new(22., 15., 40.).sizing_right());
        for split in [&sidebar_split, &editor_split, &deployments_split] {
            cx.observe(split, |_, _, cx| cx.notify()).detach();
        }
        let files = cx.new(|cx| FilesSidebar::new(window, cx));
        cx.subscribe_in(&files, window, Self::on_files_event)
            .detach();
        let developer_mode = preferences::developer_mode(cx);
        files.update(cx, |files, cx| files.set_developer_mode(developer_mode, cx));
        cx.observe_global::<Preferences>(|this, cx| {
            let developer_mode = preferences::developer_mode(cx);
            this.files
                .update(cx, |files, cx| files.set_developer_mode(developer_mode, cx));
        })
        .detach();
        let session = cx.new(FileSession::new);
        let editor = cx.new(|cx| EditorPane::new(session.clone(), window, cx));
        cx.subscribe_in(&editor, window, Self::on_editor_event)
            .detach();
        // After the pane, so it already shows what these events are about.
        cx.subscribe_in(&session, window, Self::on_session_event)
            .detach();
        cx.observe(&session, |this, _, cx| this.follow_open_file(cx))
            .detach();
        let preview = cx.new(|cx| PreviewPane::new(window, cx));
        cx.subscribe_in(&preview, window, Self::on_preview_event)
            .detach();
        let git = cx.new(|cx| SiteGit::new(session.clone(), window, cx));
        cx.subscribe_in(&git, window, Self::on_git_event).detach();
        let branch = cx.new(|cx| BranchChooser::new(git.clone(), window, cx));
        let action = cx.new(|cx| GitAction::new(git.clone(), cx));
        cx.observe(&git, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        // What had the keyboard is gone, as when the open file closes. Without
        // it anywhere in the window, the window's shortcuts wouldn't work.
        cx.on_focus_lost(window, |this, window, cx| {
            // These look after the keyboard themselves.
            if window.has_active_dialog(cx) || window.has_active_sheet(cx) {
                return;
            }
            let nearest = window.focus_lost_restore_target(cx);
            nearest
                .unwrap_or_else(|| this.focus.clone())
                .focus(window, cx);
            window.defer(cx, |window, _| window.refresh());
        })
        .detach();
        // Menus are shared by every window, so they follow the focused one.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.update_menus(cx);
            }
        })
        .detach();

        let menu_bar = app::draws_menu_bar().then(|| app::menu_bar(cx));
        if let Some(menu_bar) = &menu_bar {
            cx.observe_in(menu_bar, window, |_, _, window, cx| {
                // An open menu has the keyboard once it has been drawn, which
                // is between the next frame and the one after.
                cx.on_next_frame(window, |_, window, cx| {
                    cx.on_next_frame(window, |this, window, cx| {
                        let stack = window.context_stack();
                        let open = stack.iter().any(|context| context.contains("AppMenuBar"));
                        if this.menu_open != open {
                            this.menu_open = open;
                            cx.notify();
                        }
                    })
                })
            })
            .detach();
        }

        Self {
            focus,
            menu_bar,
            menu_open: false,
            site: None,
            choice: None,
            opening: None,
            recent: Vec::new(),
            has_sibling_projects: false,
            sidebar: Slide::default(),
            sidebar_view: SidebarView::Files,
            sidebar_split,
            editor_split,
            files,
            media: None,
            session,
            editor,
            show_opened_page: true,
            preview,
            git,
            branch_chooser: branch,
            git_action: action,
            deployments: None,
            deployments_slide: Slide::default(),
            deployments_split,
            fullscreen_editor: false,
            fullscreen_sidebar_open: false,
            files_rail: Rail::new(cx),
            media_rail: Rail::new(cx),
        }
    }

    fn update_menus(&self, cx: &mut Context<Self>) {
        let current = self.site.as_ref().map(|site| &site.read(cx).site.repo_root);
        let state = MenuState {
            has_site: self.site.is_some(),
            has_recent: self
                .recent
                .iter()
                .any(|root| Some(Path::new(root)) != current.map(PathBuf::as_path)),
            has_sibling_projects: self.has_sibling_projects,
        };
        app::set_menus(state, cx);
    }

    pub fn open(&mut self, open: Open, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_recent(window, cx);
        match open {
            Open::Nothing => {}
            Open::Repository(root) => self.open_repository(path_string(&root), window, cx),
            Open::LastSite => {
                let last = run(cx, |backend| settings::get_last_selection(&backend));
                self.opening = Some(cx.spawn_in(window, async move |this, cx| {
                    let last = last.await;
                    this.update_in(cx, |this, window, cx| match last {
                        Some(RootSelection {
                            root,
                            work_dir: Some(work_dir),
                        }) => {
                            let site = Site {
                                repo_root: root.into(),
                                root: work_dir.into(),
                            };
                            this.open_site(site, window, cx)
                        }
                        Some(RootSelection {
                            root,
                            work_dir: None,
                        }) => this.open_repository(root, window, cx),
                        None => {
                            this.opening = None;
                            cx.notify();
                        }
                    })
                    .ok();
                }));
            }
        }
    }

    fn refresh_recent(&self, window: &mut Window, cx: &mut Context<Self>) {
        let recent = run(cx, |backend| settings::get_recent_roots(&backend));
        cx.spawn_in(window, async move |this, cx| {
            let recent = recent.await;
            this.update_in(cx, |this, window, cx| {
                this.recent = recent;
                if window.is_window_active() {
                    this.update_menus(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Opens a repository's project, or asks which one if it has several.
    fn open_repository(&mut self, repo_root: String, window: &mut Window, cx: &mut Context<Self>) {
        let decision = run(cx, {
            let repo_root = repo_root.clone();
            move |backend| {
                let remembered = settings::get_work_dir(&backend, repo_root.clone());
                site::resolve_repository(&repo_root, remembered)
            }
        });
        self.opening = Some(cx.spawn_in(window, async move |this, cx| {
            let decision = decision.await;
            this.update_in(cx, |this, window, cx| match decision {
                Ok(WorkspaceDecision::Open { work_dir, .. }) => {
                    let site = Site {
                        repo_root: repo_root.into(),
                        root: work_dir.into(),
                    };
                    this.open_site(site, window, cx);
                }
                Ok(WorkspaceDecision::Choose { candidates }) => {
                    this.close_site(window, cx);
                    this.has_sibling_projects = candidates.len() > 1;
                    this.choice = Some(ProjectChoice {
                        repo_root,
                        projects: candidates,
                    });
                    this.opening = None;
                    this.update_menus(cx);
                }
                Err(error) => this.opening_failed(error, window, cx),
            })
            .ok();
        }));
        cx.notify();
    }

    /// Reads the site before leaving the current one, so a folder that can't
    /// be opened changes nothing.
    fn open_site(&mut self, site: Site, window: &mut Window, cx: &mut Context<Self>) {
        let load = run(cx, {
            let site = site.clone();
            move |_| {
                let data = SiteData::load(&site)?;
                let scan = site::scan_repository(&path_string(&site.repo_root))?;
                Ok((data, !scan.candidates.is_empty()))
            }
        });
        self.opening = Some(cx.spawn_in(window, async move |this, cx| {
            let loaded: Result<_, String> = load.await;
            this.update_in(cx, |this, window, cx| match loaded {
                Ok((data, has_siblings)) => {
                    this.has_sibling_projects = has_siblings;
                    this.show_site(site, data, window, cx);
                }
                Err(error) => this.opening_failed(error, window, cx),
            })
            .ok();
        }));
        cx.notify();
    }

    fn opening_failed(&mut self, error: String, window: &mut Window, cx: &mut Context<Self>) {
        self.opening = None;
        notify_error(format!("Could not inspect project: {error}"), window, cx);
        cx.notify();
    }

    fn show_site(
        &mut self,
        site: Site,
        data: SiteData,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.set_window_title(&site.name());
        let remember = run(cx, {
            let (repo_root, root) = (path_string(&site.repo_root), path_string(&site.root));
            move |backend| settings::set_last_root(&backend, repo_root, Some(root))
        });
        cx.spawn_in(window, async move |this, cx| {
            remember.await;
            this.update_in(cx, |this, window, cx| this.refresh_recent(window, cx))
                .ok();
        })
        .detach();

        let files = self.session.clone();
        let session = cx.new(|cx| SiteSession::new(site, data, files, cx));
        cx.subscribe_in(&session, window, Self::on_site_event)
            .detach();
        let root = session.read(cx).root();
        self.preview
            .update(cx, |preview, cx| preview.open_site(root, cx));
        self.leave_file(cx);
        self.editor
            .update(cx, |editor, cx| editor.set_site(session.clone(), cx));
        let context = MediaContext {
            site: session.clone(),
            session: self.session.clone(),
        };
        self.media = Some(cx.new(|cx| MediaSidebar::new(context, cx)));
        self.git.update(cx, |git, cx| {
            git.open_site(Some(session.clone()), window, cx)
        });
        self.site = Some(session);
        self.choice = None;
        self.opening = None;
        self.fullscreen_editor = false;
        self.show_files(cx);
        self.update_menus(cx);
        cx.notify();
    }

    fn close_site(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.site.take().is_some() {
            self.git
                .update(cx, |git, cx| git.open_site(None, window, cx));
            self.leave_file(cx);
            self.preview
                .update(cx, |preview, cx| preview.close_site(cx));
        }
        cx.notify();
    }

    /// Puts what was last read from disk in the sidebar.
    fn show_files(&self, cx: &mut Context<Self>) {
        let Some(site) = &self.site else { return };
        let (root, data) = (site.read(cx).root(), site.read(cx).data.clone());
        let config = &data.schemas.config;
        let developer_mode = crate::preferences::developer_mode(cx);
        self.files.update(cx, |files, cx| {
            files.set_developer_mode(developer_mode, cx);
            files.set_files(&root, &data.groups, Some(config), cx)
        });
        let seo = SeoSite {
            root,
            media: config.media.first().cloned(),
            cdn_public_urls: config
                .cdn_sources
                .iter()
                .flatten()
                .map(|source| source.public_url.clone())
                .collect(),
        };
        self.preview
            .update(cx, |preview, cx| preview.set_seo_site(seo, cx));
    }

    fn on_site_event(
        &mut self,
        session: &Entity<SiteSession>,
        event: &SiteEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A site that was just replaced may still have something to say.
        if self.site.as_ref() != Some(session) {
            return;
        }
        let site = session.read(cx).site.clone();
        match event {
            SiteEvent::Refreshed => self.show_files(cx),
            SiteEvent::FilesChanged(paths) => {
                let open = self.session.read(cx).file().file_path().map(str::to_string);
                if open.is_some_and(|open| paths.contains(&open)) {
                    self.reload_open_file(cx);
                }
            }
            SiteEvent::ProjectsChanged => self.refresh_siblings(&site, window, cx),
            SiteEvent::Reopen => self.open_site(site, window, cx),
            SiteEvent::Missing => {
                self.choose_project(path_string(&site.repo_root), window, cx);
                self.close_site(window, cx);
                let message = "The selected project directory moved or was removed. \
                               Choose a project to continue.";
                notify_error(message, window, cx);
            }
            SiteEvent::Error(error) => notify_error(error.clone(), window, cx),
        }
    }

    fn refresh_siblings(&self, site: &Site, window: &mut Window, cx: &mut Context<Self>) {
        let repo_root = path_string(&site.repo_root);
        let scan = run(cx, move |_| site::scan_repository(&repo_root));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(scan) = scan.await else { return };
            this.update_in(cx, |this, window, cx| {
                this.has_sibling_projects = !scan.candidates.is_empty();
                if window.is_window_active() {
                    this.update_menus(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn on_preview_event(
        &mut self,
        _: &Entity<PreviewPane>,
        event: &PreviewEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PreviewEvent::RouteOpened(route) => {
                if let Some(file) = self.file_for_route(route, cx) {
                    self.open_file(file, false, cx);
                }
            }
        }
    }

    fn on_git_event(
        &mut self,
        _: &Entity<SiteGit>,
        event: &GitEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            GitEvent::RestartPreview => self
                .preview
                .update(cx, |preview, cx| preview.restart_server(cx)),
            GitEvent::WorkingTreeChanged => {
                if let Some(site) = &self.site {
                    let media = site.read(cx).media.clone();
                    media.update(cx, |media, cx| media.refresh(cx));
                }
            }
        }
    }

    /// Shows the repository's projects over the current site.
    fn choose_project(&mut self, repo_root: String, window: &mut Window, cx: &mut Context<Self>) {
        let projects = run(cx, {
            let repo_root = repo_root.clone();
            move |_| {
                let scan = site::scan_repository(&repo_root)?;
                Ok(workspace_projects(&repo_root, &scan))
            }
        });
        self.opening = Some(cx.spawn_in(window, async move |this, cx| {
            let projects: Result<_, String> = projects.await;
            this.update_in(cx, |this, window, cx| match projects {
                Ok(projects) => {
                    this.choice = Some(ProjectChoice {
                        repo_root,
                        projects,
                    });
                    this.opening = None;
                    cx.notify();
                }
                Err(error) => this.opening_failed(error, window, cx),
            })
            .ok();
        }));
    }

    fn choose_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        choose_directory(window, cx, |this, path, window, cx| {
            this.open_repository(path_string(&path), window, cx)
        });
    }

    fn browse_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(choice) = &self.choice else { return };
        let repo_root = PathBuf::from(&choice.repo_root);
        choose_directory(window, cx, move |this, root, window, cx| {
            if root.starts_with(&repo_root) {
                this.open_site(Site { repo_root, root }, window, cx);
            } else {
                let message = "Choose a folder inside the current repository.";
                notify_error(message, window, cx);
            }
        });
    }

    /// Fullscreen, this floats the sidebars over the editor instead.
    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        if self.site.is_none() {
            return;
        }
        if self.fullscreen_editor {
            self.fullscreen_sidebar_open = !self.fullscreen_sidebar_open;
        } else {
            let open = !self.sidebar.is_open();
            self.sidebar
                .set_open(open, !cx.reduce_motion(), Instant::now());
        }
        cx.notify();
    }

    fn toggle_fullscreen_editor(&mut self, cx: &mut Context<Self>) {
        if self.site.is_some() {
            self.fullscreen_editor = !self.fullscreen_editor;
            self.files_rail.hovered = false;
            self.media_rail.hovered = false;
            cx.notify();
        }
    }

    /// Shows a tab's sidebar, or hides it if it's the one shown.
    fn press_tab(&mut self, view: SidebarView, cx: &mut Context<Self>) {
        let open = !self.shows(view);
        self.sidebar
            .set_open(open, !cx.reduce_motion(), Instant::now());
        self.sidebar_view = view;
        cx.notify();
    }

    fn shows(&self, view: SidebarView) -> bool {
        self.sidebar.is_open() && self.sidebar_view == view
    }

    fn render_choice(&self, choice: &ProjectChoice, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let projects =
            choice.projects.iter().enumerate().map(|(index, project)| {
                let label = match project.dir.strip_prefix(&choice.repo_root) {
                    Some("") | None => "Repository root".to_string(),
                    Some(inside) => inside.trim_start_matches('/').to_string(),
                };
                let site = Site {
                    repo_root: choice.repo_root.clone().into(),
                    root: project.dir.clone().into(),
                };
                let framework = match project.info.kind {
                    ProjectType::Generic => None,
                    ProjectType::Astro => Some("Astro"),
                    ProjectType::Eleventy => Some("Eleventy"),
                    ProjectType::Hugo => Some("Hugo"),
                };
                h_flex()
                    .id(("project", index))
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .w_full()
                    .px_3()
                    .py_2p5()
                    .gap_2()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(cx.theme().border)
                    .hover(|row| row.bg(cx.theme().accent))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .children(framework.map(|name| Tag::secondary().small().child(name)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_site(site.clone(), window, cx)
                    }))
            });
        v_flex()
            .size_full()
            .child(
                header("window-header", cx)
                    .pl(TRAFFIC_LIGHT_INSET)
                    .border_color(transparent_black())
                    // Opened from a site, the list can be left without choosing.
                    .when(self.site.is_some(), |header| {
                        header.child(
                            icon_button("leave-projects", IconName::ChevronLeft, "Back").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.choice = None;
                                    cx.notify();
                                }),
                            ),
                        )
                    }),
            )
            .child(
                div()
                    .id("projects")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .mx_auto()
                            .py_8()
                            .px_4()
                            .gap_2()
                            .w(px(480.))
                            .max_w_full()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Choose a site in this repository"),
                            )
                            .child(div().pb_2().text_sm().text_color(muted).child(
                                "Posto edits and publishes one project directory at a time.",
                            ))
                            .children(projects)
                            .child(
                                h_flex().pt_1().justify_center().child(
                                    Button::new("browse-repository")
                                        .ghost()
                                        .label("Browse inside this repository")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.browse_repository(window, cx)
                                        })),
                                ),
                            ),
                    ),
            )
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .child(header("window-header", cx).border_color(transparent_black()))
            // Nothing to offer while the last site is being read.
            .when(self.opening.is_none(), |window| {
                window.child(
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
            })
    }

    /// Moves the sidebars along and has the preview keep up with them.
    fn slide_sidebars(&mut self, window: &Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let left = self.sidebar.advance(now);
        let right = self.deployments_slide.advance(now);
        if left || right {
            window.request_animation_frame();
        }
        if !self.deployments_slide.is_open() && !right {
            self.deployments = None;
        }
        let freed = self.sidebar_split.read(cx).length() * self.sidebar.leaving()
            + self.deployments_split.read(cx).length() * self.deployments_slide.leaving();
        let share = match self.editor.read(cx).path() {
            Some(_) => 1. - self.editor_split.read(cx).percent / 100.,
            None => 1.,
        };
        self.preview
            .update(cx, |preview, cx| preview.expect_growth(freed * share, cx));
    }

    fn toggle_deployments(&mut self, cx: &mut Context<Self>) {
        let open = !self.deployments_slide.is_open();
        if open && self.deployments.is_none() {
            let git = self.git.clone();
            self.deployments = Some(cx.new(|cx| DeploymentPanel::new(git, cx)));
        }
        self.deployments_slide
            .set_open(open, !cx.reduce_motion(), Instant::now());
        cx.notify();
    }

    /// The strip at the window's right edge, about the site's repository.
    fn render_git_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        strip(cx)
            .pr(STRIP_PADDING)
            .child(self.git_action.clone())
            .child(self.branch_chooser.clone())
            .child(div().flex_1())
            .child(
                deployment_tab(&self.git, self.deployments_slide.is_open(), cx)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_deployments(cx))),
            )
    }

    /// The strip at the window's left edge that the sidebar opens from.
    fn render_tab_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = |id, icon, name: &str, view, cx: &mut Context<Self>| {
            let on = self.shows(view);
            let label = format!("{} {name}", if on { "Hide" } else { "Show" });
            strip_button(icon_button(id, icon, label), on, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.press_tab(view, cx)))
        };
        strip(cx)
            .pl(STRIP_PADDING)
            .child(tab(
                "files-tab",
                IconName::Files,
                "files",
                SidebarView::Files,
                cx,
            ))
            .child(tab(
                "media-tab",
                IconName::Image,
                "media library",
                SidebarView::Media,
                cx,
            ))
    }

    fn render_sidebar(&self, cx: &App) -> impl IntoElement {
        let content = div()
            .size_full()
            .pt(GUTTER)
            .pl_2()
            .map(|body| match &self.media {
                Some(media) if self.sidebar_view == SidebarView::Media => body.child(media.clone()),
                _ => body.child(self.files.clone()),
            });
        sliding(&self.sidebar, &self.sidebar_split, content, cx)
    }

    fn render_body(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editing = self.fullscreen_editor || self.editor.read(cx).path().is_some();
        let fullscreen = self.fullscreen_editor;
        if fullscreen {
            let open = self.fullscreen_sidebar_open;
            let exit = icon_button(
                "exit-fullscreen-editor",
                IconName::ChevronLeft,
                "Exit fullscreen editor",
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_fullscreen_editor(cx)));
            let label = if open {
                "Hide sidebars"
            } else {
                "Show sidebars"
            };
            // Narrow windows keep the setting but have no room for it.
            let toggle = sidebars_toggle_shown(window.viewport_size().width.into()).then(|| {
                icon_button("fullscreen-sidebars", IconName::Columns3, label)
                    .tooltip(format!("{label} (Cmd/Ctrl + \\)"))
                    .selected(open)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)))
            });
            self.editor.update(cx, |editor, _| {
                editor.set_fullscreen(true);
                editor.set_header_leading(Some(
                    h_flex().pl(TRAFFIC_LIGHT_INSET - px(8.)).child(exit),
                ));
                editor.set_header_trailing(toggle);
            });
        } else if editing {
            self.editor.update(cx, |editor, _| {
                editor.set_fullscreen(false);
                editor.set_header_leading(None::<Div>);
            });
        }

        let panes = h_flex()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_start()
            .when(self.sidebar.shown() > 0. && !fullscreen, |body| {
                body.child(self.render_sidebar(cx)).child(divider(
                    "sidebar-divider",
                    &self.sidebar_split,
                    cx.theme().sidebar,
                    cx,
                ))
            })
            .child(
                h_flex()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when(editing, |panes| {
                        let width = match self.fullscreen_editor {
                            true => relative(1.),
                            false => self.editor_split.read(cx).width(),
                        };
                        panes.child(
                            div()
                                .flex_none()
                                .w(width)
                                .h_full()
                                .when(!fullscreen, |pane| {
                                    pane.pt(GUTTER).pl(GUTTER).bg(cx.theme().sidebar)
                                })
                                .child(self.editor.clone()),
                        )
                    })
                    .when(!self.fullscreen_editor, |panes| {
                        panes
                            .when(editing, |panes| {
                                panes.child(
                                    div()
                                        .flex_none()
                                        .h_full()
                                        .pt(GUTTER)
                                        .bg(cx.theme().sidebar)
                                        .child(divider(
                                            "editor-divider",
                                            &self.editor_split,
                                            cx.theme().border,
                                            cx,
                                        )),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .child(self.preview.clone()),
                            )
                    })
                    .when(fullscreen, |panes| {
                        panes
                            .child(self.render_rail(SidebarView::Files, window, cx))
                            .when(self.media.is_some(), |panes| {
                                panes.child(self.render_rail(SidebarView::Media, window, cx))
                            })
                    })
                    .child(drag_layer(&self.editor_split, cx)),
            )
            .when_some(
                self.deployments.clone().filter(|_| !fullscreen),
                |panes, deployments| {
                    panes
                        .child(divider(
                            "deployments-divider",
                            &self.deployments_split,
                            cx.theme().sidebar,
                            cx,
                        ))
                        .child(sliding(
                            &self.deployments_slide,
                            &self.deployments_split,
                            div().size_full().pt(GUTTER).pr(GUTTER).child(deployments),
                            cx,
                        ))
                },
            )
            .child(drag_layer(&self.sidebar_split, cx))
            .child(drag_layer(&self.deployments_split, cx));
        let body = h_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .when(!fullscreen, |body| body.child(self.render_tab_strip(cx)))
            .child(panes)
            .when(!fullscreen, |body| body.child(self.render_git_strip(cx)));
        v_flex()
            .size_full()
            // The Mac window controls are in it. Fullscreen, they're in the
            // editor's own header.
            .when(OWN_TITLE_BAR && !fullscreen, |window| {
                window.child(
                    header("window-header", cx)
                        .h(WINDOW_HEADER_HEIGHT)
                        .border_b_0()
                        .bg(cx.theme().sidebar),
                )
            })
            .child(body)
    }

    /// Fullscreen, files float over the editor's left edge and media over its
    /// right: shown while toggled on, and while the pointer or the keyboard is
    /// there. With no file open, files stay, since they're the way to one.
    fn render_rail(
        &self,
        view: SidebarView,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let files = view == SidebarView::Files;
        let rail = self.rail(view);
        let no_file = self.editor.read(cx).path().is_none();
        let focused = rail.focus.contains_focused(window, cx) && !rail.focus.is_focused(window);
        let side = match view {
            SidebarView::Files => RailSide::Files,
            SidebarView::Media => RailSide::Media,
        };
        let layout = rail_layout(
            window.viewport_size().width.into(),
            side,
            self.fullscreen_sidebar_open,
            rail.hovered || focused,
            no_file,
        );
        // Narrow, with nothing open, media has no room.
        if layout.hidden {
            return div().into_any_element();
        }
        let (shown, fills) = (layout.shown, layout.fills);
        let width = px(layout.panel);
        let (id, icon, label) = match view {
            SidebarView::Files => ("fullscreen-files", IconName::Files, "Files"),
            SidebarView::Media => ("fullscreen-media", IconName::Image, "Media"),
        };
        let content = match (&self.media, view) {
            (Some(media), SidebarView::Media) => media.clone().into_any_element(),
            _ => self.files.clone().into_any_element(),
        };
        div()
            .id(id)
            .track_focus(&rail.focus)
            .absolute()
            .map(|rail| if files { rail.left_0() } else { rail.right_0() })
            .top(HEADER_HEIGHT)
            .bottom_0()
            .map(|rail| match (fills, shown) {
                (true, _) => rail.w_full(),
                (false, true) => rail.w(width + px(24.)),
                (false, false) => rail.w(px(layout.edge)),
            })
            // Typing in the panel doesn't take the pointer away from it.
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                // A drag counts as leaving. `on_drag_move` follows it instead.
                if !cx.has_active_drag() {
                    this.set_rail_hovered(view, *hovered, cx);
                }
            }))
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<MediaDrag>, _, cx| {
                    if this.rail(view).hovered {
                        let inside = event.bounds.contains(&event.event.position);
                        this.set_rail_hovered(view, inside, cx);
                    }
                }),
            )
            .when(shown, |rail| {
                rail.occlude().child(
                    v_flex()
                        .id("panel")
                        .role(Role::Group)
                        .aria_label(format!("{label} sidebar"))
                        .absolute()
                        .overflow_hidden()
                        .bg(theme.background)
                        .map(|panel| match fills {
                            // The whole area, as the file browser.
                            true => panel.inset_0(),
                            false => panel
                                .top(px(12.))
                                .bottom(px(12.))
                                .left(px(12.))
                                .w(width)
                                .border_1()
                                .border_color(theme.border)
                                .rounded(theme.radius_lg)
                                .shadow_lg(),
                        })
                        .child(
                            h_flex()
                                .flex_none()
                                .h(px(42.))
                                .gap_2()
                                .px_3()
                                .border_b_1()
                                .border_color(theme.border)
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(Icon::new(icon).with_size(px(16.)))
                                .child(label),
                        )
                        .child(div().flex_1().min_h_0().px_2().child(content)),
                )
            })
            .into_any_element()
    }

    fn rail(&self, view: SidebarView) -> &Rail {
        match view {
            SidebarView::Files => &self.files_rail,
            SidebarView::Media => &self.media_rail,
        }
    }

    fn set_rail_hovered(&mut self, view: SidebarView, hovered: bool, cx: &mut Context<Self>) {
        let rail = match view {
            SidebarView::Files => &mut self.files_rail,
            SidebarView::Media => &mut self.media_rail,
        };
        if rail.hovered != hovered {
            rail.hovered = hovered;
            cx.notify();
        }
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.slide_sidebars(window, cx);
        let preview_drawn = self.site.is_some() && self.choice.is_none() && !self.fullscreen_editor;
        let covered = !preview_drawn
            || self.menu_open
            || window.has_active_dialog(cx)
            || window.has_active_sheet(cx)
            || self.branch_chooser.read(cx).is_open();
        self.preview
            .update(cx, |preview, cx| preview.set_covered(covered, cx));
        let content = match (&self.choice, &self.site) {
            (Some(choice), _) => self.render_choice(choice, cx).into_any_element(),
            (None, Some(_)) => self.render_body(window, cx).into_any_element(),
            (None, None) => self.render_empty(cx).into_any_element(),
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
            .on_action(cx.listener(|this, _: &OpenSiblingProject, window, cx| {
                if let Some(site) = &this.site {
                    let repo_root = path_string(&site.read(cx).site.repo_root);
                    this.choose_project(repo_root, window, cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &OpenFile, window, cx| this.open_file_palette(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenRecent, window, cx| {
                    this.open_recent_palette(window, cx)
                }),
            )
            .on_action(|_: &OpenSettings, window, cx| crate::settings_dialog::open(window, cx))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(cx.listener(|this, _: &ToggleFullscreenEditor, _, cx| {
                this.toggle_fullscreen_editor(cx)
            }))
            .on_action(cx.listener(|this, _: &Find, window, cx| {
                this.editor.update(cx, |editor, cx| editor.find(window, cx))
            }))
            .on_action(cx.listener(|this, _: &FindNext, window, cx| {
                this.editor
                    .update(cx, |editor, cx| editor.find_again(true, window, cx))
            }))
            .on_action(cx.listener(|this, _: &FindPrevious, window, cx| {
                this.editor
                    .update(cx, |editor, cx| editor.find_again(false, window, cx))
            }))
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| {
                if let Some(site) = &this.site {
                    let context = MediaContext {
                        site: site.clone(),
                        session: this.session.clone(),
                    };
                    import_dropped(&context, files.paths(), window, cx);
                }
            }))
            .flex()
            .flex_col()
            .children(self.menu_bar.clone().map(|menu_bar| {
                div()
                    .flex_none()
                    .h(px(30.))
                    .w_full()
                    .px_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(menu_bar)
            }))
            .child(div().flex_1().min_h_0().w_full().child(content))
    }
}

/// A sidebar as far as it's in the window. What's in it keeps its width and
/// moves with the edge that isn't at the window's.
fn sliding(
    slide: &Slide,
    split: &Entity<Split>,
    content: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    let split = split.read(cx);
    let shown = slide.shown();
    let sidebar = div()
        .relative()
        .flex_none()
        .h_full()
        .overflow_hidden()
        .bg(cx.theme().sidebar);
    if shown == 1. {
        return sidebar.w(split.width()).child(content);
    }
    sidebar.w(split.length() * shown).child(
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .map(|content| match split.sizes_right() {
                true => content.left_0(),
                false => content.right_0(),
            })
            .w(split.length())
            .child(content),
    )
}

/// Between a strip's buttons and the edge of the window.
const STRIP_PADDING: Pixels = px(9.);

/// A narrow column of buttons at an edge of the window.
fn strip(cx: &App) -> Div {
    v_flex()
        .flex_none()
        .gap_1()
        .h_full()
        .py(GUTTER)
        .bg(cx.theme().sidebar)
}

/// An edge of the fullscreen editor where a sidebar appears.
struct Rail {
    hovered: bool,
    /// Holds the panel's focus, so it stays while something in it is used.
    focus: FocusHandle,
}

impl Rail {
    fn new(cx: &App) -> Self {
        Self {
            hovered: false,
            focus: cx.focus_handle(),
        }
    }
}

fn path_string(path: &Path) -> String {
    path.to_text()
}

/// Asks for a folder.
fn choose_directory(
    window: &mut Window,
    cx: &mut Context<Workspace>,
    chosen: impl FnOnce(&mut Workspace, PathBuf, &mut Window, &mut Context<Workspace>) + 'static,
) {
    let paths = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("Open".into()),
    });
    cx.spawn_in(window, async move |this, cx| {
        let Ok(Ok(Some(paths))) = paths.await else {
            return;
        };
        let Some(path) = paths.into_iter().next() else {
            return;
        };
        this.update_in(cx, |this, window, cx| chosen(this, path, window, cx))
            .ok();
    })
    .detach();
}
