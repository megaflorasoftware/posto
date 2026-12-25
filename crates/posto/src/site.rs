//! The open site: its project type, schemas and files, kept in step with disk.

use crate::file_session::FileSession;
use crate::media::MediaIndex;
use gpui_kit::{prelude::*, *};
use posto_backend::paths::PathExt as _;
use posto_backend::watch::WatchSession;
use posto_backend::NativeIo;
use posto_core::project::adapter::{
    invalidation_scopes_for_paths, InvalidationScope, ProjectAdapter, SiteComponents,
};
use posto_core::project::detect::{detect_project, ProjectInfo};
use posto_core::project::folders::watch_ignores;
use posto_core::project::registry::project_adapter;
use posto_core::project::workspace::{
    decide_workspace, scan_workspace, workspace_files, workspace_layout_changed, WorkspaceDecision,
    WorkspaceScan,
};
use posto_core::{BodySyntax, Diagnostic, FileGroup, ProjectIo as _};
use posto_engine::file_groups::{load_data_groups, load_physical_groups};
use posto_engine::schemas::Schemas;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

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

    fn root_str(&self) -> String {
        self.root.to_text()
    }

    fn repo_root_str(&self) -> String {
        self.repo_root.to_text()
    }
}

/// The projects in a repository. Blocks.
pub fn scan_repository(repo_root: &str) -> Result<WorkspaceScan, String> {
    let inventory = posto_backend::workspace::scan_projects(repo_root.to_string())?;
    Ok(scan_workspace(repo_root, &inventory))
}

/// Which project to open in a repository: the one used last time, the only
/// one there is, or one the user has to choose. Blocks.
pub fn resolve_repository(
    repo_root: &str,
    remembered: Option<String>,
) -> Result<WorkspaceDecision, String> {
    let decision = decide_workspace(repo_root, &scan_repository(repo_root)?);
    Ok(match (decision, remembered) {
        (WorkspaceDecision::Open { .. }, Some(work_dir)) => WorkspaceDecision::Open {
            work_dir,
            automatic: true,
        },
        (decision, _) => decision,
    })
}

/// Everything read from disk when a site opens or changes.
#[derive(Clone)]
pub struct SiteData {
    pub project: ProjectInfo,
    pub schemas: Arc<Schemas>,
    pub groups: Arc<Vec<FileGroup>>,
    /// Those that documents don't import.
    pub components: Arc<SiteComponents>,
    /// Go up when the components' sources, or the site's address, may have
    /// changed.
    pub components_revision: usize,
    pub site_url_revision: usize,
}

impl SiteData {
    /// Blocks.
    pub fn load(site: &Site) -> Result<Self, String> {
        let root = site.root_str();
        let project = detect_project(&root, &NativeIo)?;
        let schemas = Schemas::load(&root, project_adapter(project.kind), &NativeIo, None);
        let mut data = Self {
            project,
            schemas: Arc::new(schemas),
            groups: Arc::default(),
            components: Arc::default(),
            components_revision: 0,
            site_url_revision: 0,
        };
        data.list_files(&root)?;
        data.read_components(&root);
        Ok(data)
    }

    fn read_components(&mut self, root: &str) {
        let source = self.adapter().capabilities().component_blocks;
        let components = SiteComponents::load(source, root, &self.schemas.config, &NativeIo);
        self.components = Arc::new(components);
    }

    /// What in the body of the file at `path` isn't Markdown.
    pub fn body_syntax(&self, path: &str) -> BodySyntax {
        self.adapter()
            .body_syntax(path, &self.components.shortcodes)
    }

    /// Lists the site's folders, then the entries of its data files.
    fn list_files(&mut self, root: &str) -> Result<(), String> {
        let mut groups = load_physical_groups(root)?;
        groups.extend(load_data_groups(root, Some(&self.schemas.config)));
        self.groups = Arc::new(groups);
        Ok(())
    }

