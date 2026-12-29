//! The open site: its project type, schemas and files, kept in step with disk.

use crate::backend::run;
use crate::file_session::FileSession;
use crate::media::MediaIndex;
use gpui_kit::{prelude::*, *};
use posto_backend::format::{self, Trouble};
use posto_backend::pages::list_pages;
use posto_backend::paths::PathExt as _;
use posto_backend::watch::WatchSession;
use posto_backend::NativeIo;
use posto_core::project::adapter::{IgnoreRule, InvalidationScope};
use posto_core::project::described::without_described;
use posto_core::project::detect::{detect_project, ProjectInfo};
use posto_core::project::folders::watch_ignores;
use posto_core::project::routes::{pages_may_change, FileRoute, RouteIndex, SiteFiles};
use posto_core::project::workspace::{
    decide_workspace, scan_workspace, workspace_files, workspace_layout_changed, WorkspaceDecision,
    WorkspaceScan,
};
use posto_core::project::{Project, ProjectComponents, SiteView};
use posto_core::{BodySyntax, FileGroup, ProjectIo as _};
use posto_engine::changes::affected_by;
use posto_engine::file_groups::{load_data_groups, load_physical_groups};
use posto_engine::form::ReferenceChoices;
use posto_engine::notices::{site_notices, Notice};
use posto_engine::schemas::Schemas;
use posto_engine::sidebar_tree::{sidebar_display_tree, DisplayGroupNode};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// How long it has to be quiet before asking the framework for its pages.
/// Typing in a field saves it again and again, and the answer can take as long
/// as a build.
const PAGES_DELAY: Duration = Duration::from_millis(2000);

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
    /// What was detected, and what that makes it.
    pub info: ProjectInfo,
    pub project: Project,
    pub schemas: Arc<Schemas>,
    /// What the site's tools write, which isn't watched.
    ignores: Arc<Vec<IgnoreRule>>,
    pub groups: Arc<Vec<FileGroup>>,
    /// Those that documents don't import.
    pub components: Arc<ProjectComponents>,
    /// The same as the sidebar has them.
    pub tree: Arc<Vec<DisplayGroupNode>>,
    /// What reference fields offer of them.
    pub choices: Arc<ReferenceChoices>,
    /// Which page each file makes.
    pub routes: Arc<RouteIndex>,
    /// What it's made of: what the framework's conventions say, and what the
    /// framework itself said, if it can.
    conventional_pages: Arc<Vec<FileRoute>>,
    listed_pages: Arc<Vec<FileRoute>>,
    /// Go up when the components' sources, or the site's address, may have
    /// changed.
    pub components_revision: usize,
    pub site_url_revision: usize,
    /// Goes up when the framework may say something else.
    pages_revision: usize,
}

impl SiteData {
    /// Blocks.
    pub fn load(site: &Site) -> Result<Self, String> {
        let root = site.root_str();
        let info = detect_project(&root, &NativeIo)?;
        let project = Project::from(&info);
        let schemas = Schemas::load(&root, &project, &NativeIo, None);
        let mut data = Self {
            ignores: Arc::new(watch_ignores(&project, &root, &NativeIo)),
            info,
            project,
            schemas: Arc::new(schemas),
            groups: Arc::default(),
            components: Arc::default(),
            tree: Arc::default(),
            choices: Arc::default(),
            routes: Arc::default(),
            conventional_pages: Arc::default(),
            listed_pages: Arc::default(),
            components_revision: 0,
            site_url_revision: 0,
            pages_revision: 0,
        };
        data.list_files(&root)?;
        data.read_components(&root);
        data.index_routes(&root);
        data.present_files(&root);
        Ok(data)
    }

    fn read_components(&mut self, root: &str) {
        let components = self.project.components(&self.view(root));
        self.components = Arc::new(components);
    }

    /// What the project is asked about.
    pub fn view<'a>(&'a self, root: &'a str) -> SiteView<'a> {
        SiteView {
            root,
            config: &self.schemas.config,
            io: &NativeIo,
        }
    }

    fn body_syntax(&self, root: &str, path: &str) -> BodySyntax {
        self.project
            .body_syntax(&self.view(root), path, &self.components)
    }

