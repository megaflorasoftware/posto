//! GitHub sign-in (OAuth device flow), the stored session, and the GitHub
//! API calls the app makes with it.

mod storage;

use futures_util::future::{AbortHandle, AbortRegistration, Abortable};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::runtime::blocking;
use crate::Backend;

const DEVICE_CODE_URL: &str = "https://github.com/login/device/code";
const ACCESS_TOKEN_URL: &str = "https://github.com/login/oauth/access_token";
const API_URL: &str = "https://api.github.com";
const API_VERSION: &str = "2022-11-28";

/// The signed-in GitHub account. Commits on mobile use `name` and
/// `commit_email` (GitHub's noreply address).
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct GitHubUser {
    pub id: u64,
    pub login: String,
    pub name: String,
    pub avatar_url: String,
    pub commit_email: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct StoredSession {
    token: String,
    user: GitHubUser,
}

/// Whether a GitHub session is stored on this device, and for whom.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AuthStatus {
    pub signed_in: bool,
    pub user: Option<GitHubUser>,
}

/// What the user needs to authorize a sign-in: the code to type at
/// `verification_uri`, valid for `expires_in` seconds. Reported by
/// [`sign_in`] once GitHub issues it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DeviceAuthorization {
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
}

/// A repository the signed-in user can clone.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GitHubRepo {
    pub id: u64,
    pub owner: String,
    pub name: String,
    pub full_name: String,
    pub private: bool,
    pub clone_url: String,
    pub default_branch: String,
    pub updated_at: String,
}

/// A GitHub Actions workflow run, trimmed to the fields the deployment ring
/// needs: which workflow it belongs to (to average runs "of that type"), its
/// lifecycle status, and the timestamps that bound its duration.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WorkflowRun {
    pub id: u64,
    pub name: String,
    pub workflow_id: u64,
    pub status: String,
    pub conclusion: Option<String>,
    pub run_started_at: Option<String>,
    pub updated_at: String,
    pub created_at: String,
    pub html_url: String,
}

/// The sign-in in progress, if any. One runs at a time per process;
/// cancelling it aborts its device-code poll at once, so another can start
/// right away instead of waiting for the code to expire.
#[derive(Default)]
pub(crate) struct AuthState {
    signing_in: Mutex<Option<SignInAttempt>>,
    attempts: AtomicU64,
}

struct SignInAttempt {
    id: u64,
    abort: AbortHandle,
}

impl AuthState {
    fn current(&self) -> MutexGuard<'_, Option<SignInAttempt>> {
        self.signing_in
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Claims the slot, or refuses while another sign-in holds it.
    fn begin(&self) -> Result<(SignInGuard<'_>, AbortRegistration), String> {
        let mut current = self.current();
        if current.is_some() {
            return Err("A GitHub sign-in is already in progress".to_string());
        }
        let id = self.attempts.fetch_add(1, Ordering::Relaxed);
        let (abort, registration) = AbortHandle::new_pair();
        *current = Some(SignInAttempt { id, abort });
        Ok((SignInGuard { state: self, id }, registration))
    }

    /// Aborts the sign-in in progress and frees the slot.
    fn cancel(&self) {
        if let Some(attempt) = self.current().take() {
            attempt.abort.abort();
        }
    }
}

/// Holds the slot for one attempt until it ends. A cancelled attempt has
/// already given the slot up, so when it ends late it leaves a newer
/// attempt's claim alone.
struct SignInGuard<'a> {
    state: &'a AuthState,
    id: u64,
}

impl Drop for SignInGuard<'_> {
    fn drop(&mut self) {
        let mut current = self.state.current();
        if current
            .as_ref()
            .is_some_and(|attempt| attempt.id == self.id)
        {
            *current = None;
        }
    }
}

#[derive(Debug, Deserialize)]
struct DeviceCodeResponse {
    device_code: String,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
    interval: u64,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
    interval: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct ApiUser {
    id: u64,
    login: String,
    name: Option<String>,
    avatar_url: String,
}

#[derive(Debug, Deserialize)]
struct ApiOwner {
    login: String,
}

#[derive(Debug, Deserialize)]
struct ApiRepo {
    id: u64,
    owner: ApiOwner,
    name: String,
    full_name: String,
    private: bool,
    clone_url: String,
    default_branch: String,
    updated_at: String,
}

#[derive(Debug, Deserialize)]
struct ApiRunsResponse {
    workflow_runs: Vec<ApiWorkflowRun>,
}

#[derive(Debug, Deserialize)]
struct ApiPagesSite {
    html_url: String,
}

#[derive(Debug, Deserialize)]
struct ApiWorkflowRun {
    id: u64,
    name: Option<String>,
    workflow_id: u64,
    status: Option<String>,
    conclusion: Option<String>,
    run_started_at: Option<String>,
    updated_at: String,
    created_at: String,
    html_url: String,
}

enum PollAction {
    Complete(String),
    Wait(u64),
    Fail(String),
}

struct GitHubClient {
    http: reqwest::Client,
}

impl GitHubClient {
    fn new() -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .user_agent("Posto")
            .build()
            .map_err(err_str)?;
        Ok(Self { http })
    }