    /// What to tell the user about the project and its schemas.
    pub fn notices(&self) -> Vec<Diagnostic> {
        let project = self.project.diagnostic.iter().map(|message| Diagnostic {
            feature: "project".into(),
            collection: None,
            code: "project-type".into(),
            message: message.clone(),
        });
        let schemas = self.schemas.config.diagnostics.iter().flatten().cloned();
        project.chain(schemas).collect()
    }

    pub fn adapter(&self) -> &'static dyn ProjectAdapter {
        project_adapter(self.project.kind)
    }

    /// Rereads what `changed` affects; the file list always. Blocks.
    fn refresh(&self, site: &Site, changed: &BTreeSet<String>) -> Result<Refreshed, String> {
        let root = site.root_str();
        if !NativeIo.path_exists(&root, Some(posto_core::PathKind::Directory))? {
            return Ok(Refreshed::Missing);
        }
        let changed: Vec<_> = changed.iter().collect();
        let scopes = invalidation_scopes_for_paths(
            self.adapter(),
            &root,
            &changed,
            Some(&self.schemas.config),
        );
        let mut next = self.clone();
        if scopes.contains(&InvalidationScope::ProjectType) {
            let project = detect_project(&root, &NativeIo)?;
            if project.kind != self.project.kind {
                return Ok(Refreshed::OtherProjectType);
            }
            next.project = project;
        }
        let preferences = format!("{root}/.posto/");
        if scopes.contains(&InvalidationScope::DerivedConfig)
            || changed.iter().any(|path| path.starts_with(&preferences))
        {
            let schemas = Schemas::load(&root, self.adapter(), &NativeIo, Some(&self.schemas));
            next.schemas = Arc::new(schemas);
        }
        if scopes.contains(&InvalidationScope::ComponentSchemas) {
            next.components_revision += 1;
            next.read_components(&root);
        }
        if scopes.contains(&InvalidationScope::SiteUrl) {
            next.site_url_revision += 1;
        }
        next.list_files(&root)?;
        Ok(Refreshed::Data(next))
    }
}

enum Refreshed {
    Data(SiteData),
    /// The folder was moved or deleted.
    Missing,
    OtherProjectType,
}

pub enum SiteEvent {
    /// `data` was read again.
    Refreshed,
    /// These files changed, inside the app or outside it.
    FilesChanged(Vec<String>),
    /// Projects may have been added to or removed from the repository.
    ProjectsChanged,
    /// The folder is gone, so the window has to offer another project.
    Missing,
    /// The site is another kind of project now and has to be opened again.
    Reopen,
    Error(String),
}

pub struct SiteSession {
    pub site: Site,
    pub data: SiteData,
    pub media: Entity<MediaIndex>,
    /// The file open in this window.
    pub session: Entity<FileSession>,
    watch: WatchSession,
    /// Changed paths the running refresh doesn't cover.
    pending: Option<BTreeSet<String>>,
    refreshing: Option<Task<()>>,
    waiting: Vec<async_channel::Sender<()>>,
    /// The pending refresh follows a pull or a checkout, whose failure is
    /// told as the workspace's.
    pending_after_pull: bool,
    /// The same, for the refresh running now.
    running_after_pull: bool,
    _watching: Task<()>,
}

impl EventEmitter<SiteEvent> for SiteSession {}

impl SiteSession {
    pub fn new(
        site: Site,
        data: SiteData,
        session: Entity<FileSession>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (changes, incoming) = async_channel::unbounded();
        let watch = WatchSession::new();
        if let Err(error) = start_watching(&watch, &site, data.adapter(), changes) {
            log::error!("could not watch the site: {error}");
        }
        let watching = cx.spawn(async move |this, cx| {
            while let Ok(paths) = incoming.recv().await {
                let handled = this.update(cx, |this, cx| this.files_changed(paths, cx));
                if handled.is_err() {
                    break;
                }
            }
        });
        let root = site.root_str();
        Self {
            media: cx.new(|cx| MediaIndex::new(root, cx)),
            site,
            data,
            session,
            watch,
            pending: None,
            refreshing: None,
            waiting: Vec::new(),
            pending_after_pull: false,
            running_after_pull: false,
            _watching: watching,
        }
    }

