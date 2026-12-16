//! Where publishing and deployment status get what they can't work out
//! themselves: GitHub, and the storage behind CDN libraries.
//!
//! Both read the keychain in a real build. A build for the UI driver swaps
//! them for stand-ins, so trying the app out can never read, write or
//! delete a saved sign-in or storage password.

use gpui_kit::{App, Global};
use posto_backend::auth::{AuthStatus, WorkflowRun};
use posto_backend::git::GitHubSlug;
use posto_engine::media::media_io::MediaIo;
use posto_engine::publish::deployment::RunsRequest;
use std::sync::Arc;

/// What the deployment ring and drawer read from GitHub. Blocking.
pub trait GitHubSource: Send + Sync {
    /// The saved sign-in, if any. Reads the keychain.
    fn auth_status(&self) -> Result<AuthStatus, String>;
    /// The GitHub repository behind a site's `origin`, from its git config.
    fn github_remote(&self, root: &str) -> Option<GitHubSlug>;
    fn pages_url(&self, slug: &GitHubSlug) -> Option<String>;
    fn workflow_runs(&self, request: &RunsRequest) -> Result<Vec<WorkflowRun>, String>;
}

/// The real thing, through `posto-backend`.
struct BackendGitHub;

impl GitHubSource for BackendGitHub {
    fn auth_status(&self) -> Result<AuthStatus, String> {
        posto_backend::auth::auth_status()
    }

    fn github_remote(&self, root: &str) -> Option<GitHubSlug> {
        posto_backend::git::github_remote(root.to_string())
            .ok()
            .flatten()
    }

    fn pages_url(&self, slug: &GitHubSlug) -> Option<String> {
        posto_backend::block_on(posto_backend::auth::github_pages_url(
            slug.owner.clone(),
            slug.name.clone(),
        ))
        .ok()
        .flatten()
    }

    fn workflow_runs(&self, request: &RunsRequest) -> Result<Vec<WorkflowRun>, String> {
        posto_backend::block_on(posto_backend::auth::list_workflow_runs(
            request.owner.clone(),
            request.name.clone(),
            request.branch.clone(),
        ))
    }
}

/// The sources every window uses.
#[derive(Clone)]
pub struct Sources {
    pub github: Arc<dyn GitHubSource>,
    pub media: Arc<dyn MediaIo>,
}

impl Global for Sources {}

pub fn init(cx: &mut App) {
    cx.set_global(open());
}

pub fn sources(cx: &App) -> Sources {
    cx.global::<Sources>().clone()
}

#[cfg(not(feature = "driver"))]
fn open() -> Sources {
    Sources {
        github: Arc::new(BackendGitHub),
        media: Arc::new(posto_engine::media::media_io::BackendMediaIo),
    }
}

#[cfg(feature = "driver")]
fn open() -> Sources {
    // Keeps the real one reachable for anyone reading this in a driver build.
    let _ = BackendGitHub;
    Sources {
        github: Arc::new(driver::FakeGitHub::from_env()),
        media: Arc::new(driver::GuardedMedia),
    }
}

/// Stand-ins for the UI driver.
#[cfg(feature = "driver")]
pub mod driver {
    use super::*;
    use posto_backend::auth::GitHubUser;
    use posto_core::project::media_library::ImageDetails;
    use posto_core::CdnSource;
    use posto_engine::media::media_io::{
        BackendMediaIo, MediaCredential, MediaInspection, MediaListing, MediaPublishRequest,
        MediaPublishSummary, ProgressSink, RemoteDeriveRequest, RemoteDerived,
    };
    use serde::Deserialize;

    /// GitHub as described by the JSON file in `POSTO_FAKE_GITHUB`; signed
    /// out without one.
    #[derive(Default, Deserialize)]
    #[serde(default)]
    pub struct FakeGitHub {
        signed_in: bool,
        user: Option<GitHubUser>,
        credential_error: Option<String>,
        slug: Option<FakeSlug>,
        pages_url: Option<String>,
        runs: Vec<FakeRun>,
        runs_error: Option<String>,
    }

