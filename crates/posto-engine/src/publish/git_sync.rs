//! Git state for the open site: local changes, upstream polling, pulling
//! ("server wins") and publishing, with CDN media (`hooks/useGitSync.ts`).
//!
//! The hook keeps state in React and runs its own timers. Here [`GitSync`]
//! holds the state the header and Publish dialog read, the free functions do
//! the blocking work, and the app runs them off the UI thread and hands their
//! results back to `GitSync`. Each result carries the root it was for, so a
//! result that arrives after the user opened another site is dropped.
//!
//! Publishing is a [`PublishRun`], which stops to ask for a storage password
//! when one is missing and carries on when the app answers.

use super::cdn_plan::{count_pending_cdn_media, plan_cdn_publish, CdnPublishPlan};
use crate::media::media_io::{
    MediaCredential, MediaIo, MediaPublishProgress, MediaPublishRequest, PublishDelete,
    PublishWrite,
};
use posto_backend::git::{ChangedFile, LeftOut, PreviewWrite, WorkingChanges};
use posto_backend::media::publish::RecoveryOutcome;
use posto_core::{CdnSource, FileGroup, SiteConfig};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

/// How often the app checks whether someone published elsewhere. It also
/// checks when its window becomes visible again.
pub const FETCH_INTERVAL: Duration = Duration::from_secs(30);

/// The status bar line while pulling.
pub const FETCHING_STATUS: &str = "Fetching changes…";
/// The status bar line while publishing, unless the dialog shows progress.
pub const PUBLISHING_STATUS: &str = "Publishing…";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    Progress,
    Success,
    Warning,
    Error,
}

/// A status bar message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusMessage {
    pub text: String,
    pub severity: Severity,
}

impl StatusMessage {
    fn new(text: impl Into<String>, severity: Severity) -> Self {
        Self {
            text: text.into(),
            severity,
        }
    }
}

/// Where a publish is, for progress shown while the dialog stays open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "stage")]
pub enum PublishStage {
    Planning,
    Credentials,
    Uploading { completed: usize, total: usize },
    Applying,
    Committing,
    Pushing,
    Finishing,
}

impl From<MediaPublishProgress> for PublishStage {
    fn from(progress: MediaPublishProgress) -> Self {
        match progress {
            MediaPublishProgress::Uploading { completed, total } => {
                Self::Uploading { completed, total }
            }
            MediaPublishProgress::Applying => Self::Applying,
            MediaPublishProgress::Committing => Self::Committing,
            MediaPublishProgress::Pushing => Self::Pushing,
            MediaPublishProgress::Finishing => Self::Finishing,
        }
    }
}

/// Hears each stage of a publish, from whichever thread reaches it.
pub type StageSink = Arc<dyn Fn(PublishStage) + Send + Sync>;

/// A CDN source that needs a password before its images can upload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CredentialRequest {
    pub source: CdnSource,
    /// Why the previous attempt was refused, if there was one.
    pub error: Option<String>,
}

/// The config when it has CDN sources; media planning is skipped otherwise.
pub fn media_config(config: Option<&SiteConfig>) -> Option<&SiteConfig> {
    config.filter(|config| {
        config
            .cdn_sources
            .as_ref()
            .is_some_and(|sources| !sources.is_empty())
    })
}

/// Fetches the remote and says whether upstream has commits this copy lacks.
/// No remote, no upstream and offline all just mean nothing to fetch.
pub fn check_upstream(root: &str) -> bool {
    posto_backend::git::fetch_upstream(root.to_string()).unwrap_or(false)
}

/// What to tell the user about a publish or an update that stopped partway,
/// such as when the app quit while uploading. When `reload` is set the working tree
/// changed: reload open content and image libraries, then refresh local
/// changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryNotice {
    pub status: StatusMessage,
    pub reload: bool,
}