    async fn request_device_code(&self, client_id: &str) -> Result<DeviceCodeResponse, String> {
        let response = self
            .http
            .post(DEVICE_CODE_URL)
            .header("Accept", "application/json")
            .form(&[("client_id", client_id), ("scope", "repo")])
            .send()
            .await
            .map_err(err_str)?
            .error_for_status()
            .map_err(err_str)?;
        response.json().await.map_err(err_str)
    }

    async fn poll_access_token(
        &self,
        client_id: &str,
        device: &DeviceCodeResponse,
    ) -> Result<String, String> {
        let mut interval = device.interval.max(1);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(device.expires_in);
        loop {
            tokio::time::sleep(Duration::from_secs(interval)).await;
            if tokio::time::Instant::now() >= deadline {
                return Err("The GitHub sign-in code expired".to_string());
            }
            let response = self
                .http
                .post(ACCESS_TOKEN_URL)
                .header("Accept", "application/json")
                .form(&[
                    ("client_id", client_id),
                    ("device_code", device.device_code.as_str()),
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ])
                .send()
                .await
                .map_err(err_str)?
                .error_for_status()
                .map_err(err_str)?
                .json::<TokenResponse>()
                .await
                .map_err(err_str)?;
            match poll_action(response, interval) {
                PollAction::Complete(token) => return Ok(token),
                PollAction::Wait(next_interval) => interval = next_interval,
                PollAction::Fail(message) => return Err(message),
            }
        }
    }

    async fn user(&self, token: &str) -> Result<GitHubUser, String> {
        let user = self
            .api_get(&format!("{API_URL}/user"), token)
            .await?
            .json::<ApiUser>()
            .await
            .map_err(err_str)?;
        Ok(github_user(user))
    }

    async fn repos(&self, token: &str) -> Result<Vec<GitHubRepo>, String> {
        let mut repos = Vec::new();
        let mut page = 1;
        loop {
            let url = format!(
                "{API_URL}/user/repos?affiliation=owner,collaborator,organization_member&sort=updated&per_page=100&page={page}"
            );
            let batch = self
                .api_get(&url, token)
                .await?
                .json::<Vec<ApiRepo>>()
                .await
                .map_err(err_str)?;
            let done = batch.len() < 100;
            repos.extend(batch.into_iter().map(github_repo));
            if done {
                return Ok(repos);
            }
            page += 1;
        }
    }

    /// The most recent workflow runs for `owner/name` on `branch`, newest
    /// first. Pull-request runs are excluded so the ring tracks the branch's
    /// own deploy pipeline rather than CI on incoming PRs.
    async fn workflow_runs(
        &self,
        token: &str,
        owner: &str,
        name: &str,
        branch: &str,
    ) -> Result<Vec<WorkflowRun>, String> {
        let url = format!(
            "{API_URL}/repos/{owner}/{name}/actions/runs?branch={branch}&exclude_pull_requests=true&per_page=30"
        );
        let response = self
            .api_get(&url, token)
            .await?
            .json::<ApiRunsResponse>()
            .await
            .map_err(err_str)?;
        Ok(response
            .workflow_runs
            .into_iter()
            .map(workflow_run)
            .collect())
    }

    /// The configured public URL for a GitHub Pages site. A repository that
    /// does not use Pages returns 404, which is an expected absent fallback.
    async fn pages_url(
        &self,
        token: &str,
        owner: &str,
        name: &str,
    ) -> Result<Option<String>, String> {
        let url = format!("{API_URL}/repos/{owner}/{name}/pages");
        let response = self
            .http
            .get(url)
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", API_VERSION)
            .send()
            .await
            .map_err(err_str)?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let site = response
            .error_for_status()
            .map_err(err_str)?
            .json::<ApiPagesSite>()
            .await
            .map_err(err_str)?;
        Ok(Some(site.html_url))
    }

