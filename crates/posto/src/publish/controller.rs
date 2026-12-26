//! A window's git work: local changes, upstream checks, pulling, publishing,
//! branches and deployment status (`useGitSync.ts`, `useBranches.ts`,
//! `useDeployment.ts`, and their wiring in `App.tsx`).
//!
//! The state lives in `posto-engine`; this runs its blocking functions off
//! the UI thread and hands back the results, in the order the hooks do.

use super::flow::drive_publish;
use super::sources::{sources, Sources};
use crate::backend::run;
use crate::file_session::FileSession;
use crate::github::{self, GitHub};
use crate::site::{SiteEvent, SiteSession};
use crate::ui::{notify_error, notify_warning};
use gpui_kit::component::dialog::DialogId;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{prelude::*, *};
use posto_backend::git::ChangedFile;
use posto_backend::paths::PathExt as _;
use posto_core::{FileGroup, SiteConfig};
use posto_engine::current_file::{FileChanges, FileEvent, RequestId};
use posto_engine::media::media_io::MediaCredential;
use posto_engine::publish::branches::{self, BranchPick, Branches, SwitchResult};
use posto_engine::publish::deployment::{
    Deployment, RunsRequest, EXPECT_DELAYS, POLL_INTERVAL, TICK_INTERVAL,
};
use posto_engine::publish::git_sync::{
    self, GitSync, PublishRun, Severity, StatusMessage, FETCHING_STATUS, FETCH_INTERVAL,
};
use posto_engine::site_url::{configured_site_url, resolve_site_url, site_host};
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// The desktop app reports publish failures itself and shows progress in the
/// Publish dialog (`onPublishError` in `App.tsx`).
const QUIET: bool = true;

pub enum GitEvent {
    /// A branch switch rewrote the working tree: restart the dev server on
    /// the new code.
    RestartPreview,
    /// A pull, a switch, or publishing images rewrote content. Image
    /// libraries read from disk should be read again.
    WorkingTreeChanged,
}

pub struct SiteGit {
    sources: Sources,
    github: Entity<GitHub>,
    session: Entity<FileSession>,
    site: Option<Entity<SiteSession>>,
    repo_root: Option<String>,
    pub sync: GitSync,
    pub branches: Branches,
    pub deployment: Deployment,
    /// The project's own address, which the drawer prefers to GitHub Pages'.
    pub site_url: Option<String>,
    /// Where the framework config says the site is.
    pub site_host: Option<String>,
    site_url_revision: Option<usize>,
    /// Flushes being waited on, and who's waiting.
    flushes: Vec<(RequestId, async_channel::Sender<()>)>,
    /// Answers the password form of a running publish.
    credential_answer: Option<async_channel::Sender<Option<MediaCredential>>>,
    /// Reading local changes, and whether to read again after.
    reading_changes: Option<Task<()>>,
    read_again: bool,
    upstream_poll: Option<Task<()>>,
    runs_poll: Option<(RunsRequest, Task<()>)>,
    ticking: Option<Task<()>>,
    expecting: Vec<Task<()>>,
    site_events: Option<Subscription>,
    /// The Publish dialog, while it's open.
    pub(super) publish_dialog: Option<DialogId>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<GitEvent> for SiteGit {}

/// Milliseconds since the epoch, as `Date.now()` gives them.
fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_millis() as f64)
}

/// Shows a status bar message as a notification, colored as the old app
/// colored them. Errors stay until dismissed.
pub fn notify_status(status: StatusMessage, window: &mut Window, cx: &mut App) {
    match status.severity {
        Severity::Error => notify_error(status.text, window, cx),
        Severity::Success => window.push_notification(Notification::success(status.text), cx),
        Severity::Warning => notify_warning(status.text, window, cx),
        Severity::Progress => window.push_notification(Notification::info(status.text), cx),
    }
}

