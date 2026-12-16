//! A publish from start to finish, apart from the window it runs in.

use posto_engine::media::media_io::{MediaCredential, MediaIo};
use posto_engine::publish::git_sync::{CredentialRequest, PublishOutcome, PublishRun, PublishStep};
use std::future::Future;
use std::sync::Arc;

/// Blocking work handed to a background thread, returning the run for the
/// next step.
pub type Background = Box<dyn FnOnce() -> (PublishRun, PublishStep) + Send>;

/// Runs a publish: each blocking step through `background`, and each
/// password request through `ask`, which answers `None` to cancel. Open
/// edits must already be saved.
pub async fn drive_publish<Bg, BgDone, Ask, Answer>(
    run: PublishRun,
    media: Arc<dyn MediaIo>,
    background: Bg,
    mut ask: Ask,
) -> PublishOutcome
where
    Bg: Fn(Background) -> BgDone,
    BgDone: Future<Output = (PublishRun, PublishStep)>,
    Ask: FnMut(CredentialRequest) -> Answer,
    Answer: Future<Output = Option<MediaCredential>>,
{
    let io = media.clone();
    let (mut run, mut step) = background(Box::new(move || {
        let mut run = run;
        let step = run.start(&*io);
        (run, step)
    }))
    .await;
    loop {
        match step {
            PublishStep::Finished(outcome) => return outcome,
            PublishStep::NeedsCredential(request) => {
                let answer = ask(request).await;
                let io = media.clone();
                (run, step) = background(Box::new(move || {
                    let mut run = run;
                    let step = run.submit_credential(answer, &*io);
                    (run, step)
                }))
                .await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_backend::git::ChangedFile;
    use posto_core::project::media_library::ImageDetails;
    use posto_core::{CdnSource, PagesConfig};
    use posto_engine::media::media_io::{
        MediaInspection, MediaListing, MediaPublishProgress, MediaPublishRequest,
        MediaPublishSummary, ProgressSink, RemoteDeriveRequest, RemoteDerived,
    };
    use posto_engine::publish::git_sync::{local_changes, GitSync, PublishStage, StageSink};
    use serde_json::json;
    use std::future::ready;
    use std::path::Path;
    use std::pin::pin;
    use std::sync::Mutex;
    use std::task::{Context, Poll, Waker};

    /// Every future here is ready at once, so polling once finishes it.
    fn finish<T>(future: impl Future<Output = T>) -> T {
        let mut future = pin!(future);
        match future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            Poll::Ready(value) => value,
            Poll::Pending => panic!("the publish waited on something"),
        }
    }

    fn inline(work: Background) -> std::future::Ready<(PublishRun, PublishStep)> {
        ready(work())
    }

    /// Storage that accepts one password and records what it's asked.
    #[derive(Default)]
    struct FakeStorage {
        saved: Mutex<Vec<String>>,
        published: Mutex<Vec<MediaPublishRequest>>,
    }

    impl MediaIo for FakeStorage {
        fn inspect(&self, _: &str) -> Result<MediaInspection, String> {
            Ok(MediaInspection {
                sha256: "1a2b3c4d".repeat(8),
                size: 10,
                content_type: "image/jpeg".to_string(),
                dimensions: None,
            })
        }
        fn placeholder(&self, _: &str) -> Result<String, String> {
            Err("no placeholders".to_string())
        }
        fn image_details(&self, _: &str) -> Result<ImageDetails, String> {
            Err("no details".to_string())
        }
        fn remote_image_details(&self, _: &str, _: bool) -> Result<ImageDetails, String> {
            Err("offline".to_string())
        }
        fn derive_remote(&self, _: &RemoteDeriveRequest) -> Result<RemoteDerived, String> {
            Err("offline".to_string())
        }
        fn credential_exists(&self, source: &CdnSource) -> Result<bool, String> {
            Ok(self.saved.lock().expect("lock").contains(&source.name))
        }
        fn save_credential(
            &self,
            source: &CdnSource,
            credential: &MediaCredential,
            _: &str,
        ) -> Result<(), String> {
            if credential.secret != "right" {
                return Err("Storage refused the password.".to_string());
            }
            self.saved.lock().expect("lock").push(source.name.clone());
            Ok(())
        }
        fn list_objects(&self, _: &CdnSource, _: &str) -> Result<MediaListing, String> {
            Err("offline".to_string())
        }
        fn publish(
            &self,
            request: &MediaPublishRequest,
            on_progress: ProgressSink,
        ) -> Result<MediaPublishSummary, String> {
            self.published.lock().expect("lock").push(request.clone());
            on_progress(MediaPublishProgress::Uploading {
                completed: 1,
                total: 1,
            });
            Ok(MediaPublishSummary {
                message: request.message.clone(),
                ..MediaPublishSummary::default()
            })
        }
    }

    /// A git site with a local bare `origin`, holding one library image
    /// that waits for a CDN when `cdn` is set.
    struct Site {
        _dir: tempfile::TempDir,
        root: String,
        remote: tempfile::TempDir,
    }

    impl Site {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            let root = dir
                .path()
                .canonicalize()
                .expect("root")
                .to_string_lossy()
                .into_owned();
            let write = |relative: &str, content: &str| {
                let path = Path::new(&root).join(relative);
                std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
                std::fs::write(path, content).expect("write");
            };
            write("index.md", "# Home\n");
            write("src/data/photos/harbor.jpg", "IMAGE");
            write(
                "src/data/photos/harbor.yaml",
                "src: ./harbor.jpg\nalt: Harbor\n",
            );
            let remote = tempfile::tempdir().expect("remote");
            git2::Repository::init_bare(remote.path()).expect("bare");
            let repo = git2::Repository::init(&root).expect("init");
            let mut config = repo.config().expect("config");
            config.set_str("user.name", "Posto Test").expect("name");
            config
                .set_str("user.email", "test@example.com")
                .expect("email");
            commit_all(&repo, "Initial");
            let branch = repo
                .head()
                .expect("head")
                .shorthand()
                .expect("branch")
                .to_string();
            repo.remote("origin", &remote.path().to_string_lossy())
                .expect("origin");
            repo.find_remote("origin")
                .expect("origin")
                .push(&[format!("refs/heads/{branch}:refs/heads/{branch}")], None)
                .expect("push");
            repo.find_branch(&branch, git2::BranchType::Local)
                .expect("branch")
                .set_upstream(Some(&format!("origin/{branch}")))
                .expect("upstream");
            Self {
                _dir: dir,
                root,
                remote,
            }
        }

        fn remote_messages(&self) -> Vec<String> {
            let repo = git2::Repository::open_bare(self.remote.path()).expect("remote");
            let mut walk = repo.revwalk().expect("walk");
            walk.push_head().expect("head");
            walk.map(|id| {
                repo.find_commit(id.expect("id"))
                    .expect("commit")
                    .summary_bytes()
                    .map(|summary| String::from_utf8_lossy(summary).into_owned())
                    .unwrap_or_default()
            })
            .collect()
        }
    }

    fn commit_all(repo: &git2::Repository, message: &str) {
        let mut index = repo.index().expect("index");
        index
            .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
            .expect("add");
        index.write().expect("write");
        let tree = repo
            .find_tree(index.write_tree().expect("tree"))
            .expect("tree");
        let signature = repo.signature().expect("signature");
        repo.commit(Some("HEAD"), &signature, &signature, message, &tree, &[])
            .expect("commit");
    }

    fn cdn_config() -> PagesConfig {
        serde_json::from_value(json!({
            "media": [],
            "content": [],
            "cdnSources": [{
                "name": "cdn",
                "label": "Media CDN",
                "provider": "bunny",
                "bucket": "site-media",
                "prefix": "images",
                "publicUrl": "https://media.example.com",
            }],
            "mediaLibraries": [{
                "collection": "photos",
                "base": "src/data/photos",
                "patterns": ["**/*.yaml"],
                "metadataExtensions": ["yaml"],
                "imageFieldPath": ["src"],
                "mediaSource": "cdn",
                "fields": [{ "name": "src", "type": "image" }, { "name": "alt", "type": "string" }],
            }],
        }))
        .expect("config")
    }

    fn stages() -> (Arc<Mutex<Vec<PublishStage>>>, StageSink) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        (
            seen,
            Arc::new(move |stage| sink.lock().expect("lock").push(stage)),
        )
    }

    /// The app's order after a run finishes.
    fn wrap_up(
        sync: &mut GitSync,
        root: &str,
        config: Option<&PagesConfig>,
        outcome: &PublishOutcome,
    ) {
        let local = local_changes(root, config);
        sync.local_changes_loaded(root, local);
        sync.publish_finished(outcome);
    }

    #[test]
    fn a_plain_site_commits_and_pushes_to_its_remote() {
        let site = Site::new();
        std::fs::write(Path::new(&site.root).join("index.md"), "# Hello\n").expect("edit");
        let mut sync = GitSync::default();
        sync.set_root(Some(&site.root), None);
        sync.local_changes_loaded(&site.root, local_changes(&site.root, None));
        assert!(sync.can_publish());
        let root = sync.begin_publish().expect("root");
        let (_, sink) = stages();
        let run = PublishRun::new(&root, "Say hello", None, Vec::new(), sink);
        let mut asked = 0;
        let outcome = finish(drive_publish(
            run,
            Arc::new(FakeStorage::default()),
            inline,
            |_| {
                asked += 1;
                ready(None)
            },
        ));
        assert_eq!(asked, 0);
        assert!(outcome.published && !outcome.reload_content);
        assert_eq!(outcome.status(true), None, "\"Published.\" stays quiet");
        wrap_up(&mut sync, &root, None, &outcome);
        assert!(!sync.publishing && !sync.can_publish());
        assert_eq!(site.remote_messages(), ["Say hello", "Initial"]);
    }

    #[test]
    fn asks_for_the_storage_password_until_it_is_accepted() {
        let site = Site::new();
        let config = cdn_config();
        let storage = Arc::new(FakeStorage::default());
        let mut sync = GitSync::default();
        sync.set_root(Some(&site.root), Some(&config));
        let root = sync.begin_publish().expect("root");
        let (seen, sink) = stages();
        let run = PublishRun::new(&root, "Move photos", Some(config.clone()), Vec::new(), sink);
        let mut answers = vec![Some("right"), Some("wrong")];
        let mut requests: Vec<CredentialRequest> = Vec::new();
        let outcome = finish(drive_publish(run, storage.clone(), inline, |request| {
            sync.credential_requested(request.clone());
            requests.push(request);
            sync.credential_submitted();
            ready(answers.pop().flatten().map(|secret| MediaCredential {
                access_key_id: None,
                secret: secret.to_string(),
            }))
        }));
        assert_eq!(
            requests
                .iter()
                .map(|request| (request.source.name.as_str(), request.error.as_deref()))
                .collect::<Vec<_>>(),
            [
                ("cdn", None),
                ("cdn", Some("Storage refused the password."))
            ]
        );
        assert!(outcome.published && outcome.reload_content);
        assert_eq!(outcome.message.as_deref(), Some("Move photos"));
        let published = storage.published.lock().expect("lock").clone();
        assert_eq!(published.len(), 1);
        assert_eq!(published[0].uploads.len(), 1);
        assert!(seen
            .lock()
            .expect("lock")
            .contains(&PublishStage::Credentials));
        wrap_up(&mut sync, &root, Some(&config), &outcome);
        assert_eq!(sync.media.credential_request, None);
        assert_eq!(sync.media.stage, None);
        assert!(!sync.publishing);
    }

    #[test]
    fn cancelling_the_password_form_publishes_nothing() {
        let site = Site::new();
        std::fs::write(Path::new(&site.root).join("index.md"), "# Edited\n").expect("edit");
        let config = cdn_config();
        let storage = Arc::new(FakeStorage::default());
        let mut sync = GitSync::default();
        sync.set_root(Some(&site.root), Some(&config));
        let root = sync.begin_publish().expect("root");
        let (_, sink) = stages();
        let run = PublishRun::new(&root, "Nope", Some(config.clone()), Vec::new(), sink);
        let outcome = finish(drive_publish(run, storage.clone(), inline, |_| ready(None)));
        assert!(!outcome.published);
        assert_eq!(
            (outcome.message.clone(), outcome.error.clone()),
            (None, None)
        );
        assert_eq!(outcome.status(true), None);
        assert!(storage.published.lock().expect("lock").is_empty());
        wrap_up(&mut sync, &root, Some(&config), &outcome);
        assert_eq!(site.remote_messages(), ["Initial"]);
        // The edit is still there to publish.
        assert!(sync.can_publish());
        assert_eq!(
            local_changes(&root, Some(&config)).changed,
            Some(vec![ChangedFile {
                status: "M".to_string(),
                path: "index.md".to_string()
            }])
        );
    }
}
