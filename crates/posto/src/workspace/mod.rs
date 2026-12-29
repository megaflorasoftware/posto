//! One window: the open site and how its panes are arranged.

mod files;
mod flyout;
mod history;
mod palettes;
mod panes;
mod schema;
mod trusting;
mod unsaved;

use crate::app::{self, *};
use crate::backend::run;
use crate::connections::ConnectionsPanel;
use crate::editor::EditorPane;
use crate::file_session::FileSession;
use crate::form::MediaReference;
use crate::media::{import_chosen, import_dropped, MediaContext, MediaSidebar, Wanted};
use crate::preferences::{self, Preferences};
use crate::preview::{PreviewEvent, PreviewPane, WebPreview};
use crate::publish::{
    branch_button, deployment_tab, DeploymentPanel, GitAction, GitEvent, SiteGit,
};
use crate::seo::SeoSite;
use crate::sidebar::{FilesSidebar, SidebarView};
use crate::site::{self, Site, SiteData, SiteEvent, SiteSession};
use crate::theme::{
    ActiveColors as _, Token, GUTTER, HEADER_HEIGHT, TRAFFIC_LIGHT_INSET, WINDOW_HEADER_HEIGHT,
};
use crate::themes::ThemesPanel;
use crate::ui::notify_error;
use crate::ui::{
    divider, drag_layer, header, icon_button, quiet_button, split_handle, strip_button, Slide,
    Split, DIVIDER, ICON,
};
use flyout::Flyout;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::AppMenuBar;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use history::History;
pub use history::Place;
use panes::{editor_margin, preview_frame, preview_margin, shade_width, PaneView, Panes};
use posto_backend::paths::PathExt as _;
use posto_backend::settings::{self, RootSelection};
use posto_backend::trust;
use posto_core::project::routes::FileRoute;
use posto_core::project::workspace::{workspace_projects, ProjectCandidate, WorkspaceDecision};
use posto_engine::media::media_browser::MediaTab;
use posto_engine::page_links::LinkPlan;
use std::path::{Path, PathBuf};
use std::time::Instant;
pub use unsaved::{quit, quit_with};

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