/// Resolves a publish that stopped partway, and puts back changes that an
/// update had set aside when it did. `None` when there was neither, or when
/// recovery itself couldn't run.
pub fn recover_interrupted_publish(root: &str) -> Option<RecoveryNotice> {
    match posto_backend::media::media_publish_recover(root.to_string()).ok()? {
        RecoveryOutcome::Clean => None,
        RecoveryOutcome::Blocked { message } => Some(RecoveryNotice {
            status: StatusMessage::new(message, Severity::Error),
            reload: false,
        }),
        RecoveryOutcome::Restored { message } => Some(RecoveryNotice {
            status: StatusMessage::new(message, Severity::Success),
            reload: true,
        }),
        RecoveryOutcome::RolledBack => Some(RecoveryNotice {
            status: StatusMessage::new(
                "Your last publish didn't finish, so Posto undid it. Your changes are ready to publish again.",
                Severity::Error,
            ),
            reload: true,
        }),
        RecoveryOutcome::Finalized => Some(RecoveryNotice {
            status: StatusMessage::new("Your last publish finished.", Severity::Success),
            reload: true,
        }),
    }
}

/// Git's view of the working tree, and the images waiting for a CDN.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalChanges {
    /// `None` when git can't say, such as outside a repository.
    pub changed: Option<Vec<ChangedFile>>,
    /// What isn't published because the site's tools wrote it.
    pub left_out: Vec<LeftOut>,
    /// Only counted when the tree is clean: any change already enables
    /// Publish.
    pub pending_media_count: usize,
}

/// Reads local changes, and pending CDN media when there are none.
pub fn local_changes(root: &str, config: Option<&SiteConfig>) -> LocalChanges {
    let Ok(changes) = posto_backend::git::working_changes(root.to_string()) else {
        return LocalChanges {
            changed: None,
            left_out: Vec::new(),
            pending_media_count: 0,
        };
    };
    let WorkingChanges { changed, left_out } = changes;
    let pending_media_count = match media_config(config) {
        Some(config) if changed.is_empty() => count_pending_cdn_media(root, config).unwrap_or(0),
        _ => 0,
    };
    LocalChanges {
        changed: Some(changed),
        left_out,
        pending_media_count,
    }
}

/// Pulls upstream: [`download_changes`], then [`apply_changes`].
pub fn fetch_changes(root: &str) -> StatusMessage {
    match download_changes(root) {
        Ok(()) => apply_changes(root),
        Err(failed) => failed,
    }
}

fn fetch_failed(error: String) -> StatusMessage {
    StatusMessage::new(format!("Fetch failed: {error}"), Severity::Error)
}

/// Gets what's new upstream, without changing any files. Show
/// [`FETCHING_STATUS`] meanwhile.
pub fn download_changes(root: &str) -> Result<(), StatusMessage> {
    let fetched = posto_backend::git::fetch_upstream(root.to_string());
    fetched.map(|_| ()).map_err(fetch_failed)
}

/// Brings the site's files up to date with that. Save open edits to disk first
/// so they're carried along, keep others from being saved until it's done, and
/// reload open content afterwards whatever the result.
pub fn apply_changes(root: &str) -> StatusMessage {
    match posto_backend::git::pull_fetched(root.to_string()) {
        // Where to find one's own version is worth a second look.
        Ok(message) if message != posto_backend::git::UPDATED => {
            StatusMessage::new(message, Severity::Warning)
        }
        Ok(message) => StatusMessage::new(message, Severity::Success),
        Err(error) => fetch_failed(error),
    }
}

/// What the next publish would do with CDN media, for the dialog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaPreview {
    pub plan: Option<CdnPublishPlan>,
    /// The changed files the publish will commit, after the plan rewrites
    /// content and removes uploaded images. `None` when the plan changes no
    /// files, so the plain change list is already right.
    pub preview_changes: Option<Vec<ChangedFile>>,
    pub plan_error: Option<String>,
}

/// Plans CDN media and previews the change list it would commit.
pub fn preview_media_plan(
    root: &str,
    config: Option<&SiteConfig>,
    groups: &[FileGroup],
    media: &dyn MediaIo,
) -> MediaPreview {
    let Some(config) = media_config(config) else {
        return MediaPreview::default();
    };
    let preview = plan_cdn_publish(root, config, groups, media).and_then(|plan| {
        let preview = if plan.writes.len() + plan.removals.len() > 0 {
            Some(posto_backend::git::changed_files_preview(
                root.to_string(),
                plan.writes
                    .iter()
                    .map(|write| PreviewWrite {
                        path: write.path.clone(),
                        content: write.content.clone(),
                    })
                    .collect(),
                plan.removals.clone(),
            )?)
        } else {
            None
        };
        Ok((plan, preview))
    });
    match preview {
        Ok((plan, preview_changes)) => MediaPreview {
            plan: Some(plan),
            preview_changes,
            plan_error: None,
        },
        Err(error) => MediaPreview {
            plan: None,
            preview_changes: None,
            plan_error: Some(error),
        },
    }
}