impl SiteGit {
    pub fn new(session: Entity<FileSession>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let github = github::session(cx);
        let subscriptions = vec![
            cx.observe(&github, |this: &mut Self, _, cx| this.follow_sign_in(cx)),
            cx.subscribe(&session, |this, _, event: &FileEvent, _| {
                if let FileEvent::Flushed { request } = event {
                    this.flushes.retain(|(waiting, done)| {
                        if waiting == request {
                            done.try_send(()).ok();
                        }
                        waiting != request
                    });
                }
            }),
            // Coming back to the window is a good moment to look again.
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.check_upstream(cx);
                }
            }),
        ];
        let mut this = Self {
            sources: sources(cx),
            github,
            session,
            site: None,
            repo_root: None,
            sync: GitSync::default(),
            branches: Branches::default(),
            deployment: Deployment::default(),
            site_url: None,
            site_host: None,
            site_url_revision: None,
            flushes: Vec::new(),
            credential_answer: None,
            reading_changes: None,
            read_again: false,
            upstream_poll: None,
            runs_poll: None,
            ticking: None,
            expecting: Vec::new(),
            site_events: None,
            publish_dialog: None,
            _subscriptions: subscriptions,
        };
        this.follow_sign_in(cx);
        this
    }

    pub fn root(&self) -> Option<String> {
        self.sync.root().map(str::to_string)
    }

    /// The folder the Publish dialog shows changes for, inside a repository
    /// with several projects.
    pub fn scope_label(&self) -> Option<String> {
        let (repo_root, root) = (self.repo_root.as_deref()?, self.sync.root()?);
        root.strip_prefix(repo_root)
            .and_then(|inside| inside.strip_prefix('/'))
            .filter(|inside| !inside.is_empty())
            .map(str::to_string)
    }

    fn config(&self, cx: &App) -> Option<Arc<SiteConfig>> {
        self.site
            .as_ref()
            .map(|site| site.read(cx).data.schemas.config.clone())
    }

    fn groups(&self, cx: &App) -> Arc<Vec<FileGroup>> {
        self.site
            .as_ref()
            .map(|site| site.read(cx).data.groups.clone())
            .unwrap_or_default()
    }

    /// Follows the window to another site, or to none.
    pub fn open_site(
        &mut self,
        site: Option<Entity<SiteSession>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.site_events = site
            .as_ref()
            .map(|site| cx.subscribe_in(site, window, Self::on_site_event));
        self.site = site;
        let (root, repo_root) = match &self.site {
            Some(site) => {
                let site = site.read(cx);
                (Some(site.root()), Some(site.site.repo_root.to_text()))
            }
            None => (None, None),
        };
        self.repo_root = repo_root.clone();
        let config = self.config(cx);
        self.sync = GitSync::default();
        self.sync.set_root(root.as_deref(), config.as_deref());
        self.branches.set_root(root.as_deref());
        self.credential_answer = None;
        self.reading_changes = None;
        self.site_url = None;
        self.site_host = None;
        self.site_url_revision = None;
        self.upstream_poll = None;
        self.set_deployment_site(cx);
        cx.notify();
        let Some(root) = root else { return };

        self.recover(root.clone(), window, cx);
        self.refresh_local_changes(cx);
        self.load_branch(root.clone(), cx);
        self.resolve_site_url(cx);
        // Someone may publish from elsewhere; this offers Fetch Changes soon after.
        self.upstream_poll = Some(cx.spawn(async move |this, cx| loop {
            let checked = this.update(cx, |this, cx| this.check_upstream(cx));
            if checked.is_err() {
                return;
            }
            cx.background_executor().timer(FETCH_INTERVAL).await;
        }));
    }

    fn on_site_event(
        &mut self,
        _: &Entity<SiteSession>,
        event: &SiteEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let SiteEvent::Refreshed = event {
            let config = self.config(cx);
            self.sync.set_sources(config.as_deref());
            self.refresh_local_changes(cx);
            self.resolve_site_url(cx);
        }
    }

    /// Resolves a publish that stopped partway, such as when the app quit
    /// while uploading.
    fn recover(&mut self, root: String, window: &mut Window, cx: &mut Context<Self>) {
        let notice = run(cx, {
            let root = root.clone();
            move |_| git_sync::recover_interrupted_publish(&root)
        });
        cx.spawn_in(window, async move |this, cx| {
            let Some(notice) = notice.await else { return };
            let reload = this.update_in(cx, |this, window, cx| {
                if this.sync.root() != Some(root.as_str()) {
                    return None;
                }
                notify_status(notice.status, window, cx);
                notice.reload.then(|| this.reload_content(cx))
            });
            if let Ok(Some(reload)) = reload {
                reload.await;
                this.update(cx, |this, cx| this.refresh_local_changes(cx))
                    .ok();
            }
        })
        .detach();
    }

    fn check_upstream(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root() else { return };
        let behind = run(cx, {
            let root = root.clone();
            move |_| git_sync::check_upstream(&root)
        });
        cx.spawn(async move |this, cx| {
            let behind = behind.await;
            this.update(cx, |this, cx| {
                this.sync.upstream_checked(&root, behind);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Reads git's view of the working tree again. Calls while one read runs
    /// are gathered into one that follows it.
    pub fn refresh_local_changes(&mut self, cx: &mut Context<Self>) {
        if self.reading_changes.is_some() {
            self.read_again = true;
            return;
        }
        let Some(root) = self.root() else { return };
        let config = self.config(cx);
        let local = run(cx, {
            let root = root.clone();
            move |_| git_sync::local_changes(&root, config.as_deref())
        });
        self.reading_changes = Some(cx.spawn(async move |this, cx| {
            let local = local.await;
            this.update(cx, |this, cx| {
                this.reading_changes = None;
                this.sync.local_changes_loaded(&root, local);
                if std::mem::take(&mut this.read_again) {
                    this.refresh_local_changes(cx);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn resolve_site_url(&mut self, cx: &mut Context<Self>) {
        let Some(site) = &self.site else { return };
        let site = site.read(cx);
        let revision = site.data.site_url_revision;
        if self.site_url_revision == Some(revision) {
            return;
        }
        self.site_url_revision = Some(revision);
        let (root, project) = (site.root(), site.data.project.clone());
        let read = run(cx, {
            let root = root.clone();
            move |_| {
                let io = &posto_backend::NativeIo;
                let configured = configured_site_url(&root, &project, io);
                let url = resolve_site_url(&root, &project, io).ok().flatten();
                (url, configured.as_deref().and_then(site_host))
            }
        });
        cx.spawn(async move |this, cx| {
            let (url, host) = read.await;
            this.update(cx, |this, cx| {
                if this.sync.root() == Some(root.as_str()) {
                    this.site_url = url;
                    this.site_host = host;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Saves pending edits, then lets the caller go on.
    fn flush(&mut self, cx: &mut Context<Self>) -> impl std::future::Future<Output = ()> {
        let (done, flushed) = async_channel::bounded(1);
        let request = self.session.update(cx, |session, cx| {
            session.update_file(cx, |file| file.flush_pending_save())
        });
        // Details typed into a library image wait to be saved too.
        if let Some(site) = &self.site {
            let media = site.read(cx).media.clone();
            media.update(cx, |media, cx| media.save_entries(cx));
        }
        self.flushes.push((request, done));
        async move {
            flushed.recv().await.ok();
        }
    }

    /// Runs git work that rewrites the site's files. What's typed meanwhile is
    /// saved after it: git puts unpublished edits aside for a moment, and a save
    /// just then would be merged with files that don't have them.
    fn change_files<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> T + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Option<T>> {
        let media = self.site.as_ref().map(|site| site.read(cx).media.clone());
        if let Some(media) = &media {
            media.update(cx, |media, cx| media.hold(cx));
        }
        let work = self
            .session
            .update(cx, |session, cx| session.change_files(cx, move |_| work()));
        cx.spawn(async move |_, cx| {
            let result = work.await;
            if let Some(media) = media {
                media.update(cx, |media, cx| media.release(cx));
            }
            result
        })
    }

    /// Reads the site and the open file again after the working tree changed
    /// underneath them (`afterPull` in `useGitSync.ts`).
    fn reload_content(&mut self, cx: &mut Context<Self>) -> Task<()> {
        cx.emit(GitEvent::WorkingTreeChanged);
        let refreshed = self
            .site
            .as_ref()
            .map(|site| site.update(cx, |site, cx| site.refresh_after_pull(cx)));
        let session = self.session.clone();
        cx.spawn(async move |this, cx| {
            if let Some(refreshed) = refreshed {
                refreshed.await;
            }
            session.update(cx, |session, cx| {
                session.update_file(cx, |file| file.reload_from_disk())
            });
            this.update(cx, |this, cx| this.refresh_local_changes(cx))
                .ok();
        })
    }

    // Publishing.

    /// Saves open edits so git sees them, then opens the dialog.
    pub fn open_publish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root() else { return };
        let flushed = self.flush(cx);
        cx.spawn_in(window, async move |this, cx| {
            flushed.await;
            this.update_in(cx, |this, window, cx| {
                this.show_publish_dialog(window, cx);
                this.load_changes(root, cx);
                // Builds aren't watched, so what's left out may have changed.
                this.refresh_local_changes(cx);
            })
            .ok();
        })
        .detach();
    }

    fn load_changes(&mut self, root: String, cx: &mut Context<Self>) {
        if self.sync.begin_load_changes(&root) {
            let changed = run(cx, {
                let root = root.clone();
                move |_| posto_backend::git::working_changes(root)
            });
            cx.spawn({
                let root = root.clone();
                async move |this, cx| {
                    let changed = changed.await;
                    this.update(cx, |this, cx| {
                        this.sync.changes_loaded(&root, changed);
                        cx.notify();
                    })
                    .ok();
                }
            })
            .detach();
        }
        self.preview_media_plan(root, cx);
        cx.notify();
    }

    fn preview_media_plan(&mut self, root: String, cx: &mut Context<Self>) {
        let (config, groups, media) =
            (self.config(cx), self.groups(cx), self.sources.media.clone());
        if git_sync::media_config(config.as_deref()).is_some() {
            self.sync.media.planning = true;
        }
        let preview = run(cx, {
            let root = root.clone();
            move |_| git_sync::preview_media_plan(&root, config.as_deref(), &groups, &*media)
        });
        cx.spawn(async move |this, cx| {
            let preview = preview.await;
            this.update(cx, |this, cx| {
                this.sync.media_preview_loaded(&root, preview);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Reverts one change (`revertChange` in `App.tsx`). Reverting the open
    /// file drops its pending save, which would bring the edit back, and
    /// shows what's on disk afterwards.
    pub fn revert(&mut self, file: ChangedFile, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(root), Some(repo_root)) = (self.root(), self.repo_root.clone()) else {
            return;
        };
        let open = self.session.read(cx).file().file_path().map(str::to_string);
        let reverting_open = open
            .as_deref()
            .is_some_and(|open| open.ends_with(&format!("/{}", file.path)));
        if reverting_open {
            self.session.update(cx, |session, cx| {
                session.update_file(cx, |file| file.clear_pending_save())
            });
        }
        let deleted = file.status == "??";
        // Between saves, so a save can't land halfway through.
        let reverted = self.session.update(cx, |session, cx| {
            session.run_exclusive(cx, {
                let (root, file, open) = (root.clone(), file.clone(), open.clone());
                move |_| {
                    let result = git_sync::revert_change(&root, &file);
                    let content = match (&result, &open) {
                        (Ok(()), Some(open)) if reverting_open && !deleted => {
                            Some(posto_backend::fs::read_text_file(open.clone()))
                        }
                        _ => None,
                    };
                    let mut changes = FileChanges::default();
                    if result.is_ok() && deleted {
                        changes.removed.extend(open.filter(|_| reverting_open));
                    }
                    ((result, content), changes)
                }
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let Some((result, content)) = reverted.await else {
                return;
            };
            this.update(cx, |this, cx| {
                if !this.sync.change_reverted(&root, &file, result) {
                    cx.notify();
                    return;
                }
                if let Some(site) = &this.site {
                    let path = Path::new(&repo_root).join(&file.path);
                    let path = path.to_text();
                    site.update(cx, |site, cx| site.refresh([path], cx));
                }
                this.preview_media_plan(root.clone(), cx);
                if reverting_open {
                    this.session.update(cx, |session, cx| {
                        session.update_file(cx, |open| match content {
                            Some(Ok(content)) => {
                                open.set_content_from_disk(content);
                            }
                            // Gone missing: nothing left to show.
                            Some(Err(_)) => open.close_file(),
                            None => {}
                        })
                    });
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Adds what the publish leaves out to `.gitignore`, which is then a
    /// change of its own to publish.
    pub fn ignore_left_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root() else { return };
        let ignored = run(cx, move |_| posto_backend::git::ignore_left_out(root));
        cx.spawn_in(window, async move |this, cx| {
            let ignored = ignored.await;
            this.update_in(cx, |this, window, cx| {
                if let Err(error) = ignored {
                    notify_error(error, window, cx);
                }
                this.refresh_local_changes(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Publishes with `message`: saves open edits, runs the publish off the
    /// UI thread, asks for storage passwords as needed, then reloads what it
    /// changed and reads local changes again.
    pub fn publish(&mut self, message: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.sync.begin_publish() else {
            return;
        };
        cx.notify();
        let flushed = self.flush(cx);
        let since_run_id = self.deployment.latest_run_id();
        let config = self.config(cx);
        let groups = self.groups(cx);
        let media = self.sources.media.clone();

        // Stages arrive from whichever thread reaches them.
        let (stages, staged) = async_channel::unbounded();
        let sink: git_sync::StageSink = Arc::new(move |stage| {
            stages.try_send(stage).ok();
        });
        cx.spawn(async move |this, cx| {
            while let Ok(stage) = staged.recv().await {
                let shown = this.update(cx, |this, cx| {
                    if this.sync.publishing {
                        this.sync.publish_stage(stage);
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
            }
        })
        .detach();

        cx.spawn_in(window, async move |this, cx| {
            flushed.await;
            if !QUIET {
                cx.update(|window, cx| {
                    let status = StatusMessage {
                        text: git_sync::PUBLISHING_STATUS.to_string(),
                        severity: Severity::Progress,
                    };
                    notify_status(status, window, cx)
                })
                .ok();
            }
            let run = PublishRun::new(
                &root,
                &message,
                config.as_deref().cloned(),
                groups.to_vec(),
                sink,
            );
            let executor = cx.background_executor().clone();
            let outcome = drive_publish(
                run,
                media,
                |work| executor.spawn(async move { work() }),
                |request| {
                    let (answer, answered) = async_channel::bounded(1);
                    this.update(cx, |this, cx| {
                        this.sync.credential_requested(request);
                        this.credential_answer = Some(answer);
                        cx.notify();
                    })
                    .ok();
                    // A dropped answer, such as from a closed window, cancels.
                    async move { answered.recv().await.ok().flatten() }
                },
            )
            .await;

            if outcome.reload_content {
                if let Ok(reloaded) = this.update(cx, |this, cx| this.reload_content(cx)) {
                    reloaded.await;
                }
            }
            let local = cx
                .background_executor()
                .spawn({
                    let root = root.clone();
                    async move { git_sync::local_changes(&root, config.as_deref()) }
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.credential_answer = None;
                this.sync.local_changes_loaded(&root, local);
                this.sync.publish_finished(&outcome);
                if let Some(status) = outcome.status(QUIET) {
                    notify_status(status, window, cx);
                }
                if let (true, Some(error)) = (QUIET, &outcome.error) {
                    notify_error(error.clone(), window, cx);
                }
                if outcome.published {
                    this.close_publish_dialog(window, cx);
                    this.expect_new_run(since_run_id, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Answers the password form; `None` cancels the publish.
    pub fn submit_credential(
        &mut self,
        credential: Option<MediaCredential>,
        cx: &mut Context<Self>,
    ) {
        self.sync.credential_submitted();
        if let Some(answer) = self.credential_answer.take() {
            answer.try_send(credential).ok();
        }
        cx.notify();
    }

    // Pulling.

    /// Pulls upstream ("server wins"). Open edits are saved first so the
    /// pull carries them.
    pub fn fetch_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sync.root().is_none() {
            return;
        }
        let flushed = self.flush(cx);
        cx.spawn_in(window, async move |this, cx| {
            flushed.await;
            let Ok(Some(root)) = this.update_in(cx, |this, window, cx| {
                let root = this.sync.begin_fetch()?;
                cx.notify();
                let status = StatusMessage {
                    text: FETCHING_STATUS.to_string(),
                    severity: Severity::Progress,
                };
                notify_status(status, window, cx);
                Some(root)
            }) else {
                return;
            };
            let downloaded = cx.background_executor().spawn({
                let root = root.clone();
                async move { git_sync::download_changes(&root) }
            });
            let status = match downloaded.await {
                Err(failed) => failed,
                Ok(()) => {
                    let applied = this.update(cx, |this, cx| {
                        let root = root.clone();
                        this.change_files(move || git_sync::apply_changes(&root), cx)
                    });
                    let Ok(applied) = applied else { return };
                    let Some(status) = applied.await else { return };
                    status
                }
            };
            cx.update(|window, cx| notify_status(status.clone(), window, cx))
                .ok();
            // Whatever the result, the pull may have changed files.
            if let Ok(reloaded) = this.update(cx, |this, cx| this.reload_content(cx)) {
                reloaded.await;
            }
            this.update(cx, |this, cx| {
                this.sync.fetch_finished(&root, &status);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // Branches.

    fn load_branch(&mut self, root: String, cx: &mut Context<Self>) {
        let branch = run(cx, {
            let root = root.clone();
            move |_| branches::current_branch(&root)
        });
        cx.spawn(async move |this, cx| {
            let branch = branch.await;
            this.update(cx, |this, cx| {
                this.branches.branch_loaded(&root, branch);
                this.set_deployment_site(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Lists branches for the chooser: local ones at once, then again after
    /// a fetch for the remote side.
    pub fn load_branches(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root() else { return };
        let listed = run(cx, {
            let root = root.clone();
            move |_| branches::list_branches(&root)
        });
        cx.spawn(async move |this, cx| {
            let listed = listed.await;
            let refreshed = this.update(cx, |this, cx| {
                this.branches.branches_loaded(listed);
                cx.notify();
                run(cx, {
                    let root = root.clone();
                    move |_| branches::refreshed_branches(&root)
                })
            });
            let Ok(refreshed) = refreshed else { return };
            let refreshed = refreshed.await;
            this.update(cx, |this, cx| {
                this.branches.branches_refreshed(&root, refreshed);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Switches to (or creates) the picked branch, after saving open edits
    /// so the safe checkout can protect them.
    pub fn select_branch(&mut self, pick: BranchPick, window: &mut Window, cx: &mut Context<Self>) {
        let flushed = self.flush(cx);
        cx.spawn_in(window, async move |this, cx| {
            flushed.await;
            this.update_in(cx, |this, window, cx| {
                this.switch(pick.name, pick.create, false, window, cx)
            })
            .ok();
        })
        .detach();
    }

    /// Retries the refused switch, discarding the edits in its way.
    pub fn force_switch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(name) = self.branches.take_conflict_for_force() {
            self.switch(name, false, true, window, cx);
        }
    }

    pub fn clear_conflict(&mut self, cx: &mut Context<Self>) {
        self.branches.clear_conflict();
        cx.notify();
    }

    fn switch(
        &mut self,
        name: String,
        create: bool,
        force: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.branches.begin_switch() else {
            return;
        };
        cx.notify();
        let (switch_root, switch_name) = (root.clone(), name.clone());
        let outcome = self.change_files(
            move || branches::checkout(&switch_root, &switch_name, create, force),
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let Some(outcome) = outcome.await else { return };
            let refreshed = this.update_in(cx, |this, window, cx| {
                let result = this.branches.switch_finished(&root, &name, outcome);
                cx.notify();
                match result {
                    SwitchResult::Switched => Some(this.refresh_after_switch(cx)),
                    SwitchResult::Conflict => {
                        this.show_branch_conflict(window, cx);
                        None
                    }
                    SwitchResult::Failed(message) => {
                        notify_error(message, window, cx);
                        None
                    }
                }
            });
            if let Ok(Some(refreshed)) = refreshed {
                refreshed.await;
            }
        })
        .detach();
    }

    /// The checkout rewrote the working tree: reload as after a pull, bring
    /// the git indicators in line with the branch, and restart the preview
    /// on the new code.
    fn refresh_after_switch(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let reloaded = self.reload_content(cx);
        self.check_upstream(cx);
        self.set_deployment_site(cx);
        cx.emit(GitEvent::RestartPreview);
        reloaded
    }

    // Deployment.

    /// Follows the GitHub session, which every window shares.
    fn follow_sign_in(&mut self, cx: &mut Context<Self>) {
        let signed_in = self.github.read(cx).signed_in();
        if signed_in != self.deployment.signed_in() {
            self.deployment.set_signed_in(signed_in);
            self.resolve_slug(cx);
            cx.notify();
        }
    }

    fn set_deployment_site(&mut self, cx: &mut Context<Self>) {
        let branch = self.branches.branch.clone();
        self.deployment
            .set_site(self.repo_root.as_deref(), branch.as_deref());
        if self.deployment.slug.is_some() {
            self.poll_runs(cx);
        } else {
            self.resolve_slug(cx);
        }
    }

    /// Finds the GitHub repository behind the site, then its Pages address
    /// and runs.
    fn resolve_slug(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.deployment.slug_wanted() else {
            self.poll_runs(cx);
            return;
        };
        let github = self.sources.github.clone();
        let slug = cx.background_executor().spawn({
            let (github, root) = (github.clone(), root.clone());
            async move { github.github_remote(&root) }
        });
        cx.spawn(async move |this, cx| {
            let slug = slug.await;
            let Ok(Some(slug)) = this.update(cx, |this, cx| {
                let found = this.deployment.slug_loaded(&root, slug);
                this.poll_runs(cx);
                cx.notify();
                found
            }) else {
                return;
            };
            let url = cx
                .background_executor()
                .spawn({
                    let slug = slug.clone();
                    async move { github.pages_url(&slug) }
                })
                .await;
            this.update(cx, |this, cx| {
                this.deployment.pages_url_loaded(&slug, url);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Fetches runs now and every [`POLL_INTERVAL`], for whichever
    /// repository and branch are shown.
    fn poll_runs(&mut self, cx: &mut Context<Self>) {
        let request = self.deployment.runs_request();
        if self.runs_poll.as_ref().map(|(polled, _)| polled) == request.as_ref() {
            return;
        }
        self.runs_poll = request.map(|request| {
            let polled = request.clone();
            let task = cx.spawn(async move |this, cx| loop {
                let fetched = this.update(cx, |this, cx| this.fetch_runs(request.clone(), cx));
                let Ok(fetched) = fetched else { return };
                fetched.await;
                cx.background_executor().timer(POLL_INTERVAL).await;
            });
            (polled, task)
        });
        if self.runs_poll.is_none() {
            self.ticking = None;
        }
    }

    fn fetch_runs(&mut self, request: RunsRequest, cx: &mut Context<Self>) -> Task<()> {
        let github = self.sources.github.clone();
        let runs = cx.background_executor().spawn({
            let request = request.clone();
            async move { github.workflow_runs(&request) }
        });
        cx.spawn(async move |this, cx| {
            let runs = runs.await;
            this.update(cx, |this, cx| {
                this.deployment.runs_loaded(&request, runs, now_ms());
                this.follow_running(cx);
                cx.notify();
            })
            .ok();
        })
    }

    /// Moves an in-progress ring along between fetches.
    fn follow_running(&mut self, cx: &mut Context<Self>) {
        if !self.deployment.running() {
            self.ticking = None;
            return;
        }
        if self.ticking.is_some() {
            return;
        }
        self.ticking = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TICK_INTERVAL).await;
            let ticked = this.update(cx, |this, cx| {
                this.deployment.tick(now_ms());
                cx.notify();
            });
            if ticked.is_err() {
                return;
            }
        }));
    }

    /// Looks for the run a publish starts a few times, until it shows up.
    fn expect_new_run(&mut self, since_run_id: Option<u64>, cx: &mut Context<Self>) {
        let token = self.deployment.expect_new_run(since_run_id);
        self.expecting = EXPECT_DELAYS
            .iter()
            .map(|delay| {
                let delay = *delay;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(delay).await;
                    let fetched = this.update(cx, |this, cx| {
                        let request = this.deployment.runs_request();
                        match (this.deployment.expecting(token), request) {
                            (true, Some(request)) => Some(this.fetch_runs(request, cx)),
                            _ => None,
                        }
                    });
                    if let Ok(Some(fetched)) = fetched {
                        fetched.await;
                    }
                })
            })
            .collect();
    }
}