    /// Gets the files ready to be shown, which takes a while for thousands.
    /// Blocks.
    fn present_files(&mut self, root: &str) {
        let config = &self.schemas.config;
        self.tree = Arc::new(sidebar_display_tree(&self.groups, Some(config), root));
        let choices = self
            .choices
            .refreshed(config, root, &self.groups, &self.project);
        self.choices = Arc::new(choices);
    }

    /// Lists the site's folders, then the entries of its data files.
    fn list_files(&mut self, root: &str) -> Result<(), String> {
        let mut groups = load_physical_groups(root, &self.schemas.config)?;
        groups.extend(load_data_groups(root, Some(&self.schemas.config)));
        self.groups = Arc::new(groups);
        Ok(())
    }

    /// Works out where the files' pages are. Blocks.
    fn index_routes(&mut self, root: &str) {
        let pages = self.project.file_routes(&SiteFiles {
            root,
            config: &self.schemas.config,
            groups: &self.groups,
            io: &NativeIo,
        });
        let listed = without_described(&self.schemas.config, root, self.listed_pages.to_vec());
        self.routes = Arc::new(RouteIndex::new(pages.clone(), &listed));
        self.conventional_pages = Arc::new(pages);
    }

    /// What to tell the user about the project and its schemas.
    pub fn notices(&self) -> Vec<Notice> {
        site_notices(&self.info, &self.schemas, &self.conventional_pages)
    }

    /// Rereads what `changed` affects; the file list always. Blocks.
    fn refresh(&self, site: &Site, changed: &BTreeSet<String>) -> Result<Refreshed, String> {
        let root = site.root_str();
        if !NativeIo.path_exists(&root, Some(posto_core::PathKind::Directory))? {
            return Ok(Refreshed::Missing);
        }
        let changed: Vec<_> = changed.iter().collect();
        let scopes = affected_by(&root, &self.project, &self.schemas.config, &changed);
        let mut next = self.clone();
        if scopes.contains(&InvalidationScope::ProjectType) {
            let info = detect_project(&root, &NativeIo)?;
            if (info.kind, &info.sources) != (self.info.kind, &self.info.sources) {
                return Ok(Refreshed::OtherProjectType);
            }
            next.info = info;
        }
        if scopes.contains(&InvalidationScope::DerivedConfig) {
            next.schemas = self.schemas.reload(&root, &self.project, &NativeIo);
            // The same files say these.
            let ignores = watch_ignores(&self.project, &root, &NativeIo);
            if ignores != *self.ignores {
                next.ignores = Arc::new(ignores);
            }
        }
        if scopes.contains(&InvalidationScope::ComponentSchemas) {
            next.components_revision += 1;
            next.read_components(&root);
        }
        if scopes.contains(&InvalidationScope::SiteUrl) {
            next.site_url_revision += 1;
        }
        next.list_files(&root)?;
        let schemas_changed = !Arc::ptr_eq(&next.schemas, &self.schemas);
        let templates_changed = scopes.contains(&InvalidationScope::Routes);
        // Files' fields are listed with them.
        let files_changed = next.groups != self.groups;
        if schemas_changed || files_changed {
            next.present_files(&root);
        }
        if schemas_changed || templates_changed || files_changed {
            next.index_routes(&root);
            let pages_changed = pages_may_change(
                (&self.groups, &self.conventional_pages),
                (&next.groups, &next.conventional_pages),
                &self.listed_pages,
            );
            if schemas_changed || templates_changed || pages_changed {
                next.pages_revision += 1;
            }
        }
        Ok(Refreshed::Data(Box::new(next)))
    }
}

enum Refreshed {
    Data(Box<SiteData>),
    /// The folder was moved or deleted.
    Missing,
    OtherProjectType,
}

pub enum SiteEvent {
    /// `data` was read again.
    Refreshed,
    /// `data.routes` is what the framework says now.
    PagesListed,
    /// These files changed, inside the app or outside it.
    FilesChanged(Vec<String>),
    /// Projects may have been added to or removed from the repository.
    ProjectsChanged,
    /// The folder is gone, so the window has to offer another project.
    Missing,
    /// The site is another kind of project now and has to be opened again.
    Reopen,
    /// The site's formatter doesn't work.
    Formatter(Trouble),
    Error(String),
}