/// Reverts one changed file to its committed state.
pub fn revert_change(root: &str, file: &ChangedFile) -> Result<(), String> {
    posto_backend::git::revert_file(
        root.to_string(),
        file.path.clone(),
        Some(file.status.clone()),
    )
}

/// How a publish ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PublishOutcome {
    /// Something was committed.
    pub published: bool,
    /// The result message, or `None` when the user cancelled before anything
    /// was uploaded or committed.
    pub message: Option<String>,
    /// "Publish failed: …", for the dialog and the status bar.
    pub error: Option<String>,
    /// Media publishing rewrote content, or restored it after a failure:
    /// reload open content and image libraries.
    pub reload_content: bool,
    /// The plan the publish followed, for the dialog.
    pub plan: Option<CdnPublishPlan>,
}

impl PublishOutcome {
    /// What the status bar shows. A quiet app shows publish progress in the
    /// dialog instead, reports failures itself from `error`, and skips the
    /// plain "Published." line.
    pub fn status(&self, quiet: bool) -> Option<StatusMessage> {
        if let Some(error) = &self.error {
            return (!quiet).then(|| StatusMessage::new(error.clone(), Severity::Error));
        }
        let message = self.message.as_ref().filter(|_| self.published)?;
        (!quiet || message != "Published.")
            .then(|| StatusMessage::new(message.clone(), Severity::Success))
    }
}

/// What a running publish needs next.
#[derive(Clone, Debug, PartialEq)]
pub enum PublishStep {
    /// Show the password form; answer with [`PublishRun::submit_credential`].
    NeedsCredential(CredentialRequest),
    Finished(PublishOutcome),
}

/// One publish, from planning to the pushed commit. Start it after saving
/// open edits, and refresh local changes once it finishes.
pub struct PublishRun {
    root: String,
    message: String,
    config: Option<SiteConfig>,
    groups: Vec<FileGroup>,
    on_stage: StageSink,
    plan: Option<CdnPublishPlan>,
    sources: Vec<CdnSource>,
    next_source: usize,
    refusal: Option<String>,
}

impl PublishRun {
    pub fn new(
        root: &str,
        message: &str,
        config: Option<SiteConfig>,
        groups: Vec<FileGroup>,
        on_stage: StageSink,
    ) -> Self {
        Self {
            root: root.to_string(),
            message: message.to_string(),
            config,
            groups,
            on_stage,
            plan: None,
            sources: Vec::new(),
            next_source: 0,
            refusal: None,
        }
    }

    /// Plans and, when every password is saved, publishes.
    pub fn start(&mut self, media: &dyn MediaIo) -> PublishStep {
        match self.plan_media(media) {
            Ok(Some(step)) => step,
            Ok(None) => self.ask_or_publish(media),
            Err(error) => self.failed(error, false),
        }
    }

    /// Answers a password request. `None` cancels the publish, which then
    /// has uploaded and committed nothing.
    pub fn submit_credential(
        &mut self,
        credential: Option<MediaCredential>,
        media: &dyn MediaIo,
    ) -> PublishStep {
        let Some(credential) = credential else {
            return PublishStep::Finished(PublishOutcome {
                plan: self.plan.clone(),
                ..PublishOutcome::default()
            });
        };
        let Some(source) = self.sources.get(self.next_source).cloned() else {
            return self.ask_or_publish(media);
        };
        (self.on_stage)(PublishStage::Planning);
        let prefix = source.prefix.clone().unwrap_or_default();
        match media.save_credential(&source, &credential, &prefix) {
            Ok(()) => {
                self.refusal = None;
                self.next_source += 1;
                self.ask_or_publish(media)
            }
            Err(error) => {
                self.refusal = Some(error);
                self.request(source)
            }
        }
    }