/// What the right sidebar shows.
#[derive(Clone)]
enum SidePanel {
    Themes(Entity<ThemesPanel>),
    Connections(Entity<ConnectionsPanel>),
    Deployments(Entity<DeploymentPanel>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SideView {
    Themes,
    Connections,
    Deployments,
}

impl SidePanel {
    fn view(&self) -> SideView {
        match self {
            Self::Themes(_) => SideView::Themes,
            Self::Connections(_) => SideView::Connections,
            Self::Deployments(_) => SideView::Deployments,
        }
    }

    fn render(&self) -> AnyElement {
        match self {
            Self::Themes(panel) => panel.clone().into_any_element(),
            Self::Connections(panel) => panel.clone().into_any_element(),
            Self::Deployments(panel) => panel.clone().into_any_element(),
        }
    }
}

pub struct Workspace {
    focus: FocusHandle,
    /// Where the system has no menu bar of its own.
    menu_bar: Option<Entity<AppMenuBar>>,
    /// One of the menu bar's menus is open.
    menu_open: bool,
    /// Whether the question about values that would be lost is open.
    asking: bool,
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
    /// Whether it takes the place of the media library shown, once it's there.
    file_over_library: bool,
    /// The file whose page the preview is to show, and where that was when it
    /// was last looked up. `None` once the user goes elsewhere in the page.
    followed: Option<(String, Vec<FileRoute>)>,
    /// The links that follow the file being renamed, and whether the user knows
    /// of those that can't.
    links: Option<(String, LinkPlan, bool)>,
    /// What the editor's pane has shown.
    history: History,
    /// The user closed the open file, which may take a save.
    closing: bool,
    preview: Entity<PreviewPane>,
    git: Entity<SiteGit>,
    /// The Publish button.
    git_action: Entity<GitAction>,
    /// What's in the right sidebar, while any of it shows.
    side_panel: Option<SidePanel>,
    side_slide: Slide,
    side_split: Entity<Split>,
    panes: Panes,
    /// The menu of the editor's button for a file or a library, while the
    /// pointer is there.
    flyout: Flyout,
    /// Hold the focus of what's in each pane, to know which one is in use.
    editor_focus: FocusHandle,
    preview_focus: FocusHandle,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let sidebar_split = cx.new(|_| Split::new(100. / 6., 10., 50.));
        let editor_split = cx.new(|_| Split::new(50., 15., 85.));
        let side_split = cx.new(|_| Split::new(22., 15., 40.).sizing_right());
        for split in [&sidebar_split, &editor_split, &side_split] {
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
        let action = cx.new(|cx| GitAction::new(git.clone(), cx));
        cx.observe(&git, |this, git, cx| {
            let host = git.read(cx).site_host.clone();
            this.preview
                .update(cx, |preview, cx| preview.set_host(host, cx));
            this.show_seo_site(cx);
            cx.notify();
        })
        .detach();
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

        Self::watch_closing(window, cx);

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
            asking: false,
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
            file_over_library: false,
            followed: None,
            links: None,
            history: History::default(),
            closing: false,
            preview,
            git,
            git_action: action,
            side_panel: None,
            flyout: Flyout::default(),
            side_slide: Slide::default(),
            side_split,
            panes: Panes::new(),
            editor_focus: cx.focus_handle(),
            preview_focus: cx.focus_handle(),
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
                    this.opening = None;
                    let choose =
                        move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                            this.close_site(window, cx);
                            this.has_sibling_projects = candidates.len() > 1;
                            this.choice = Some(ProjectChoice {
                                repo_root,
                                projects: candidates,
                            });
                            this.update_menus(cx);
                        };
                    this.leave_site(choose, window, cx);
                    cx.notify();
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
            move |backend| {
                let data = SiteData::load(&site)?;
                let scan = site::scan_repository(&path_string(&site.repo_root))?;
                let trusted = trust::is_trusted(&backend, &path_string(&site.root));
                Ok((data, !scan.candidates.is_empty(), trusted))
            }
        });
        self.opening = Some(cx.spawn_in(window, async move |this, cx| {
            let loaded: Result<_, String> = load.await;
            this.update_in(cx, |this, window, cx| match loaded {
                Ok((data, has_siblings, trusted)) => {
                    this.opening = None;
                    let show =
                        move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                            this.has_sibling_projects = has_siblings;
                            this.show_site(site, data, window, cx);
                            if !trusted {
                                this.ask_for_trust(window, cx);
                            }
                        };
                    this.leave_site(show, window, cx);
                    cx.notify();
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
        let media = session.read(cx).media.clone();
        cx.subscribe_in(&media, window, Self::on_entry_event)
            .detach();
        let root = session.read(cx).root();
        self.preview
            .update(cx, |preview, cx| preview.open_site(root, cx));
        self.leave_file(cx);
        self.history.clear();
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
        self.site = Some(session.clone());
        self.flyout.close();
        if let Some(SidePanel::Connections(panel)) = &mut self.side_panel {
            *panel = cx.new(|cx| ConnectionsPanel::new(session, cx));
        }
        self.choice = None;
        self.opening = None;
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
            files.set_files(&root, data.tree.clone(), config, cx);
            files.set_notices(data.notices(), cx)
        });
        self.show_seo_site(cx);
    }

    /// Tells the Search/Socials tab about the site.
    fn show_seo_site(&self, cx: &mut Context<Self>) {
        let Some(site) = &self.site else { return };
        let config = &site.read(cx).data.schemas.config;
        let seo = SeoSite {
            root: site.read(cx).root(),
            config: config.clone(),
            cdn_public_urls: config
                .cdn_sources
                .iter()
                .flatten()
                .map(|source| source.public_url.clone())
                .collect(),
            address: self.git.read(cx).site_url.clone(),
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
            SiteEvent::Refreshed => {
                self.show_files(cx);
                self.show_moved_page(window, cx);
            }
            SiteEvent::PagesListed => self.show_moved_page(window, cx),
            SiteEvent::FilesChanged(paths) => {
                let open = self.session.read(cx).file().file_path().map(str::to_string);
                if open.is_some_and(|open| paths.contains(&open)) {
                    self.reload_open_file(cx);
                }
                self.preview
                    .update(cx, |preview, cx| preview.files_changed(paths, cx));
            }
            SiteEvent::ProjectsChanged => self.refresh_siblings(&site, window, cx),
            SiteEvent::Reopen => self.open_site(site, window, cx),
            SiteEvent::Missing => {
                // It may be on a disk that comes back.
                let leave = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    this.choose_project(path_string(&site.repo_root), window, cx);
                    this.close_site(window, cx);
                    let message = "The selected project directory moved or was removed. \
                                   Choose a project to continue.";
                    notify_error(message, window, cx);
                };
                self.leave_site(leave, window, cx);
            }
            SiteEvent::Formatter(trouble) => {
                if let Some(site) = &self.site {
                    crate::formatting::tell(trouble, site.read(cx).root(), window, cx);
                }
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PreviewEvent::RouteOpened(route) => {
                self.followed = None;
                if let Some(file) = self.file_for_route(route, cx) {
                    self.open_file(file, false, window, cx);
                }
            }
            PreviewEvent::ServerStarted => {
                if let Some(site) = &self.site {
                    site.update(cx, |site, cx| site.list_pages(cx));
                }
            }
            PreviewEvent::Trusted => self.trust_site(window, cx),
            PreviewEvent::OpenFailed(path) => {
                let file = self.listed_file(path, cx);
                self.open_file(file, false, window, cx);
            }
            PreviewEvent::Leaving => cx.notify(),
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

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        if self.site.is_none() {
            return;
        }
        let open = !self.sidebar.is_open();
        self.sidebar
            .set_open(open, !cx.reduce_motion(), Instant::now());
        cx.notify();
    }

    fn show_panes(&mut self, view: PaneView, cx: &mut Context<Self>) {
        if self.site.is_none() {
            return;
        }
        let split = self.editor_split.read(cx).share();
        self.panes
            .show(view, split, !cx.reduce_motion(), Instant::now());
        cx.notify();
    }

    /// Makes the pane in use the only one, or brings the other one back.
    fn expand_pane(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.site.is_none() {
            return;
        }
        let view = if self.panes.view() != PaneView::Combined {
            PaneView::Combined
        } else if self.preview_focus.contains_focused(window, cx) {
            PaneView::Preview
        } else {
            PaneView::Editor
        };
        self.show_panes(view, cx);
    }

    /// Shows something in the left sidebar, or hides it if that's what it shows.
    fn press_tab(&mut self, view: SidebarView, cx: &mut Context<Self>) {
        let open = !self.shows(view);
        self.sidebar
            .set_open(open, !cx.reduce_motion(), Instant::now());
        self.sidebar_view = view;
        cx.notify();
    }

    /// Shows a media library or folder in the editor's pane, at one of its
    /// files if that's wanted.
    fn open_library(
        &mut self,
        tab: MediaTab,
        wanted: Option<Wanted>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.flyout.close();
        self.file_over_library = false;
        cx.notify();
        if let Some(shown) = self.editor.read(cx).library_pane(&tab.value, cx) {
            if let Some(wanted) = wanted {
                shown.update(cx, |library, cx| library.choose(wanted, window, cx));
            }
            return self.visit_library(cx);
        }
        if let Some(media) = self.media.clone() {
            let server = self.preview.read(cx).session(cx);
            let library = media.update(cx, |media, cx| {
                media.open_pane(tab, wanted, server, window, cx)
            });
            self.editor
                .update(cx, |editor, cx| editor.show_library(library, cx));
            self.visit_library(cx);
        }
    }

    /// Notes what's shown of the media library.
    fn visit_library(&mut self, cx: &App) {
        if let Some(place) = self.editor.read(cx).library_place(cx) {
            self.history.visit(place, Instant::now());
        }
    }

    /// Shows what the editor's pane showed before, or after that.
    fn travel(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let place = match back {
            true => self.history.go_back(),
            false => self.history.go_forward(),
        };
        cx.notify();
        match place {
            Some(Place::File(file)) => self.open_file(file, true, window, cx),
            Some(Place::Library { library, file }) => {
                let tabs = self.media.as_ref().map(|media| media.read(cx).tabs(cx));
                let mut tabs = tabs.into_iter().flatten();
                if let Some(tab) = tabs.find(|tab| tab.value == library) {
                    self.open_library(tab, file.map(Wanted::Id), window, cx);
                }
            }
            None => {}
        }
    }

    /// Shows an image that a field refers to where it is in its library.
    fn open_media(&mut self, image: &MediaReference, window: &mut Window, cx: &mut Context<Self>) {
        let Some(media) = &self.media else { return };
        let mut tabs = media.read(cx).tabs(cx).into_iter();
        let Some(tab) = tabs.find(|tab| tab.value == image.library) else {
            return;
        };
        // What was just typed about it goes along.
        if let Some(site) = &self.site {
            let index = site.read(cx).media.clone();
            index.update(cx, |index, cx| index.save_entries(cx));
        }
        let wanted = Wanted::Entry(image.entry.clone());
        self.open_library(tab, Some(wanted), window, cx);
    }

    fn shows(&self, view: SidebarView) -> bool {
        self.sidebar.is_open() && self.sidebar_view == view
    }

    fn render_choice(&self, choice: &ProjectChoice, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.color(Token::TextMuted);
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
                let framework = project.info.kind.framework();
                h_flex()
                    .id(("project", index))
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .w_full()
                    .px_3()
                    .py_2p5()
                    .gap_2()
                    .rounded(cx.radius())
                    .border_1()
                    .border_color(cx.color(Token::BackgroundModifierBorder))
                    .hover(|row| row.bg(cx.color(Token::BackgroundModifierHover)))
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
                                .text_color(cx.color(Token::TextMuted))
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

    /// Moves the panes and sidebars along, and has the preview keep up.
    fn advance_layout(&mut self, window: &Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let split = self.editor_split.read(cx).share();
        let left = self.sidebar.advance(now);
        let right = self.side_slide.advance(now);
        let panes = self.panes.advance(split, now);
        let moving = left || right || panes;
        if moving {
            window.request_animation_frame();
        }
        if !self.side_slide.is_open() && !right {
            self.side_panel = None;
        }
        // From what doesn't change on the way, as the rest is a frame behind.
        let sidebar = |slide: &Slide, split: &Entity<Split>| match slide.is_open() {
            true => split.read(cx).length() + DIVIDER,
            false => px(0.),
        };
        let room = self.sidebar_split.read(cx).room()
            - sidebar(&self.sidebar, &self.sidebar_split)
            - sidebar(&self.side_slide, &self.side_split);
        let coming = moving.then(|| preview_frame(self.panes.target(split), split, room));
        let margin = preview_margin(self.panes.line(split), split);
        // Beside the editor, the line between the two is what can be dragged.
        let alone = self.panes.view() == PaneView::Preview;
        let draggable = self.panes.rests_at(PaneView::Preview);
        self.preview.update(cx, |preview, cx| {
            preview.set_margin(margin);
            preview.expect_width(coming, cx);
            preview.set_alone(alone, cx);
            preview.set_draggable(draggable, cx);
        });
    }

    /// Shows a panel in the right sidebar, or hides it if it's the one shown.
    fn press_side_tab(&mut self, view: SideView, cx: &mut Context<Self>) {
        let Some(site) = self.site.clone() else {
            return;
        };
        let open = !self.shows_side(view);
        if open && self.side_panel.as_ref().map(SidePanel::view) != Some(view) {
            let git = self.git.clone();
            self.side_panel = Some(match view {
                SideView::Themes => SidePanel::Themes(cx.new(ThemesPanel::new)),
                SideView::Connections => {
                    SidePanel::Connections(cx.new(|cx| ConnectionsPanel::new(site, cx)))
                }
                SideView::Deployments => {
                    SidePanel::Deployments(cx.new(|cx| DeploymentPanel::new(git, cx)))
                }
            });
        }
        self.side_slide
            .set_open(open, !cx.reduce_motion(), Instant::now());
        cx.notify();
    }

    fn shows_side(&self, view: SideView) -> bool {
        self.side_slide.is_open() && self.side_panel.as_ref().map(SidePanel::view) == Some(view)
    }

    /// The strip at the window's left edge, with what opens in a dialog.
    fn render_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let button = |id: &'static str, icon, label: &'static str, cx: &App| {
            let button = quiet_button(id, label).child(Icon::new(icon).with_size(ICON));
            strip_button(button, false, cx)
        };
        let site = self.site.as_ref();
        let has_library = site.is_some_and(|site| {
            let config = &site.read(cx).data.schemas.config;
            config.media_libraries.iter().flatten().next().is_some()
        });
        let open_file = "Open a file";
        let open_recent = "Open a recent repository";
        let settings = "Settings";
        v_flex()
            .flex_none()
            .h_full()
            .gap_1()
            .py(GUTTER)
            .pl(STRIP_PADDING)
            .bg(cx.color(Token::BackgroundSecondary))
            .child(
                button("strip-open-file", IconName::FileSearch, open_file, cx)
                    .tooltip_with_action(open_file, &OpenFile, None)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_file_palette(window, cx)),
                    ),
            )
            .child({
                let label = "Import images";
                button("strip-import", IconName::ImagePlus, label, cx)
                    .tooltip(label)
                    .disabled(!has_library)
                    .on_click(cx.listener(|this, _, window, cx| this.import(window, cx)))
            })
            .child(div().flex_1())
            // Below are those that are about more than this site.
            .child(
                button("strip-open-recent", IconName::FolderClock, open_recent, cx)
                    .tooltip_with_action(open_recent, &OpenRecent, None)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_recent_palette(window, cx)),
                    ),
            )
            .child({
                let label = "Open a repository";
                button("strip-open-repository", IconName::FolderOpen, label, cx)
                    .tooltip(label)
                    .on_click(cx.listener(|this, _, window, cx| this.choose_repository(window, cx)))
            })
            .child(
                button("strip-settings", IconName::Settings, settings, cx)
                    .tooltip_with_action(settings, &OpenSettings, None)
                    .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx))),
            )
    }

    fn open_settings(&self, window: &mut Window, cx: &mut App) {
        let root = self.site.as_ref().map(|site| site.read(cx).root());
        crate::settings_dialog::open(root, window, cx);
    }

    /// The strip at the window's right edge, about the site's repository.
    fn render_git_strip(&self, cx: &App) -> impl IntoElement {
        v_flex()
            .flex_none()
            .w(STRIP_WIDTH)
            .h_full()
            .gap_1()
            .py(GUTTER)
            .bg(cx.color(Token::BackgroundSecondary))
            .child(self.git_action.clone())
            .children(branch_button(&self.git, cx))
    }

    /// Asks for images to import, starting from the library shown.
    fn import(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(site) = &self.site {
            let context = MediaContext {
                site: site.clone(),
                session: self.session.clone(),
            };
            let open = self.editor.read(cx).media_library(cx);
            import_chosen(&context, open, window, cx);
        }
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

    /// The editor and the preview, as far as each is in the window.
    fn render_panes(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let split = self.editor_split.read(cx);
        let (share, room) = (split.share(), split.room());
        let line = self.panes.line(share);
        let backdrop = cx.color(Token::BackgroundSecondary);
        // Smaller than beside the other one, a pane is on its way out. It keeps
        // its width then, and moves with the line.
        let slot = |shown: f32, least: f32, from_right: bool, content: AnyElement| {
            let slot = div().relative().h_full().min_w_0().bg(backdrop);
            if shown >= least {
                return slot.child(content);
            }
            slot.overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .map(|pane| match from_right {
                            true => pane.right_0(),
                            false => pane.left_0(),
                        })
                        .w(room * least)
                        .child(content),
                )
                .child(shade(shown / least, from_right, backdrop))
        };
        let editor = (line > 0.).then(|| {
            let margin = editor_margin(line, share);
            let pane = div()
                .track_focus(&self.editor_focus)
                .relative()
                .size_full()
                .py(GUTTER)
                .pl(GUTTER)
                .pr(margin)
                .child(self.editor.clone());
            slot(line, share, true, pane.into_any_element())
                .flex_none()
                .w(relative(line))
        });
        let preview = (line < 1.).then(|| {
            let pane = div()
                .track_focus(&self.preview_focus)
                .size_full()
                .child(self.preview.clone());
            slot(1. - line, 1. - share, false, pane.into_any_element()).flex_1()
        });
        h_flex()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .children(editor)
            .children(preview)
            .when(self.panes.rests_at(PaneView::Combined), |panes| {
                panes.child(split_handle("editor-split", &self.editor_split, GUTTER, cx))
            })
            .child(drag_layer(&self.editor_split, cx))
    }

    /// The window's own header, with the Mac window controls in it.
    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.panes.view();
        let selected = PaneView::ALL.iter().position(|choice| *choice == view);
        let tabs =
            TabBar::new("pane-view")
                .segmented()
                .small()
                .selected_index(selected.unwrap_or_default())
                .children(PaneView::ALL.map(pane_tab))
                .on_click(cx.listener(|this, index: &usize, _, cx| {
                    this.show_panes(PaneView::ALL[*index], cx)
                }));
        header("window-header", cx)
            .h(WINDOW_HEADER_HEIGHT)
            .pt(px(10.))
            .px_0()
            .gap_0()
            .border_b_0()
            .bg(cx.color(Token::BackgroundSecondary))
            .child(self.render_sidebar_controls(cx))
            // Over the panes, wherever the sidebars leave them.
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .justify_center()
                    .child(controls().child(tabs)),
            )
            .child(self.render_side_controls(cx))
    }

    /// The left sidebar's part of the header: what it can show.
    fn render_sidebar_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = |id: &'static str, icon, name: &str, view, cx: &mut Context<Self>| {
            let on = self.shows(view);
            let label = format!("{} {name}", if on { "Hide" } else { "Show" });
            strip_button(icon_button(id, icon, label), on, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.press_tab(view, cx)))
        };
        let sidebar = self.sidebar_split.read(cx).length() * self.sidebar.shown();
        h_flex()
            .flex_none()
            .w((STRIP_WIDTH + sidebar).max(HEADER_SIDE))
            .pl(TRAFFIC_LIGHT_INSET + px(6.))
            .child(
                controls()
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
                    )),
            )
    }

    /// The same for the right sidebar.
    fn render_side_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let themes = icon_button("themes-tab", IconName::Palette, "Themes");
        let themes = strip_button(themes, self.shows_side(SideView::Themes), cx)
            .on_click(cx.listener(|this, _, _, cx| this.press_side_tab(SideView::Themes, cx)));
        let connections = icon_button("connections-tab", IconName::Plug, "Connections");
        let connections = strip_button(connections, self.shows_side(SideView::Connections), cx)
            .on_click(cx.listener(|this, _, _, cx| this.press_side_tab(SideView::Connections, cx)));
        let deployments = deployment_tab(&self.git, self.shows_side(SideView::Deployments), cx)
            .on_click(cx.listener(|this, _, _, cx| this.press_side_tab(SideView::Deployments, cx)));
        let sidebar = self.side_split.read(cx).length() * self.side_slide.shown();
        h_flex()
            .flex_none()
            .w((STRIP_WIDTH + sidebar).max(HEADER_SIDE))
            .pr(STRIP_PADDING)
            // They stay in the corner, whether the sidebar is open or not.
            .justify_end()
            .child(
                controls()
                    .child(themes)
                    .child(connections)
                    .child(deployments),
            )
    }

    fn render_body(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panes = h_flex()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_start()
            .when(self.sidebar.shown() > 0., |body| {
                body.child(self.render_sidebar(cx)).child(divider(
                    "sidebar-divider",
                    &self.sidebar_split,
                    cx.color(Token::BackgroundSecondary),
                    cx,
                ))
            })
            .child(self.render_panes(cx))
            .when_some(self.side_panel.clone(), |panes, panel| {
                panes
                    .child(divider(
                        "side-divider",
                        &self.side_split,
                        cx.color(Token::BackgroundSecondary),
                        cx,
                    ))
                    .child(sliding(
                        &self.side_slide,
                        &self.side_split,
                        div()
                            .size_full()
                            .pt(GUTTER)
                            .pr(GUTTER)
                            .child(panel.render()),
                        cx,
                    ))
            })
            .child(drag_layer(&self.sidebar_split, cx))
            .child(drag_layer(&self.side_split, cx));
        let body = h_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(self.render_strip(cx))
            .child(panes)
            .child(self.render_git_strip(cx))
            .children(self.render_flyout(window, cx));
        v_flex()
            .size_full()
            .child(self.render_header(cx))
            .child(body)
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let waiting = self.waits_for_file(cx);
        let menu = self.flyout.view;
        let page = self.preview.read(cx).page();
        let (back, forward) = (self.history.can_go_back(), self.history.can_go_forward());
        self.editor.update(cx, |editor, cx| {
            editor.set_waiting(waiting);
            editor.set_chooser(menu);
            editor.set_can_go(back, forward);
            editor.set_page(page, cx);
        });
        self.advance_layout(window, cx);
        let split = self.editor_split.read(cx).share();
        let line = self.panes.line(split);
        // A page that is always on top would stick out while it slides.
        let in_place = line <= split || (line < 1. && !WebPreview::ALWAYS_ON_TOP);
        let preview_drawn = self.site.is_some() && self.choice.is_none() && in_place;
        let covered = !preview_drawn
            || self.menu_open
            || window.has_active_dialog(cx)
            || window.has_active_sheet(cx)
            || self.flyout.view.is_some();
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
            .bg(cx.color(Token::BackgroundPrimary))
            .text_color(cx.color(Token::TextNormal))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && this.flyout.view.is_some() {
                    this.flyout.close();
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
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
            .on_action(
                cx.listener(|this, _: &OpenSettings, window, cx| this.open_settings(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(
                cx.listener(|this, _: &ShowEditor, _, cx| this.show_panes(PaneView::Editor, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ShowCombined, _, cx| {
                    this.show_panes(PaneView::Combined, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &ShowPreview, _, cx| this.show_panes(PaneView::Preview, cx)),
            )
            .on_action(cx.listener(|this, _: &ExpandPane, window, cx| this.expand_pane(window, cx)))
            .on_action(cx.listener(|this, _: &Find, window, cx| {
                if this.panes.view() == PaneView::Preview {
                    this.show_panes(PaneView::Combined, cx);
                }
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
            .on_action(
                cx.listener(|this, _: &CloseWindow, window, cx| this.close_window(window, cx)),
            )
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .on_action(|_: &ToggleFullScreen, window, _| window.toggle_fullscreen())
            .on_drag_move(|event: &DragMoveEvent<ExternalPaths>, window, cx| {
                // After a key press nothing counts as under the pointer until
                // the mouse moves, which files dragged in don't count as. They
                // would be dropped on nothing.
                if window.last_input_was_keyboard() {
                    let moved = PlatformInput::MouseMove(event.event.clone());
                    window.defer(cx, move |window, cx| {
                        window.dispatch_event(moved, cx);
                    });
                }
            })
            .on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| {
                if let Some(site) = &this.site {
                    let context = MediaContext {
                        site: site.clone(),
                        session: this.session.clone(),
                    };
                    let open = this.editor.read(cx).media_library(cx);
                    import_dropped(&context, open, files.paths(), window, cx);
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
                    .border_color(cx.color(Token::BackgroundModifierBorder))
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
        .bg(cx.color(Token::BackgroundSecondary));
    if shown == 1. {
        return sidebar.w(split.width()).child(content);
    }
    sidebar
        .w(split.length() * shown)
        .child(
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
        .child(shade(
            shown,
            !split.sizes_right(),
            cx.color(Token::BackgroundSecondary),
        ))
}

/// Lets what slides out look as if it goes under the sidebar beside it, at the
/// left or the right, instead of being cut off there.
fn shade(shown: f32, at_left: bool, color: Hsla) -> impl IntoElement {
    let angle = if at_left { 90. } else { 270. };
    let clear = linear_color_stop(color.opacity(0.), 1.);
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .map(|shade| match at_left {
            true => shade.left_0(),
            false => shade.right_0(),
        })
        .w(shade_width(shown))
        .bg(linear_gradient(angle, linear_color_stop(color, 0.), clear))
}

fn pane_tab(view: PaneView) -> Tab {
    let (icon, action): (_, &dyn Action) = match view {
        PaneView::Editor => (IconName::SquarePen, &ShowEditor),
        PaneView::Combined => (IconName::SquareSplitHorizontal, &ShowCombined),
        PaneView::Preview => (IconName::Globe, &ShowPreview),
    };
    let action = action.boxed_clone();
    Tab::new()
        .aria_label(view.label())
        .tooltip(move |window, cx| {
            let tooltip = Tooltip::new(view.label());
            tooltip.action(action.as_ref(), None).build(window, cx)
        })
        .child(Icon::new(icon).with_size(px(15.)))
}

/// Between the buttons at an edge of the window and that edge.
const STRIP_PADDING: Pixels = px(9.);
/// Of a strip, with its buttons.
const STRIP_WIDTH: Pixels = px(35.);
/// Between the buttons of the header.
const CONTROL_GAP: Pixels = px(2.);
/// What each side of the header takes at least, so that what's between them is
/// in the middle of the window while the sidebars are closed.
const HEADER_SIDE: Pixels = px(144.);

/// Buttons in the header. Pressing them must not move the window, as pressing
/// the header does.
fn controls() -> Div {
    h_flex().flex_none().gap(CONTROL_GAP).occlude()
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
