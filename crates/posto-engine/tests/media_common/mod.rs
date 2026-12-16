//! Shared by the media and publish tests: sites in temporary folders, git
//! repositories with a local bare remote, and a stand-in for image and
//! storage work. Nothing here touches the network or the keychain.

#![allow(dead_code)]

use posto_core::project::media_library::ImageDetails;
use posto_core::CdnSource;
use posto_engine::media::media_io::{
    MediaCredential, MediaInspection, MediaIo, MediaListing, MediaPublishRequest,
    MediaPublishSummary, ProgressSink, RemoteDeriveRequest, RemoteDerived,
};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// A site in a temporary folder. `root` is canonical, as the app's roots are.
pub struct Site {
    _dir: tempfile::TempDir,
    pub root: String,
}

impl Site {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        // `canonicalize` on Windows gives a form that doesn't allow `/`.
        let root = match cfg!(windows) {
            true => std::path::absolute(dir.path()),
            false => dir.path().canonicalize(),
        };
        let root = root.expect("canonical root").to_string_lossy().to_string();
        Self { _dir: dir, root }
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        Path::new(&self.root).join(relative)
    }

    pub fn abs(&self, relative: &str) -> String {
        format!("{}/{relative}", self.root)
    }

    pub fn write(&self, relative: &str, content: &str) {
        let path = self.path(relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, content).expect("write");
    }

    pub fn read(&self, relative: &str) -> String {
        std::fs::read_to_string(self.path(relative)).expect("read")
    }

    pub fn exists(&self, relative: &str) -> bool {
        self.path(relative).exists()
    }

    /// Every file under the root but git's, relative and sorted.
    pub fn files(&self) -> BTreeMap<String, String> {
        let mut files = BTreeMap::new();
        collect(Path::new(&self.root), &self.root, &mut files);
        files
    }

    /// Makes the site a git repository with one commit of everything, and a
    /// local bare `origin` it tracks.
    pub fn init_git(&self) -> tempfile::TempDir {
        let remote = tempfile::tempdir().expect("remote dir");
        git2::Repository::init_bare(remote.path()).expect("bare remote");
        let repo = git2::Repository::init(&self.root).expect("init");
        {
            let mut config = repo.config().expect("config");
            config.set_str("user.name", "Posto Test").expect("name");
            config
                .set_str("user.email", "test@example.com")
                .expect("email");
        }
        commit_all(&repo, "Initial");
        let head = repo.head().expect("head");
        let branch = head.shorthand().expect("branch").to_string();
        repo.remote("origin", &remote.path().to_string_lossy())
            .expect("remote");
        let mut origin = repo.find_remote("origin").expect("origin");
        origin
            .push(&[format!("refs/heads/{branch}:refs/heads/{branch}")], None)
            .expect("push");
        let mut local = repo
            .find_branch(&branch, git2::BranchType::Local)
            .expect("local branch");
        local
            .set_upstream(Some(&format!("origin/{branch}")))
            .expect("upstream");
        remote
    }
}

pub fn commit_all(repo: &git2::Repository, message: &str) {
    let mut index = repo.index().expect("index");
    index
        .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
        .expect("add");
    index.write().expect("write index");
    let tree = repo
        .find_tree(index.write_tree().expect("tree"))
        .expect("find tree");
    let signature = repo.signature().expect("signature");
    let parent = repo.head().ok().and_then(|head| head.peel_to_commit().ok());
    let parents: Vec<&git2::Commit> = parent.iter().collect();
    repo.commit(
        Some("HEAD"),
        &signature,
        &signature,
        message,
        &tree,
        &parents,
    )
    .expect("commit");
}

fn collect(dir: &Path, root: &str, files: &mut BTreeMap<String, String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_name() == ".git" {
            continue;
        }
        if path.is_dir() {
            collect(&path, root, files);
        } else {
            let relative = path.to_string_lossy()[root.len() + 1..].to_string();
            files.insert(
                relative,
                std::fs::read_to_string(&path).unwrap_or_else(|_| "<binary>".to_string()),
            );
        }
    }
}

/// Replaces the virtual root the TypeScript ran at with a real one, in every
/// string of a recorded value.
pub fn rooted(value: &Value, root: &str) -> Value {
    map_strings(value, &|text| {
        if text == "/site" {
            root.to_string()
        } else {
            text.replace("/site/", &format!("{root}/"))
        }
    })
}

/// The reverse, for comparing results with the recording.
pub fn unrooted(value: &Value, root: &str) -> Value {
    map_strings(value, &|text| text.replace(root, "/site"))
}