    /// Plans CDN media. Finishes with a plain git publish when there's none.
    fn plan_media(&mut self, media: &dyn MediaIo) -> Result<Option<PublishStep>, String> {
        let Some(config) = media_config(self.config.as_ref()).cloned() else {
            return Ok(Some(self.git_publish()));
        };
        (self.on_stage)(PublishStage::Planning);
        let plan = plan_cdn_publish(&self.root, &config, &self.groups, media)?;
        self.plan = Some(plan.clone());
        if !plan.blockers.is_empty() {
            return Err(plan.blockers.join(" "));
        }
        if plan.uploads.is_empty() && plan.deletes.is_empty() {
            return Ok(Some(self.git_publish()));
        }
        let used: HashSet<&str> = plan
            .uploads
            .iter()
            .map(|upload| upload.source_name.as_str())
            .chain(
                plan.deletes
                    .iter()
                    .map(|delete| delete.source_name.as_str()),
            )
            .collect();
        self.sources = config
            .cdn_sources
            .iter()
            .flatten()
            .filter(|source| used.contains(source.name.as_str()))
            .cloned()
            .collect();
        Ok(None)
    }

    fn request(&self, source: CdnSource) -> PublishStep {
        (self.on_stage)(PublishStage::Credentials);
        PublishStep::NeedsCredential(CredentialRequest {
            source,
            error: self.refusal.clone(),
        })
    }

    /// Asks for the next missing password, or publishes once there are none.
    fn ask_or_publish(&mut self, media: &dyn MediaIo) -> PublishStep {
        while let Some(source) = self.sources.get(self.next_source).cloned() {
            match media.credential_exists(&source) {
                Ok(true) => self.next_source += 1,
                Ok(false) => return self.request(source),
                Err(error) => return self.failed(error, false),
            }
        }
        self.media_publish(media)
    }

    fn git_publish(&self) -> PublishStep {
        match posto_backend::git::publish(self.root.clone(), Some(self.message.clone())) {
            Ok(message) => PublishStep::Finished(PublishOutcome {
                published: true,
                message: Some(message),
                plan: self.plan.clone(),
                ..PublishOutcome::default()
            }),
            Err(error) => self.failed(error, false),
        }
    }

    fn media_publish(&self, media: &dyn MediaIo) -> PublishStep {
        let Some(plan) = &self.plan else {
            return self.git_publish();
        };
        let request = MediaPublishRequest {
            root: self.root.clone(),
            message: self.message.clone(),
            sources: self.sources.clone(),
            uploads: plan.uploads.clone(),
            writes: plan
                .writes
                .iter()
                .map(|write| PublishWrite {
                    path: write.path.clone(),
                    previous: write.previous.clone(),
                    content: write.content.clone(),
                })
                .collect(),
            removals: plan.removals.clone(),
            deletes: plan
                .deletes
                .iter()
                .map(|delete| PublishDelete {
                    source_name: delete.source_name.clone(),
                    key: delete.key.clone(),
                })
                .collect(),
        };
        let on_stage = self.on_stage.clone();
        let summary = match media.publish(
            &request,
            Arc::new(move |progress| on_stage(progress.into())),
        ) {
            Ok(summary) => summary,
            // Content was restored after the failure, so it still reloads.
            Err(error) => return self.failed(error, true),
        };
        let mut parts = vec![summary.message.clone()];
        let kept = summary.kept.len();
        if kept > 0 {
            parts.push(format!(
                "{kept} {} that git ignores stayed on this device.",
                if kept == 1 { "image" } else { "images" }
            ));
        }
        let failed = summary.failed_deletes.len();
        if failed > 0 {
            parts.push(format!(
                "{failed} {} couldn't be deleted from the CDN and will be retried next time.",
                if failed == 1 { "image" } else { "images" }
            ));
        }
        PublishStep::Finished(PublishOutcome {
            published: true,
            message: Some(
                parts
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            error: None,
            reload_content: true,
            plan: self.plan.clone(),
        })
    }

    fn failed(&self, error: String, reload_content: bool) -> PublishStep {
        PublishStep::Finished(PublishOutcome {
            published: false,
            message: None,
            error: Some(format!("Publish failed: {error}")),
            reload_content,
            plan: self.plan.clone(),
        })
    }
}

/// CDN media state the Publish dialog shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaPublishState {
    pub plan: Option<CdnPublishPlan>,
    /// The site's CDN sources, for naming where images go.
    pub sources: Vec<CdnSource>,
    /// True until the plan and its preview are both ready.
    pub planning: bool,
    pub plan_error: Option<String>,
    pub preview_changes: Option<Vec<ChangedFile>>,
    pub stage: Option<PublishStage>,
    pub credential_request: Option<CredentialRequest>,
    pub publish_error: Option<String>,
}