    #[derive(Deserialize)]
    struct FakeSlug {
        owner: String,
        name: String,
    }

    #[derive(Clone, Deserialize)]
    struct FakeRun {
        id: u64,
        workflow_id: u64,
        status: String,
        conclusion: Option<String>,
        run_started_at: Option<String>,
        updated_at: String,
        created_at: String,
    }

    impl FakeGitHub {
        pub fn from_env() -> Self {
            let Some(path) = std::env::var_os("POSTO_FAKE_GITHUB") else {
                return Self::default();
            };
            std::fs::read_to_string(path)
                .map_err(|error| error.to_string())
                .and_then(|json| serde_json::from_str(&json).map_err(|error| error.to_string()))
                .unwrap_or_else(|error| {
                    log::error!("could not read POSTO_FAKE_GITHUB: {error}");
                    Self::default()
                })
        }
    }

    impl GitHubSource for FakeGitHub {
        fn auth_status(&self) -> Result<AuthStatus, String> {
            match &self.credential_error {
                Some(error) => Err(error.clone()),
                None => Ok(AuthStatus {
                    signed_in: self.signed_in,
                    user: self.user.clone(),
                }),
            }
        }

        fn github_remote(&self, _root: &str) -> Option<GitHubSlug> {
            self.slug.as_ref().map(|slug| GitHubSlug {
                owner: slug.owner.clone(),
                name: slug.name.clone(),
            })
        }

        fn pages_url(&self, _slug: &GitHubSlug) -> Option<String> {
            self.pages_url.clone()
        }

        fn workflow_runs(&self, _request: &RunsRequest) -> Result<Vec<WorkflowRun>, String> {
            if let Some(error) = &self.runs_error {
                return Err(error.clone());
            }
            Ok(self
                .runs
                .iter()
                .map(|run| WorkflowRun {
                    id: run.id,
                    name: "Deploy".to_string(),
                    workflow_id: run.workflow_id,
                    status: run.status.clone(),
                    conclusion: run.conclusion.clone(),
                    run_started_at: run.run_started_at.clone(),
                    updated_at: run.updated_at.clone(),
                    created_at: run.created_at.clone(),
                    html_url: String::new(),
                })
                .collect())
        }
    }

    /// Local image work as in a real build; nothing that reads the keychain
    /// or reaches storage. No password is ever saved, the storage accepts
    /// "right", and uploads fail.
    pub struct GuardedMedia;

    const OFF: &str = "Storage is switched off in driver builds.";

    impl MediaIo for GuardedMedia {
        fn inspect(&self, path: &str) -> Result<MediaInspection, String> {
            BackendMediaIo.inspect(path)
        }

        fn placeholder(&self, path: &str) -> Result<String, String> {
            BackendMediaIo.placeholder(path)
        }

        fn image_details(&self, path: &str) -> Result<ImageDetails, String> {
            BackendMediaIo.image_details(path)
        }

        fn remote_image_details(&self, _: &str, _: bool) -> Result<ImageDetails, String> {
            Err(OFF.to_string())
        }

        fn derive_remote(&self, _: &RemoteDeriveRequest) -> Result<RemoteDerived, String> {
            Err(OFF.to_string())
        }

        fn credential_exists(&self, _: &CdnSource) -> Result<bool, String> {
            Ok(false)
        }

        fn save_credential(
            &self,
            _: &CdnSource,
            credential: &MediaCredential,
            _: &str,
        ) -> Result<(), String> {
            if credential.secret == "right" {
                Ok(())
            } else {
                Err("Storage refused the password.".to_string())
            }
        }

        fn list_objects(&self, _: &CdnSource, _: &str) -> Result<MediaListing, String> {
            Err(OFF.to_string())
        }

        fn publish(
            &self,
            _: &MediaPublishRequest,
            _: ProgressSink,
        ) -> Result<MediaPublishSummary, String> {
            Err(OFF.to_string())
        }
    }
}
