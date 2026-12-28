//! Publishes CDN-bound media as one transaction: uploads finish first, then
//! local content changes, commits, and pushes. A failure at any point before the
//! push lands returns the project to exactly how it was.

use futures_util::{stream, TryStreamExt};
use git2::Oid;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::blocking;
use super::deletes;
use super::derive::{self, DerivedSet, DerivedSize};
use super::journal::{self, BackedUpFile, Journal, Phase, Roots};
use super::probe::{bytes_digest, file_digest};
use super::provider::{validate_object_key, MediaSource, ObjectInfo, Provider, Upload, UploadBody};
use crate::git::{Client, IndexSnapshot, PushFailure, RemoteCommit, ScopedCommit, Unfinished};
use crate::paths::PathExt as _;

const UPLOAD_CONCURRENCY: usize = 4;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishSource {
    pub name: String,
    pub prefix: Option<String>,
    #[serde(flatten)]
    pub connection: MediaSource,
}

impl From<&posto_core::CdnSource> for PublishSource {
    fn from(source: &posto_core::CdnSource) -> Self {
        Self {
            name: source.name.clone(),
            prefix: source.prefix.clone(),
            connection: source.into(),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedUpload {
    pub source_name: String,
    pub path: String,
    pub key: String,
    pub sha256: String,
    pub size: u64,
    pub content_type: String,
    /// Smaller copies to make from the original and upload beside it.
    #[serde(default)]
    pub derived: Option<DerivedSet>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedWrite {
    pub path: String,
    pub previous: String,
    pub content: String,
}

/// A CDN object to delete once the publish has landed. It must match a
/// recorded delete, so the webview can't delete arbitrary objects.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedDelete {
    pub source_name: String,
    pub key: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishRequest {
    pub root: String,
    pub message: String,
    pub sources: Vec<PublishSource>,
    pub uploads: Vec<PlannedUpload>,
    pub writes: Vec<PlannedWrite>,
    pub removals: Vec<String>,
    #[serde(default)]
    pub deletes: Vec<PlannedDelete>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "stage")]
pub enum PublishProgress {
    Uploading { completed: usize, total: usize },
    Applying,
    Committing,
    Pushing,
    Finishing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishSummary {
    pub message: String,
    /// Local images left in place because git ignores them.
    pub kept: Vec<String>,
    /// CDN objects that couldn't be deleted. They're retried next publish.
    pub failed_deletes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum RecoveryOutcome {
    /// No publish was interrupted.
    Clean,
    /// The interrupted publish was undone and its changes are local again.
    RolledBack,
    /// The interrupted publish had reached origin and is now complete.
    Finalized,
    /// Origin can't be reached, so the outcome is still unknown.
    Blocked { message: String },
    /// An update from the server was interrupted, and the user's changes are
    /// back in their files.
    Restored { message: String },
}

/// Test points for proving recovery from failures and crashes at each step.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Hooks {
    pub fail_at: Option<&'static str>,
    pub crash_at: Option<&'static str>,
}

enum Abort {
    Failed(String),
    /// Stops without cleanup, as a crash or force quit would.
    Crashed,
}

impl From<String> for Abort {
    fn from(error: String) -> Self {
        Self::Failed(error)
    }
}

impl Hooks {
    fn checkpoint(self, name: &str) -> Result<(), Abort> {
        if self.crash_at == Some(name) {
            return Err(Abort::Crashed);
        }
        if self.fail_at == Some(name) {
            return Err(Abort::Failed("simulated publish failure".to_string()));
        }
        Ok(())
    }
}

/// Resolves a path and proves it stays inside the project and out of git's data.
fn contained(root: &Path, path: &str) -> Result<PathBuf, String> {
    let resolved = Path::new(path)
        .canonical()
        .map_err(|error| format!("Could not read {path}: {error}"))?;
    let relative = resolved
        .strip_prefix(root)
        .map_err(|_| format!("{path} is outside this project"))?;
    if relative
        .components()
        .any(|part| part == Component::Normal(".git".as_ref()))
    {
        return Err(format!("{path} is inside git's own data"));
    }
    Ok(resolved)
}

/// A key must be a plain object path inside its source's folder.
pub(super) fn check_source_key(source: &PublishSource, key: &str) -> Result<(), String> {
    validate_object_key(key)?;
    match &source.prefix {
        Some(prefix) if !key.starts_with(&format!("{prefix}/")) => {
            Err(format!("{key} is outside its CDN folder"))
        }
        _ => Ok(()),
    }
}

fn validate(request: &PublishRequest) -> Result<(), String> {
    let root = Path::new(&request.root)
        .canonical()
        .map_err(|error| format!("Could not read this project: {error}"))?;
    let sources: HashMap<&str, &PublishSource> = request
        .sources
        .iter()
        .map(|source| (source.name.as_str(), source))
        .collect();
    let check_key = |source_name: &str, key: &str| -> Result<(), String> {
        let source = sources
            .get(source_name)
            .ok_or_else(|| format!("Unknown CDN source: {source_name}"))?;
        check_source_key(source, key)
    };
    let mut uploaded = HashSet::new();
    for upload in &request.uploads {
        check_key(&upload.source_name, &upload.key)?;
        if let Some(set) = &upload.derived {
            validate_derived(&upload.key, set, |key| check_key(&upload.source_name, key))?;
        }
        uploaded.insert(contained(&root, &upload.path)?);
    }
    for delete in &request.deletes {
        check_key(&delete.source_name, &delete.key)?;
    }
    for write in &request.writes {
        contained(&root, &write.path)?;
    }
    for removal in &request.removals {
        if !uploaded.contains(&contained(&root, removal)?) {
            return Err(format!("{removal} can't be removed before it is uploaded"));
        }
    }
    Ok(())
}

/// Sizes must be named after their original, which is how deleting the
/// original finds them again.
pub(super) fn validate_derived(
    original: &str,
    set: &DerivedSet,
    check_key: impl Fn(&str) -> Result<(), String>,
) -> Result<(), String> {
    set.validate()?;
    for size in &set.sizes {
        check_key(&size.key)?;
        if !derive::is_derived_from(original, &size.key) {
            return Err(format!("{} isn't named after {original}", size.key));
        }
    }
    Ok(())
}

/// Which sizes aren't stored yet. Their names come from the original's
/// content and the settings, so an existing object is already right.
pub(super) async fn missing_sizes(
    provider: &Provider,
    set: &DerivedSet,
    stored: impl Fn(&str) -> bool,
) -> Result<Vec<DerivedSize>, String> {
    let mut missing = Vec::new();
    for size in &set.sizes {
        let exists = match provider {
            Provider::Bunny(_) => stored(&size.key),
            Provider::S3(_) => provider.stat(&size.key).await?.is_some(),
        };
        if !exists {
            missing.push(size.clone());
        }
    }
    Ok(missing)
}

pub(super) async fn put_sizes(
    provider: &Provider,
    set: &DerivedSet,
    rendered: &[(DerivedSize, Vec<u8>)],
) -> Result<(), String> {
    for (size, bytes) in rendered {
        provider
            .put(&Upload {
                key: &size.key,
                body: UploadBody::Bytes(bytes),
                size: bytes.len() as u64,
                sha256: &bytes_digest(bytes),
                content_type: set.format.content_type(),
            })
            .await?;
    }
    Ok(())
}

/// Makes and uploads the sizes of one local original that aren't stored yet.
async fn upload_sizes(
    upload: &PlannedUpload,
    set: &DerivedSet,
    provider: &Provider,
    listed: &HashMap<(String, String), ObjectInfo>,
) -> Result<(), String> {
    let missing = missing_sizes(provider, set, |key| {
        listed.contains_key(&(upload.source_name.clone(), key.to_string()))
    })
    .await?;
    if missing.is_empty() {
        return Ok(());
    }
    let path = PathBuf::from(&upload.path);
    let settings = set.clone();
    let rendered = blocking(move || {
        let image = derive::decode(&path)?;
        let sizes: Vec<&DerivedSize> = missing.iter().collect();
        let bytes = derive::render(&image, &settings, &sizes)?;
        Ok(missing.into_iter().zip(bytes).collect::<Vec<_>>())
    })
    .await?;
    put_sizes(provider, set, &rendered).await
}

/// Bunny can only check an object by listing its folder, so each folder with
/// uploads is listed once instead of once per image.
async fn listed_bunny_objects(
    request: &PublishRequest,
    providers: &HashMap<String, Provider>,
) -> Result<HashMap<(String, String), ObjectInfo>, String> {
    let folders: HashSet<(&str, &str)> = request
        .uploads
        .iter()
        .filter(|upload| matches!(providers.get(&upload.source_name), Some(Provider::Bunny(_))))
        .map(|upload| {
            let folder = upload.key.rsplit_once('/').map_or("", |(folder, _)| folder);
            (upload.source_name.as_str(), folder)
        })
        .collect();
    let mut objects = HashMap::new();
    for (source_name, folder) in folders {
        for object in providers[source_name].list(folder).await?.objects {
            objects.insert((source_name.to_string(), object.key.clone()), object);
        }
    }
    Ok(objects)
}

async fn upload_all(
    request: &PublishRequest,
    providers: &HashMap<String, Provider>,
    progress: &(dyn Fn(PublishProgress) + Send + Sync),
) -> Result<(), String> {
    let total = request.uploads.len();
    let completed = AtomicUsize::new(0);
    let listed = listed_bunny_objects(request, providers).await?;
    stream::iter(request.uploads.iter().map(Ok::<_, String>))
        .try_for_each_concurrent(UPLOAD_CONCURRENCY, |upload| {
            let completed = &completed;
            let listed = &listed;
            async move {
                let provider = providers
                    .get(&upload.source_name)
                    .ok_or_else(|| format!("Unknown CDN source: {}", upload.source_name))?;
                let stored = match provider {
                    Provider::Bunny(_) => listed
                        .get(&(upload.source_name.clone(), upload.key.clone()))
                        .cloned(),
                    Provider::S3(_) => provider.stat(&upload.key).await?,
                };
                if !stored.is_some_and(|info| info.matches(upload.size, &upload.sha256)) {
                    provider
                        .put(&Upload {
                            key: &upload.key,
                            body: UploadBody::File(Path::new(&upload.path)),
                            size: upload.size,
                            sha256: &upload.sha256,
                            content_type: &upload.content_type,
                        })
                        .await?;
                }
                if let Some(set) = &upload.derived {
                    upload_sizes(upload, set, provider, listed).await?;
                }
                progress(PublishProgress::Uploading {
                    completed: completed.fetch_add(1, Ordering::SeqCst) + 1,
                    total,
                });
                Ok(())
            }
        })
        .await
}

/// What the transaction will change, verified against the files on disk.
struct VerifiedChanges {
    writes: Vec<(PathBuf, String)>,
    removals: Vec<PathBuf>,
    kept: Vec<String>,
}

/// Confirms nothing changed since planning, so no edit is silently overwritten.
fn verify(client: &Client, request: &PublishRequest) -> Result<VerifiedChanges, String> {
    let root = Path::new(&request.root)
        .canonical()
        .map_err(|error| format!("Could not read this project: {error}"))?;
    let changed = |path: &str| format!("{path} changed while publishing. Publish again.");
    // First, so that nothing changes while that takes its time.
    let texts = request.writes.iter();
    let texts = texts.map(|write| (write.path.clone(), write.content.clone()));
    let texts = crate::save::format_all(texts.collect());
    let mut writes = Vec::new();
    for (write, text) in request.writes.iter().zip(texts) {
        let path = contained(&root, &write.path)?;
        let current = std::fs::read(&path).map_err(|_| changed(&write.path))?;
        if current != write.previous.as_bytes() {
            return Err(changed(&write.path));
        }
        writes.push((path, text));
    }
    let hashes: HashMap<PathBuf, &str> = request
        .uploads
        .iter()
        .map(|upload| Ok((contained(&root, &upload.path)?, upload.sha256.as_str())))
        .collect::<Result<_, String>>()?;
    let mut removals = Vec::new();
    let mut kept = Vec::new();
    for removal in &request.removals {
        let path = contained(&root, removal)?;
        if file_digest(&path)?.0 != hashes.get(&path).copied().unwrap_or_default() {
            return Err(changed(removal));
        }
        if client.is_ignored(&path)? {
            kept.push(removal.clone());
        } else {
            removals.push(path);
        }
    }
    Ok(VerifiedChanges {
        writes,
        removals,
        kept,
    })
}

/// Where the repository is now, for reading and writing its journal.
fn roots(client: &Client) -> Result<Roots, String> {
    Ok(Roots {
        workdir: client.workdir_path()?,
        git_dir: client.git_dir().to_path_buf(),
    })
}

/// Records how to undo the transaction before anything changes.
fn begin(client: &Client, changes: &VerifiedChanges) -> Result<Journal, String> {
    let git_dir = client.git_dir();
    let roots = roots(client)?;
    let directory = journal::prepare_directory(git_dir)?;
    let index = client.capture_index()?;
    if let Some(bytes) = &index.bytes {
        journal::write_backup(&directory, "index", bytes)?;
    }
    let writes = changes.writes.iter();
    let writes = writes.map(|(path, content)| (path, Some(content)));
    let removals = changes.removals.iter().map(|path| (path, None));
    let mut files = Vec::new();
    for (position, (path, content)) in writes.chain(removals).enumerate() {
        let backup = format!("file-{position}");
        journal::back_up(&directory, path, &backup)?;
        let written = content.map(|content| {
            let name = format!("{backup}-written");
            journal::write_backup(&directory, &name, content.as_bytes()).map(|()| name)
        });
        files.push(BackedUpFile {
            path: roots.relative_file(path),
            backup,
            written: written.transpose()?,
            removed: content.is_none(),
        });
    }
    let journal = Journal {
        phase: Phase::Applying,
        head_before: client.head_oid().map(|oid| oid.to_string()),
        commit: None,
        parent: None,
        index_path: roots.relative_git_path(&index.path),
        index_backup: index.bytes.map(|_| "index".to_string()),
        files,
    };
    journal.save(git_dir)?;
    Ok(journal)
}

fn apply(changes: &VerifiedChanges, hooks: Hooks) -> Result<(), Abort> {
    hooks.checkpoint("before-apply")?;
    for (path, content) in &changes.writes {
        journal::replace_file(path, content.as_bytes())
            .map_err(|error| format!("Could not update {}: {error}", path.display()))?;
        hooks.checkpoint("mid-apply")?;
    }
    for path in &changes.removals {
        std::fs::remove_file(path)
            .map_err(|error| format!("Could not remove {}: {error}", path.display()))?;
    }
    hooks.checkpoint("after-apply")
}

/// Commits and pushes. Returns once the content is on origin.
fn commit_and_push(
    client: &Client,
    message: &str,
    journal: &mut Journal,
    progress: &(dyn Fn(PublishProgress) + Send + Sync),
    hooks: Hooks,
) -> Result<(), Abort> {
    progress(PublishProgress::Committing);
    let committed = client.commit_scoped(message)?;
    hooks.checkpoint("after-commit")?;
    let commit = match committed {
        ScopedCommit::Created { commit, parent } => {
            journal.phase = Phase::Committed;
            journal.commit = Some(commit.to_string());
            journal.parent = parent.map(|oid| oid.to_string());
            journal.save(client.git_dir())?;
            Some(commit)
        }
        ScopedCommit::Unchanged if client.ahead_of_upstream() => None,
        ScopedCommit::Unchanged => return Ok(()),
    };
    hooks.checkpoint("before-push")?;
    progress(PublishProgress::Pushing);
    match client.push_head() {
        Ok(()) => Ok(()),
        Err(PushFailure::Transport(_))
            if commit.is_some_and(|commit| {
                client.remote_commit_status(commit) == RemoteCommit::Landed
            }) =>
        {
            client.record_upstream();
            Ok(())
        }
        Err(failure) => Err(Abort::Failed(failure.into_message())),
    }
}

fn parse_oid(value: Option<&String>) -> Result<Option<Oid>, String> {
    value
        .map(|oid| Oid::from_str(oid).map_err(|error| error.message().to_string()))
        .transpose()
}

/// Undoes the commit, staging, and file changes, then forgets the transaction.
fn roll_back(
    client: &Client,
    journal: &Journal,
    commit: Option<(Oid, Option<Oid>)>,
) -> Result<(), String> {
    if let Some((commit, parent)) = commit {
        if client.head_oid() == Some(commit) {
            client.rollback_commit(commit, parent)?;
        }
    }
    let roots = roots(client)?;
    let directory = journal::directory(client.git_dir());
    let bytes = journal
        .index_backup
        .as_ref()
        .map(|name| std::fs::read(directory.join(name)))
        .transpose()
        .map_err(|error| format!("Could not read the git index backup: {error}"))?;
    client.restore_index(&IndexSnapshot {
        path: journal.index_location(&roots),
        bytes,
    })?;
    journal.restore_files(&roots)?;
    journal::clear(client.git_dir())
}

/// The commit an interrupted transaction made, including one created just before
/// the crash, when the journal hadn't recorded it yet.
fn interrupted_commit(
    client: &Client,
    journal: &Journal,
) -> Result<Option<(Oid, Option<Oid>)>, String> {
    if let Some(commit) = parse_oid(journal.commit.as_ref())? {
        return Ok(Some((commit, parse_oid(journal.parent.as_ref())?)));
    }
    let before = parse_oid(journal.head_before.as_ref())?;
    Ok(client
        .head_oid()
        .filter(|head| Some(*head) != before && client.parent_oid(*head) == before)
        .map(|head| (head, before)))
}

fn transact(
    request: &PublishRequest,
    progress: &(dyn Fn(PublishProgress) + Send + Sync),
    hooks: Hooks,
) -> Result<PublishSummary, String> {
    let client = Client::open(&request.root)?;
    let changes = verify(&client, request)?;
    progress(PublishProgress::Applying);
    let mut journal = begin(&client, &changes)?;
    let result = apply(&changes, hooks)
        .and_then(|()| commit_and_push(&client, &request.message, &mut journal, progress, hooks));
    match result {
        Ok(()) => {}
        Err(Abort::Crashed) => return Err("simulated publish crash".to_string()),
        Err(Abort::Failed(error)) => {
            let commit = interrupted_commit(&client, &journal)?;
            return Err(match roll_back(&client, &journal, commit) {
                Ok(()) => error,
                Err(restore) => format!("{error} (the project could not be restored: {restore})"),
            });
        }
    }
    // The content is live from here on, so later problems can't undo the publish.
    if hooks.crash_at == Some("after-push") {
        return Err("simulated publish crash".to_string());
    }
    journal.phase = Phase::Pushed;
    let _ = journal.save(client.git_dir());
    if hooks.crash_at == Some("before-finalize") {
        return Err("simulated publish crash".to_string());
    }
    progress(PublishProgress::Finishing);
    let _ = journal::clear(client.git_dir());
    Ok(PublishSummary {
        message: "Published.".to_string(),
        kept: changes.kept,
        failed_deletes: Vec::new(),
    })
}

/// Deletes an original's sizes, then the original. Stops at the first
/// failure, so a retry finds whatever is left.
async fn delete_with_sizes(provider: &Provider, key: &str) -> Result<(), String> {
    let folder = key.rsplit_once('/').map_or("", |(folder, _)| folder);
    for object in provider.list(folder).await?.objects {
        if derive::is_derived_from(key, &object.key) {
            provider.delete(&object.key).await?;
        }
    }
    provider.delete(key).await
}

/// Deletes recorded CDN objects whose library entries the publish removed.
/// Returns the keys that failed; they stay recorded for the next publish.
async fn delete_published(
    root: &str,
    planned: &[PlannedDelete],
    providers: &HashMap<String, Provider>,
) -> Result<Vec<String>, String> {
    if planned.is_empty() {
        return Ok(Vec::new());
    }
    let lookup = root.to_string();
    let wanted: Vec<_> = planned
        .iter()
        .map(|delete| (delete.source_name.clone(), delete.key.clone()))
        .collect();
    let ready = blocking(move || {
        let client = Client::open(&lookup)?;
        let mut ready = Vec::new();
        for intent in deletes::load(client.git_dir())? {
            let requested = wanted
                .iter()
                .any(|(source, key)| *source == intent.source_name && *key == intent.key);
            if requested && deletes::confirmed(&client, &intent)? {
                ready.push(intent);
            }
        }
        Ok(ready)
    })
    .await?;
    let mut done = Vec::new();
    let mut failed = Vec::new();
    for intent in ready {
        let deleted = match providers.get(&intent.source_name) {
            Some(provider) => delete_with_sizes(provider, &intent.key).await.is_ok(),
            None => false,
        };
        if deleted {
            done.push(intent);
        } else {
            failed.push(intent.key);
        }
    }
    let lookup = root.to_string();
    blocking(move || {
        let client = Client::open(&lookup)?;
        let mut remaining = deletes::load(client.git_dir())?;
        remaining.retain(|intent| !done.contains(intent));
        deletes::save(client.git_dir(), &remaining)
    })
    .await?;
    Ok(failed)
}

/// Runs a publish from upload through push while holding the repository lock.
pub async fn execute(
    request: PublishRequest,
    providers: HashMap<String, Provider>,
    progress: Arc<dyn Fn(PublishProgress) + Send + Sync>,
    hooks: Hooks,
) -> Result<PublishSummary, String> {
    validate(&request)?;
    let root = request.root.clone();
    let lock = blocking(move || {
        let client = Client::open(&root)?;
        let lock = client.lock()?;
        // An offline check is inconclusive; the push reports any real problem.
        if client.fetch_and_check_behind().unwrap_or(false) {
            return Err(
                "The server has newer changes. Fetch them, then publish again.".to_string(),
            );
        }
        Ok(lock)
    })
    .await?;
    upload_all(&request, &providers, progress.as_ref()).await?;
    let root = request.root.clone();
    let planned = request.deletes.clone();
    let mut summary = blocking(move || transact(&request, progress.as_ref(), hooks)).await?;
    // The publish has landed, so a failed delete is reported, never fatal.
    summary.failed_deletes = match delete_published(&root, &planned, &providers).await {
        Ok(failed) => failed,
        Err(_) => planned.into_iter().map(|delete| delete.key).collect(),
    };
    drop(lock);
    Ok(summary)
}

/// Resolves a transaction that stopped partway, and an update from the server
/// that did. A commit known to be on origin is finished; anything else returns
/// the project to its state before publishing.
pub fn recover(root: &str) -> Result<RecoveryOutcome, String> {
    let mut client = Client::open(root)?;
    let _lock = client.lock_for_recovery()?;
    let outcome = recover_publish(&client)?;
    if matches!(outcome, RecoveryOutcome::Blocked { .. }) {
        return Ok(outcome);
    }
    let undone = match outcome {
        RecoveryOutcome::RolledBack => "Your last publish didn't finish, so Posto undid it. ",
        _ => "",
    };
    Ok(match client.recover_pull() {
        Ok(Unfinished::Nothing) => outcome,
        Ok(Unfinished::PutBack(message)) => RecoveryOutcome::Restored {
            message: format!("{undone}{message}"),
        },
        Ok(Unfinished::Elsewhere(message) | Unfinished::Old(message)) => {
            RecoveryOutcome::Blocked { message }
        }
        Err(error) => RecoveryOutcome::Blocked {
            message: format!(
                "The last update from the server didn't finish, and your unpublished changes \
                 couldn't be put back: {error}. They're kept in git's stash."
            ),
        },
    })
}

fn recover_publish(client: &Client) -> Result<RecoveryOutcome, String> {
    let git_dir = client.git_dir();
    let Some(journal) = Journal::load(git_dir)? else {
        return Ok(RecoveryOutcome::Clean);
    };
    if journal.phase == Phase::Pushed {
        journal::clear(git_dir)?;
        return Ok(RecoveryOutcome::Finalized);
    }
    let Some((commit, parent)) = interrupted_commit(client, &journal)? else {
        roll_back(client, &journal, None)?;
        return Ok(RecoveryOutcome::RolledBack);
    };
    match client.remote_commit_status(commit) {
        RemoteCommit::Landed => {
            client.record_upstream();
            journal::clear(git_dir)?;
            Ok(RecoveryOutcome::Finalized)
        }
        RemoteCommit::Absent => {
            roll_back(client, &journal, Some((commit, parent)))?;
            Ok(RecoveryOutcome::RolledBack)
        }
        RemoteCommit::Unreachable => Ok(RecoveryOutcome::Blocked {
            message: "Posto can't reach the server to finish your last publish. Check your connection, then reopen this project.".to_string(),
        }),
    }
}