/// The header's last button (`PreviewPane.tsx`): Fetch Changes while
/// upstream is ahead, Publish… otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderAction {
    FetchChanges { loading: bool },
    Publish { loading: bool, enabled: bool },
}

pub const FETCH_LABEL: &str = "Fetch Changes";
pub const PUBLISH_LABEL: &str = "Publish\u{2026}";

/// Git state for the open site, as the header and Publish dialog read it.
#[derive(Clone, Debug, Default)]
pub struct GitSync {
    root: Option<String>,
    /// Upstream has commits this copy lacks; the header offers Fetch Changes
    /// instead of Publish.
    pub behind_upstream: bool,
    pub pulling: bool,
    pub publishing: bool,
    /// Git reports uncommitted changes. True when git can't say, so that
    /// publishing shows the real error instead of a dead button.
    pub has_local_changes: bool,
    /// Local images waiting for a CDN, such as after a library moved to one.
    pub pending_media_count: usize,
    /// `None` while the Publish dialog loads its change list.
    pub changes: Option<Vec<ChangedFile>>,
    pub changes_error: Option<String>,
    /// What the change list doesn't hold because the site's tools wrote it.
    pub left_out: Vec<LeftOut>,
    cached: Option<(String, Vec<ChangedFile>)>,
    pub media: MediaPublishState,
}

impl GitSync {
    pub fn root(&self) -> Option<&str> {
        self.root.as_deref()
    }

    /// Opens another site (or none). Run [`recover_interrupted_publish`] and
    /// [`check_upstream`] for it next, then every [`FETCH_INTERVAL`].
    pub fn set_root(&mut self, root: Option<&str>, config: Option<&SiteConfig>) {
        self.root = root.map(str::to_string);
        self.set_sources(config);
    }

    /// Keeps the sources the dialog names in step with the site's config.
    pub fn set_sources(&mut self, config: Option<&SiteConfig>) {
        self.media.sources = media_config(config)
            .and_then(|config| config.cdn_sources.clone())
            .unwrap_or_default();
    }

    fn current(&self, root: &str) -> bool {
        self.root.as_deref() == Some(root)
    }

    /// Publish is available for local changes or images waiting for a CDN.
    pub fn can_publish(&self) -> bool {
        self.has_local_changes || self.pending_media_count > 0
    }

    pub fn header_action(&self) -> HeaderAction {
        if self.behind_upstream {
            HeaderAction::FetchChanges {
                loading: self.pulling,
            }
        } else {
            HeaderAction::Publish {
                loading: self.publishing,
                enabled: self.can_publish(),
            }
        }
    }

    pub fn upstream_checked(&mut self, root: &str, behind: bool) {
        if self.current(root) {
            self.behind_upstream = behind;
        }
    }

    pub fn local_changes_loaded(&mut self, root: &str, local: LocalChanges) {
        if !self.current(root) {
            return;
        }
        match local.changed {
            Some(changed) => {
                self.has_local_changes = !changed.is_empty();
                if self.changes.is_some() {
                    self.changes = Some(changed.clone());
                }
                self.cached = Some((root.to_string(), changed));
                self.left_out = local.left_out;
                self.pending_media_count = local.pending_media_count;
            }
            None => self.has_local_changes = true,
        }
    }

    /// Before a pull. Returns the root to pull, or `None` with no site open.
    pub fn begin_fetch(&mut self) -> Option<String> {
        let root = self.root.clone()?;
        self.pulling = true;
        Some(root)
    }

    pub fn fetch_finished(&mut self, root: &str, status: &StatusMessage) {
        if status.severity == Severity::Success && self.current(root) {
            self.behind_upstream = false;
        }
        self.pulling = false;
    }

    /// Opens the Publish dialog's list. Returns true when the change list
    /// must be read with `working_changes`; preview the media plan either way.
    pub fn begin_load_changes(&mut self, root: &str) -> bool {
        self.changes_error = None;
        self.media.publish_error = None;
        self.media.plan_error = None;
        // Planning reads every image waiting for a CDN, so the dialog says so.
        self.media.planning = !self.media.sources.is_empty();
        match &self.cached {
            Some((cached_root, files)) if cached_root == root => {
                self.changes = Some(files.clone());
                false
            }
            _ => {
                self.changes = None;
                true
            }
        }
    }