    async fn api_get(&self, url: &str, token: &str) -> Result<reqwest::Response, String> {
        self.http
            .get(url)
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", API_VERSION)
            .send()
            .await
            .map_err(err_str)?
            .error_for_status()
            .map_err(err_str)
    }
}

fn err_str(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn client_id() -> Result<&'static str, String> {
    option_env!("POSTO_GITHUB_CLIENT_ID")
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "GitHub sign-in is not configured for this build".to_string())
}

fn poll_action(response: TokenResponse, interval: u64) -> PollAction {
    if let Some(token) = response.access_token.filter(|token| !token.is_empty()) {
        return PollAction::Complete(token);
    }
    match response.error.as_deref() {
        Some("authorization_pending") => PollAction::Wait(response.interval.unwrap_or(interval)),
        Some("slow_down") => PollAction::Wait(response.interval.unwrap_or(interval) + 5),
        Some("expired_token") => PollAction::Fail("The GitHub sign-in code expired".to_string()),
        Some("access_denied") => PollAction::Fail("GitHub sign-in was cancelled".to_string()),
        Some("incorrect_device_code") => {
            PollAction::Fail("GitHub rejected the sign-in code".to_string())
        }
        Some(_) => PollAction::Fail(
            response
                .error_description
                .unwrap_or_else(|| "GitHub sign-in failed".to_string()),
        ),
        None => PollAction::Fail("GitHub returned an invalid sign-in response".to_string()),
    }
}

fn github_user(user: ApiUser) -> GitHubUser {
    let name = user
        .name
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| user.login.clone());
    GitHubUser {
        id: user.id,
        commit_email: format!("{}+{}@users.noreply.github.com", user.id, user.login),
        login: user.login,
        name,
        avatar_url: user.avatar_url,
    }
}

fn github_repo(repo: ApiRepo) -> GitHubRepo {
    GitHubRepo {
        id: repo.id,
        owner: repo.owner.login,
        name: repo.name,
        full_name: repo.full_name,
        private: repo.private,
        clone_url: repo.clone_url,
        default_branch: repo.default_branch,
        updated_at: repo.updated_at,
    }
}

fn workflow_run(run: ApiWorkflowRun) -> WorkflowRun {
    WorkflowRun {
        id: run.id,
        name: run
            .name
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "Workflow".to_string()),
        workflow_id: run.workflow_id,
        status: run.status.unwrap_or_else(|| "completed".to_string()),
        conclusion: run.conclusion,
        run_started_at: run.run_started_at,
        updated_at: run.updated_at,
        created_at: run.created_at,
        html_url: run.html_url,
    }
}

/// The stored session's OAuth token, for git over HTTPS on mobile.
pub(crate) fn stored_token() -> Result<String, String> {
    storage::load_session()?
        .map(|session| session.token)
        .ok_or_else(|| "Not signed in to GitHub".to_string())
}

#[cfg(feature = "mobile")]
pub(crate) fn stored_identity() -> Result<(String, String), String> {
    storage::load_session()?
        .map(|session| (session.user.name, session.user.commit_email))
        .ok_or_else(|| "Not signed in to GitHub".to_string())
}

/// The stored session, read from the credential store once per process.
/// Blocks on the credential store (which may prompt) the first time.
pub fn auth_status() -> Result<AuthStatus, String> {
    Ok(auth_status_from(storage::load_session()?))
}

/// Re-attempts a credential-store read after the user explicitly asks Posto
/// to retry a denied or failed request.
pub fn retry_auth_status() -> Result<AuthStatus, String> {
    Ok(auth_status_from(storage::reload_session()?))
}

fn auth_status_from(session: Option<StoredSession>) -> AuthStatus {
    AuthStatus {
        signed_in: session.is_some(),
        user: session.map(|session| session.user),
    }
}