fn map_strings(value: &Value, change: &dyn Fn(&str) -> String) -> Value {
    match value {
        Value::String(text) => Value::String(change(text)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| map_strings(item, change)).collect())
        }
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| (change(key), map_strings(value, change)))
                .collect::<Map<String, Value>>(),
        ),
        other => other.clone(),
    }
}

/// Image and storage answers given up front, by absolute path or URL.
#[derive(Default)]
pub struct FakeMedia {
    pub inspections: HashMap<String, MediaInspection>,
    pub placeholders: HashMap<String, String>,
    pub details: HashMap<String, ImageDetails>,
    pub remote_details: HashMap<String, ImageDetails>,
    pub derived: HashMap<String, RemoteDerived>,
    /// Sources with a saved credential.
    pub saved: Mutex<Vec<String>>,
    /// The secret storage accepts; anything else is refused.
    pub accepted_secret: Option<String>,
    pub listings: HashMap<String, MediaListing>,
    pub publish_result: Option<Result<MediaPublishSummary, String>>,
    pub published: Mutex<Vec<MediaPublishRequest>>,
    pub derive_requests: Mutex<Vec<RemoteDeriveRequest>>,
    /// Every call, as "method path-or-url", in order.
    pub calls: Mutex<Vec<String>>,
}

impl FakeMedia {
    fn note(&self, call: String) {
        self.calls.lock().expect("lock").push(call);
    }

    pub fn called(&self, prefix: &str) -> Vec<String> {
        self.calls
            .lock()
            .expect("lock")
            .iter()
            .filter(|call| call.starts_with(prefix))
            .cloned()
            .collect()
    }
}

impl MediaIo for FakeMedia {
    fn inspect(&self, path: &str) -> Result<MediaInspection, String> {
        self.note(format!("inspect {path}"));
        self.inspections
            .get(path)
            .cloned()
            .ok_or_else(|| "Could not read the image".to_string())
    }

    fn placeholder(&self, path: &str) -> Result<String, String> {
        self.note(format!("placeholder {path}"));
        self.placeholders
            .get(path)
            .cloned()
            .ok_or_else(|| "Could not decode the image".to_string())
    }

    fn image_details(&self, path: &str) -> Result<ImageDetails, String> {
        self.note(format!("image_details {path}"));
        self.details
            .get(path)
            .cloned()
            .ok_or_else(|| "Could not read the image".to_string())
    }

    fn remote_image_details(&self, url: &str, needs_date: bool) -> Result<ImageDetails, String> {
        self.note(format!("remote_image_details {url} {needs_date}"));
        self.remote_details
            .get(url)
            .cloned()
            .ok_or_else(|| "Could not download the image".to_string())
    }

    fn derive_remote(&self, request: &RemoteDeriveRequest) -> Result<RemoteDerived, String> {
        self.derive_requests
            .lock()
            .expect("lock")
            .push(request.clone());
        self.derived
            .get(&request.url)
            .cloned()
            .ok_or_else(|| "Could not reach storage".to_string())
    }

    fn credential_exists(&self, source: &CdnSource) -> Result<bool, String> {
        Ok(self.saved.lock().expect("lock").contains(&source.name))
    }

    fn save_credential(
        &self,
        source: &CdnSource,
        credential: &MediaCredential,
        prefix: &str,
    ) -> Result<(), String> {
        self.note(format!("save_credential {} {prefix}", source.name));
        if self.accepted_secret.as_deref() != Some(credential.secret.as_str()) {
            return Err("Storage refused the password.".to_string());
        }
        self.saved.lock().expect("lock").push(source.name.clone());
        Ok(())
    }

    fn list_objects(&self, _source: &CdnSource, prefix: &str) -> Result<MediaListing, String> {
        self.listings
            .get(prefix)
            .cloned()
            .ok_or_else(|| "Could not list the bucket".to_string())
    }

    fn publish(
        &self,
        request: &MediaPublishRequest,
        on_progress: ProgressSink,
    ) -> Result<MediaPublishSummary, String> {
        use posto_engine::media::media_io::MediaPublishProgress;
        self.published.lock().expect("lock").push(request.clone());
        on_progress(MediaPublishProgress::Uploading {
            completed: 0,
            total: request.uploads.len(),
        });
        on_progress(MediaPublishProgress::Committing);
        self.publish_result.clone().unwrap_or_else(|| {
            Ok(MediaPublishSummary {
                message: request.message.clone(),
                ..MediaPublishSummary::default()
            })
        })
    }
}