    pub fn changes_loaded(&mut self, root: &str, changes: Result<WorkingChanges, String>) {
        match changes {
            Ok(WorkingChanges { changed, left_out }) => {
                self.left_out = left_out;
                self.has_local_changes = !changed.is_empty();
                self.changes = Some(changed.clone());
                self.cached = Some((root.to_string(), changed));
            }
            Err(error) => self.changes_error = Some(error),
        }
    }

    pub fn media_preview_loaded(&mut self, root: &str, preview: MediaPreview) {
        self.media.planning = false;
        if !self.current(root) {
            return;
        }
        self.media.plan = preview.plan;
        self.media.preview_changes = preview.preview_changes;
        self.media.plan_error = preview.plan_error;
    }

    /// After [`revert_change`]. On success the file leaves the list; preview
    /// the media plan again then. Returns whether the revert worked.
    pub fn change_reverted(
        &mut self,
        root: &str,
        file: &ChangedFile,
        result: Result<(), String>,
    ) -> bool {
        if let Err(error) = result {
            self.changes_error = Some(error);
            return false;
        }
        let current = match &self.cached {
            Some((cached_root, files)) if cached_root == root => files.clone(),
            _ => self.changes.clone().unwrap_or_default(),
        };
        let next: Vec<ChangedFile> = current
            .into_iter()
            .filter(|candidate| candidate.path != file.path)
            .collect();
        self.has_local_changes = !next.is_empty();
        self.changes = Some(next.clone());
        self.cached = Some((root.to_string(), next));
        true
    }

    /// Locks publishing. Returns the root to publish, or `None` when a
    /// publish is already running or no site is open. Save open edits next,
    /// then start a [`PublishRun`].
    pub fn begin_publish(&mut self) -> Option<String> {
        if self.publishing {
            return None;
        }
        let root = self.root.clone()?;
        self.publishing = true;
        self.media.publish_error = None;
        Some(root)
    }

    pub fn publish_stage(&mut self, stage: PublishStage) {
        self.media.stage = Some(stage);
    }

    pub fn credential_requested(&mut self, request: CredentialRequest) {
        self.media.stage = Some(PublishStage::Credentials);
        self.media.credential_request = Some(request);
    }

    /// Clears the password form once the app answers it.
    pub fn credential_submitted(&mut self) {
        self.media.credential_request = None;
    }

    /// After the run finishes and local changes were refreshed.
    pub fn publish_finished(&mut self, outcome: &PublishOutcome) {
        if outcome.plan.is_some() {
            self.media.plan = outcome.plan.clone();
        }
        self.media.publish_error = outcome.error.clone();
        self.media.credential_request = None;
        self.media.stage = None;
        self.publishing = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_offers_fetch_while_behind_and_publish_otherwise() {
        let mut sync = GitSync::default();
        sync.set_root(Some("/site"), None);
        assert_eq!(
            sync.header_action(),
            HeaderAction::Publish {
                loading: false,
                enabled: false
            }
        );
        sync.pending_media_count = 2;
        assert_eq!(
            sync.header_action(),
            HeaderAction::Publish {
                loading: false,
                enabled: true
            }
        );
        sync.upstream_checked("/site", true);
        assert_eq!(sync.begin_fetch().as_deref(), Some("/site"));
        assert_eq!(
            sync.header_action(),
            HeaderAction::FetchChanges { loading: true }
        );
        sync.fetch_finished(
            "/site",
            &StatusMessage::new("Up to date.", Severity::Success),
        );
        assert_eq!(sync.begin_publish().as_deref(), Some("/site"));
        assert_eq!(sync.begin_publish(), None);
        assert_eq!(
            sync.header_action(),
            HeaderAction::Publish {
                loading: true,
                enabled: true
            }
        );
    }

    #[test]
    fn a_failed_pull_still_offers_fetch() {
        let mut sync = GitSync::default();
        sync.set_root(Some("/site"), None);
        sync.upstream_checked("/site", true);
        sync.begin_fetch();
        sync.fetch_finished(
            "/site",
            &StatusMessage::new("Fetch failed: offline", Severity::Error),
        );
        assert_eq!(
            sync.header_action(),
            HeaderAction::FetchChanges { loading: false }
        );
    }
}