pub struct SiteSession {
    pub site: Site,
    pub data: SiteData,
    pub media: Entity<MediaIndex>,
    /// The file open in this window.
    pub session: Entity<FileSession>,
    watch: WatchSession,
    /// Where the watcher tells what changed.
    changes: async_channel::Sender<Vec<String>>,
    /// Changed paths the running refresh doesn't cover.
    pending: Option<BTreeSet<String>>,
    refreshing: Option<Task<()>>,
    /// Asks the framework for its pages.
    listing: Option<Task<()>>,
    /// The dev server has run, so it can be asked.
    lists_pages: bool,
    /// The [`SiteData::pages_revision`] it was last asked for.
    listed_revision: Option<usize>,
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
        if let Err(error) = start_watching(&watch, &site, &data, changes.clone()) {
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
        prepare_formatter(root.clone(), cx);
        Self {
            media: cx.new(|cx| MediaIndex::new(root, cx)),
            site,
            data,
            session,
            watch,
            changes,
            pending: None,
            refreshing: None,
            listing: None,
            lists_pages: false,
            listed_revision: None,
            waiting: Vec::new(),
            pending_after_pull: false,
            running_after_pull: false,
            _watching: watching,
        }
    }

    pub fn root(&self) -> String {
        self.site.root_str()
    }

    /// What needed the user's trust can go on.
    pub fn trusted(&self, cx: &mut Context<Self>) {
        prepare_formatter(self.root(), cx);
    }