/// Signs in with GitHub's device flow and stores the session. The public
/// code and verification URL go to `on_device_code` (the wrappers emit it as
/// `auth-device-code`); this resolves once the user has authorized it, or
/// fails when [`cancel_sign_in`] stops it.
pub async fn sign_in(
    backend: &Backend,
    on_device_code: impl Fn(DeviceAuthorization) + Send,
) -> Result<GitHubUser, String> {
    let (_guard, registration) = backend.auth().begin()?;
    let client_id = client_id()?;
    let github = GitHubClient::new()?;
    // Everything up to the session being stored can be cancelled.
    let authorize = async {
        let device = github.request_device_code(client_id).await?;
        on_device_code(DeviceAuthorization {
            user_code: device.user_code.clone(),
            verification_uri: device.verification_uri.clone(),
            expires_in: device.expires_in,
        });
        let token = github.poll_access_token(client_id, &device).await?;
        let user = github.user(&token).await?;
        Ok::<_, String>((token, user))
    };
    let (token, user) = Abortable::new(authorize, registration)
        .await
        .map_err(|_| "The GitHub sign-in was cancelled".to_string())??;
    let session = StoredSession {
        token,
        user: user.clone(),
    };
    blocking(move || storage::save_session(&session)).await?;
    Ok(user)
}

/// Stops the sign-in waiting on its device code, if there is one: its
/// [`sign_in`] call fails, and a new one can start at once.
pub fn cancel_sign_in(backend: &Backend) {
    backend.auth().cancel();
}

/// Forgets the stored session. Blocks on the credential store.
pub fn sign_out() -> Result<(), String> {
    storage::delete_session()
}

/// Every repository the signed-in user owns or collaborates on, most
/// recently updated first.
pub async fn list_user_repos() -> Result<Vec<GitHubRepo>, String> {
    let token = blocking(stored_token).await?;
    GitHubClient::new()?.repos(&token).await
}

/// Recent GitHub Actions runs for `owner/name` on `branch`, newest first.
/// Used by the desktop deployment ring; requires a stored session.
pub async fn list_workflow_runs(
    owner: String,
    name: String,
    branch: String,
) -> Result<Vec<WorkflowRun>, String> {
    let token = blocking(stored_token).await?;
    GitHubClient::new()?
        .workflow_runs(&token, &owner, &name, &branch)
        .await
}

/// Public URL configured for this repository's GitHub Pages site, when one
/// exists. Used only as a fallback when the local project has no site URL.
pub async fn github_pages_url(owner: String, name: String) -> Result<Option<String>, String> {
    let token = blocking(stored_token).await?;
    GitHubClient::new()?.pages_url(&token, &owner, &name).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token_response(error: Option<&str>, interval: Option<u64>) -> TokenResponse {
        TokenResponse {
            access_token: None,
            error: error.map(str::to_string),
            error_description: None,
            interval,
        }
    }

    #[test]
    fn profile_uses_github_noreply_identity_and_login_fallback() {
        let user = github_user(ApiUser {
            id: 42,
            login: "octocat".into(),
            name: Some("  ".into()),
            avatar_url: "https://example.com/avatar".into(),
        });
        assert_eq!(user.name, "octocat");
        assert_eq!(user.commit_email, "42+octocat@users.noreply.github.com");
    }

    #[test]
    fn github_client_id_is_configured() {
        assert_eq!(client_id().unwrap(), "Ov23li8hm9JvEhpLOaAc");
    }

    #[test]
    fn device_poll_honors_pending_interval_and_slow_down() {
        assert!(matches!(
            poll_action(token_response(Some("authorization_pending"), Some(7)), 5),
            PollAction::Wait(7)
        ));
        assert!(matches!(
            poll_action(token_response(Some("slow_down"), None), 5),
            PollAction::Wait(10)
        ));
    }

    #[test]
    fn cancelling_a_sign_in_aborts_it_and_frees_the_slot() {
        use futures_util::FutureExt;

        let state = AuthState::default();
        let (first, registration) = state.begin().unwrap();
        assert!(state.begin().is_err(), "one sign-in at a time");

        state.cancel();
        let poll = Abortable::new(std::future::pending::<()>(), registration);
        assert!(
            matches!(poll.now_or_never(), Some(Err(_))),
            "the poll stops"
        );

        // A retry right away; the cancelled attempt ending later leaves it be.
        let (second, _registration) = state.begin().unwrap();
        drop(first);
        assert!(state.begin().is_err());
        drop(second);
        assert!(state.begin().is_ok());
    }

    #[test]
    fn cancelling_without_a_sign_in_does_nothing() {
        let state = AuthState::default();
        state.cancel();
        assert!(state.begin().is_ok());
    }

    #[test]
    fn device_poll_maps_terminal_errors() {
        assert!(matches!(
            poll_action(token_response(Some("expired_token"), None), 5),
            PollAction::Fail(message) if message.contains("expired")
        ));
        assert!(matches!(
            poll_action(token_response(Some("access_denied"), None), 5),
            PollAction::Fail(message) if message.contains("cancelled")
        ));
    }
}