    pub fn root(&self) -> String {
        self.site.root_str()
    }

    fn files_changed(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        let (repo_root, root) = (self.site.repo_root_str(), self.root());
        if workspace_layout_changed(&repo_root, &root, &paths) {
            cx.emit(SiteEvent::ProjectsChanged);
        }
        self.refresh(paths.iter().cloned(), cx);
        self.media
            .update(cx, |media, cx| media.files_changed(&paths, cx));
        cx.emit(SiteEvent::FilesChanged(paths));
    }

    /// Reads the site again after `changed`. Calls during a refresh are
    /// gathered into one that follows it, so results always land in order.
    pub fn refresh(&mut self, changed: impl IntoIterator<Item = String>, cx: &mut Context<Self>) {
        self.pending.get_or_insert_default().extend(changed);
        if self.refreshing.is_none() {
            self.refreshing = Some(cx.spawn(async move |this, cx| {
                while let Ok(Some(refresh)) = this.update(cx, |this, cx| this.next_refresh(cx)) {
                    let refreshed = refresh.await;
                    if this
                        .update(cx, |this, cx| this.finish_refresh(refreshed, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        }
    }

    /// Reads the site again, and waits until it has been.
    pub fn refresh_now(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let (sender, receiver) = async_channel::bounded(1);
        self.waiting.push(sender);
        self.refresh([], cx);
        cx.background_executor().spawn(async move {
            receiver.recv().await.ok();
        })
    }

    /// Reads the site again after a pull or a checkout changed the working
    /// tree, and waits until it has been.
    pub fn refresh_after_pull(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.pending_after_pull = true;
        self.refresh_now(cx)
    }

    fn next_refresh(&mut self, cx: &mut Context<Self>) -> Option<Task<Result<Refreshed, String>>> {
        self.running_after_pull = std::mem::take(&mut self.pending_after_pull);
        let Some(changed) = self.pending.take() else {
            self.refreshing = None;
            // Dropping these tells whoever is waiting.
            self.waiting.clear();
            return None;
        };
        let (site, data) = (self.site.clone(), self.data.clone());
        Some(
            cx.background_executor()
                .spawn(async move { data.refresh(&site, &changed) }),
        )
    }

    fn finish_refresh(&mut self, refreshed: Result<Refreshed, String>, cx: &mut Context<Self>) {
        cx.emit(match refreshed {
            Ok(Refreshed::Data(data)) => {
                self.data = data;
                SiteEvent::Refreshed
            }
            Ok(Refreshed::Missing) => {
                self.watch.stop();
                SiteEvent::Missing
            }
            Ok(Refreshed::OtherProjectType) => SiteEvent::Reopen,
            Err(error) if self.running_after_pull => {
                SiteEvent::Error(format!("Could not refresh workspace: {error}"))
            }
            Err(error) => SiteEvent::Error(error),
        });
        cx.notify();
    }
}

fn start_watching(
    watch: &WatchSession,
    site: &Site,
    adapter: &dyn ProjectAdapter,
    changes: async_channel::Sender<Vec<String>>,
) -> Result<(), String> {
    let ignores = watch_ignores(adapter, &site.root_str(), &NativeIo);
    let extra_paths = (site.repo_root != site.root).then(|| {
        workspace_files()
            .iter()
            .map(|name| site.repo_root.join(name).to_text())
            .collect()
    });
    watch.watch_root(
        site.root_str(),
        ignores,
        extra_paths,
        Some(site.repo_root_str()),
        move |changed| {
            changes.try_send(changed.paths).ok();
        },
    )
}