    /// What in the body of the file at `path` isn't Markdown.
    pub fn body_syntax(&self, path: &str) -> BodySyntax {
        self.data.body_syntax(&self.root(), path)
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

    /// Asks the site's framework for its pages, now and after changes. For
    /// once the dev server runs: then the framework is installed, and isn't
    /// kept from starting it.
    pub fn list_pages(&mut self, cx: &mut Context<Self>) {
        self.lists_pages = true;
        self.listed_revision = None;
        self.list_changed_pages(cx);
    }

    fn list_changed_pages(&mut self, cx: &mut Context<Self>) {
        // One that's running looks again when it's done.
        if self.listing.is_some() || !self.lists_pages {
            return;
        }
        self.listing = Some(cx.spawn(async move |this, cx| loop {
            let Ok(before) = this.update(cx, |this, _| this.data.pages_revision) else {
                return;
            };
            cx.background_executor().timer(PAGES_DELAY).await;
            let revision = this.update(cx, |this, _| this.data.pages_revision);
            if revision.is_ok_and(|revision| revision != before) {
                continue;
            }
            let next = this.update(cx, |this, cx| {
                let revision = this.data.pages_revision;
                if this.listed_revision == Some(revision) {
                    this.listing = None;
                    return None;
                }
                this.listed_revision = Some(revision);
                let (root, conventional) = (this.root(), this.data.conventional_pages.clone());
                let config = this.data.schemas.config.clone();
                Some(run(cx, move |backend| {
                    let pages = list_pages(&backend, &root)?;
                    let listed = without_described(&config, &root, pages.clone());
                    let routes = RouteIndex::new(conventional.to_vec(), &listed);
                    Some((revision, pages, routes))
                }))
            });
            let Ok(Some(list)) = next else { return };
            // Without an answer, such as while the site has an error, what it
            // said before still counts.
            let Some((revision, pages, routes)) = list.await else {
                continue;
            };
            let listed = this.update(cx, |this, cx| {
                this.data.listed_pages = Arc::new(pages);
                if this.data.pages_revision == revision {
                    this.data.routes = Arc::new(routes);
                    cx.emit(SiteEvent::PagesListed);
                }
            });
            if listed.is_err() {
                return;
            }
        }));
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
        let event = match refreshed {
            Ok(Refreshed::Data(data)) => {
                // A list that came in meanwhile isn't in there.
                if !Arc::ptr_eq(&data.listed_pages, &self.data.listed_pages) {
                    self.listed_revision = None;
                }
                let rewatch = !Arc::ptr_eq(&data.ignores, &self.data.ignores);
                self.data = *data;
                if rewatch {
                    let changes = self.changes.clone();
                    let started = start_watching(&self.watch, &self.site, &self.data, changes);
                    if let Err(error) = started {
                        log::error!("could not watch the site: {error}");
                    }
                }
                self.list_changed_pages(cx);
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
        };
        cx.emit(event);
        cx.notify();
    }
}

/// Formats what's saved in the site from now on, and says so if that can't work.
fn prepare_formatter(root: String, cx: &mut Context<SiteSession>) {
    let ready = run(cx, move |backend| {
        format::use_in(&backend, &root);
        format::check(&backend, &root)
    });
    cx.spawn(async move |this, cx| {
        if let Err(trouble) = ready.await {
            let event = SiteEvent::Formatter(trouble);
            this.update(cx, |_, cx| cx.emit(event)).ok();
        }
    })
    .detach();
}

fn start_watching(
    watch: &WatchSession,
    site: &Site,
    data: &SiteData,
    changes: async_channel::Sender<Vec<String>>,
) -> Result<(), String> {
    let extra_paths = (site.repo_root != site.root).then(|| {
        workspace_files()
            .iter()
            .map(|name| site.repo_root.join(name).to_text())
            .collect()
    });
    watch.watch_root(
        site.root_str(),
        data.ignores.to_vec(),
        extra_paths,
        Some(site.repo_root_str()),
        move |changed| {
            changes.try_send(changed.paths).ok();
        },
    )
}

#[cfg(test)]
mod tests {
    use super::{DisplayGroupNode, Refreshed, Site, SiteData};
    use posto_backend::paths::PathExt as _;
    use posto_core::project::data_document::{parse_data_document, DocumentFormat};
    use posto_core::project::entry_identity::find_entry;
    use posto_core::FileEntry;
    use std::collections::BTreeSet;

    fn files(nodes: &[DisplayGroupNode]) -> Vec<FileEntry> {
        let files = |node: &DisplayGroupNode| {
            let own = node.display.group.files.iter().cloned();
            own.chain(files(&node.children)).collect::<Vec<_>>()
        };
        nodes.iter().flat_map(files).collect()
    }

    /// What's shown is worked out once for each state of the files, and has to
    /// notice a change that it doesn't show itself.
    #[test]
    fn the_sidebar_knows_entries_as_they_are_in_the_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let write = |path: &str, text: &str| {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
            std::fs::write(path, text).expect("file");
        };
        write("_config.yml", "title: Site\n");
        write("index.md", "---\n---\n");
        let nav = "- label: Home\n  tags: [a]\n- label: About\n  tags: [b]\n";
        write("_data/nav.yml", nav);
        let root = dir.path().to_path_buf();
        let site = Site {
            repo_root: root.clone(),
            root,
        };
        let data = SiteData::load(&site).expect("loaded");
        let known = |data: &SiteData, text: &str| -> Vec<bool> {
            let parsed = parse_data_document(text, DocumentFormat::Yaml);
            let entries = files(&data.tree)
                .into_iter()
                .filter_map(|file| file.data_entry);
            let entries = entries.filter(|entry| entry.collection == "nav");
            entries
                .map(|entry| find_entry(&parsed, &entry) == Ok(entry))
                .collect()
        };
        assert_eq!(known(&data, nav), [true, true]);
        // Only what's in a list, which no row or choice shows.
        let edited = nav.replace("[b]", "[b, c]");
        write("_data/nav.yml", &edited);
        assert_eq!(known(&data, &edited), [false, false]);
        let Ok(Refreshed::Data(data)) = data.refresh(&site, &BTreeSet::new()) else {
            panic!("not refreshed");
        };
        assert_eq!(known(&data, &edited), [true, true]);
    }

    /// A folder that's output from now on isn't watched, and one that no longer
    /// is has to be.
    #[test]
    fn what_is_watched_follows_the_settings() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir_all(dir.path().join(".posto")).expect("folder");
        let index = dir.path().join(".posto/index.json");
        std::fs::write(&index, "{}").expect("file");
        let root = dir.path().to_path_buf();
        let site = Site {
            repo_root: root.clone(),
            root,
        };
        let is_ignored = |data: &SiteData| data.ignores.iter().any(|rule| rule.path == "www");
        let mut data = SiteData::load(&site).expect("loaded");
        assert!(!is_ignored(&data));
        for (text, ignored) in [(r#"{"site":{"output":["www"]}}"#, true), ("{}", false)] {
            std::fs::write(&index, text).expect("file");
            let changed = BTreeSet::from([index.to_text()]);
            let Ok(Refreshed::Data(next)) = data.refresh(&site, &changed) else {
                panic!("not refreshed");
            };
            data = *next;
            assert_eq!(is_ignored(&data), ignored, "{text}");
        }
    }
}
