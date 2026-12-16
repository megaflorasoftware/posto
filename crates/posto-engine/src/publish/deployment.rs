//! GitHub sign-in and the deployment status of the open site's repository
//! (`apps/desktop/src/hooks/useDeployment.ts`).
//!
//! Sign-in and the GitHub calls read the keychain, so they stay in the app:
//! it calls `posto_backend::auth::*` and reports each result here. This holds
//! the state, says what to fetch and when, and works out the ring. Nothing
//! here touches the keychain or the network.

use posto_backend::auth::{AuthStatus, DeviceAuthorization, GitHubUser, WorkflowRun};
use posto_backend::git::GitHubSlug;
use posto_core::github::deployment::{
    compute_deployment_ring, DeploymentRing, DeploymentRun, DeploymentState,
};
use std::time::Duration;

/// How often to fetch runs while a repository is open and signed in.
pub const POLL_INTERVAL: Duration = Duration::from_secs(15);
/// How often to advance an in-progress ring between fetches.
pub const TICK_INTERVAL: Duration = Duration::from_secs(1);
/// When to look for the run a publish starts, after the publish.
pub const EXPECT_DELAYS: [Duration; 3] = [
    Duration::from_secs(3),
    Duration::from_secs(8),
    Duration::from_secs(15),
];

fn to_deployment_run(run: &WorkflowRun) -> DeploymentRun {
    DeploymentRun {
        workflow_id: run.workflow_id as i64,
        status: run.status.clone(),
        conclusion: run.conclusion.clone(),
        run_started_at: run.run_started_at.clone(),
        updated_at: run.updated_at.clone(),
        created_at: run.created_at.clone(),
    }
}

/// The runs to fetch: `posto_backend::auth::list_workflow_runs` with these.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunsRequest {
    pub owner: String,
    pub name: String,
    pub branch: String,
}

/// Looking for the run a publish started.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Expectation {
    token: u64,
    since_run_id: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct Deployment {
    pub signed_in: bool,
    pub user: Option<GitHubUser>,
    /// The device-flow code, while sign-in waits for the user.
    pub device: Option<DeviceAuthorization>,
    pub signing_in: bool,
    pub retrying_credential_access: bool,
    /// The keychain couldn't be read.
    pub credential_error: Option<String>,
    pub error: Option<String>,
    /// The GitHub repository behind the open site.
    pub slug: Option<GitHubSlug>,
    pub runs: Vec<WorkflowRun>,
    /// The GitHub Pages URL, for sites that declare no live URL.
    pub pages_url: Option<String>,
    pub drawer_open: bool,
    root: Option<String>,
    branch: Option<String>,
    /// Milliseconds since the epoch, as of the last fetch or tick.
    now_ms: f64,
    expectation: Option<Expectation>,
    next_token: u64,
}

impl Deployment {
    /// After `auth_status` at startup.
    pub fn auth_status_loaded(&mut self, status: Result<AuthStatus, String>) {
        match status {
            Ok(status) => {
                self.signed_in = status.signed_in;
                self.user = status.user;
            }
            Err(error) => {
                self.signed_in = false;
                self.credential_error = Some(error);
            }
        }
    }

    /// The code sign-in reports once GitHub issues it.
    pub fn device_code(&mut self, device: DeviceAuthorization) {
        self.device = Some(device);
    }

    pub fn begin_sign_in(&mut self) {
        self.error = None;
        self.credential_error = None;
        self.device = None;
        self.signing_in = true;
    }

    pub fn sign_in_finished(&mut self, result: Result<GitHubUser, String>) {
        match result {
            Ok(user) => {
                self.user = Some(user);
                self.signed_in = true;
            }
            Err(error) => self.error = Some(error),
        }
        self.signing_in = false;
        self.device = None;
    }

    pub fn begin_retry_credential_access(&mut self) {
        self.retrying_credential_access = true;
    }

    pub fn retry_credential_access_finished(&mut self, status: Result<AuthStatus, String>) {
        match status {
            Ok(status) => {
                self.signed_in = status.signed_in;
                self.user = status.user;
                self.credential_error = None;
            }
            Err(error) => {
                self.signed_in = false;
                self.credential_error = Some(error);
            }
        }
        self.retrying_credential_access = false;
    }

    pub fn begin_sign_out(&mut self) {
        self.error = None;
    }

    pub fn sign_out_finished(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.signed_in = false;
                self.user = None;
                self.slug = None;
                self.runs.clear();
                self.pages_url = None;
                self.device = None;
                self.credential_error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    /// Opens another site, or switches branch. Returns the root whose GitHub
    /// remote to resolve (`posto_backend::git::github_remote`), if any.
    pub fn set_site(&mut self, root: Option<&str>, branch: Option<&str>) -> Option<String> {
        let root_changed = self.root.as_deref() != root;
        self.branch = branch.map(str::to_string);
        if root_changed {
            self.root = root.map(str::to_string);
            self.expectation = None;
            self.slug = None;
            self.runs.clear();
            self.pages_url = None;
        }
        self.slug_wanted()
    }

    /// The root to resolve a repository for, when signed in.
    pub fn slug_wanted(&self) -> Option<String> {
        self.root.clone().filter(|_| self.signed_in)
    }

    /// After `github_remote` for `root`. Returns the repository whose Pages
    /// URL to look up (`github_pages_url`), if any.
    pub fn slug_loaded(&mut self, root: &str, slug: Option<GitHubSlug>) -> Option<GitHubSlug> {
        if self.root.as_deref() != Some(root) || !self.signed_in {
            return None;
        }
        if self.slug != slug {
            self.runs.clear();
            self.pages_url = None;
        }
        self.slug = slug;
        self.slug.clone()
    }

    pub fn pages_url_loaded(&mut self, slug: &GitHubSlug, url: Option<String>) {
        if self.slug.as_ref() == Some(slug) {
            self.pages_url = url;
        }
    }

    /// The runs to fetch now, and every [`POLL_INTERVAL`] while this returns
    /// some. The branch falls back to `main` when it's unknown.
    pub fn runs_request(&self) -> Option<RunsRequest> {
        let slug = self.slug.as_ref().filter(|_| self.signed_in)?;
        Some(RunsRequest {
            owner: slug.owner.clone(),
            name: slug.name.clone(),
            branch: self.branch.clone().unwrap_or_else(|| "main".to_string()),
        })
    }

    /// After a fetch. Results for a repository or branch no longer shown are
    /// dropped. Returns true when a run a publish was waiting for appeared.
    pub fn runs_loaded(
        &mut self,
        request: &RunsRequest,
        runs: Result<Vec<WorkflowRun>, String>,
        now_ms: f64,
    ) -> bool {
        if self.runs_request().as_ref() != Some(request) {
            return false;
        }
        match runs {
            Ok(runs) => {
                self.runs = runs;
                self.now_ms = now_ms;
                self.error = None;
                let found = self
                    .expectation
                    .as_ref()
                    .is_some_and(|expectation| match expectation.since_run_id {
                        None => !self.runs.is_empty(),
                        Some(since) => self.runs.iter().any(|run| run.id > since),
                    });
                if found {
                    self.expectation = None;
                }
                found
            }
            Err(error) => {
                self.error = Some(error);
                false
            }
        }
    }

    /// Advances an in-progress ring; call every [`TICK_INTERVAL`] while
    /// [`Self::running`].
    pub fn tick(&mut self, now_ms: f64) {
        self.now_ms = now_ms;
    }

    pub fn latest_run(&self) -> Option<&WorkflowRun> {
        self.runs.first()
    }

    /// The latest run hasn't finished.
    pub fn running(&self) -> bool {
        self.latest_run()
            .is_some_and(|run| run.status != "completed")
    }

    pub fn ring(&self) -> DeploymentRing {
        let runs: Vec<DeploymentRun> = self.runs.iter().map(to_deployment_run).collect();
        compute_deployment_ring(&runs, self.now_ms)
    }

    /// There's a run to render a ring for.
    pub fn has_ring(&self) -> bool {
        self.signed_in && self.slug.is_some() && self.latest_run().is_some()
    }

    pub fn actions_url(&self) -> Option<String> {
        self.slug
            .as_ref()
            .map(|slug| format!("https://github.com/{}/{}/actions", slug.owner, slug.name))
    }

    /// Where the device code is entered, to open in a browser.
    pub fn verification_url(&self) -> Option<&str> {
        self.device
            .as_ref()
            .map(|device| device.verification_uri.as_str())
    }

    /// After a publish: look for its run at each of [`EXPECT_DELAYS`],
    /// fetching only while [`Self::expecting`] the returned token. A newer
    /// expectation, or opening another site, replaces this one.
    pub fn expect_new_run(&mut self, since_run_id: Option<u64>) -> u64 {
        self.next_token += 1;
        self.expectation = Some(Expectation {
            token: self.next_token,
            since_run_id,
        });
        self.next_token
    }

    pub fn expecting(&self, token: u64) -> bool {
        self.expectation
            .as_ref()
            .is_some_and(|expectation| expectation.token == token)
    }

    /// The id of the newest run, to pass to [`Self::expect_new_run`].
    pub fn latest_run_id(&self) -> Option<u64> {
        self.latest_run().map(|run| run.id)
    }
}

/// The ring's color (`RING_COLOR` in `DeploymentControl.tsx`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RingColor {
    Blue,
    Gray,
    Teal,
    Red,
}

pub fn ring_color(state: DeploymentState) -> RingColor {
    match state {
        DeploymentState::Running => RingColor::Blue,
        DeploymentState::Success => RingColor::Teal,
        DeploymentState::Failure => RingColor::Red,
        DeploymentState::Queued | DeploymentState::Idle => RingColor::Gray,
    }
}

/// The header ring's tooltip, which is also its accessible description.
pub fn ring_tooltip(ring: &DeploymentRing) -> String {
    match ring.state {
        DeploymentState::Running => format!("Deploying\u{2026} {}%", js_round(ring.value)),
        DeploymentState::Queued => "Deployment queued".to_string(),
        DeploymentState::Success => "Deployed".to_string(),
        DeploymentState::Failure => "Deployment failed".to_string(),
        DeploymentState::Idle => CONTROL_LABEL.to_string(),
    }
}

/// The drawer's line under its large ring.
pub fn status_text(ring: &DeploymentRing) -> &'static str {
    match ring.state {
        DeploymentState::Running => "Deploying\u{2026}",
        DeploymentState::Queued => "Queued",
        DeploymentState::Success => "Deployed",
        DeploymentState::Failure => "Deployment failed",
        DeploymentState::Idle => "No recent deployments",
    }
}

/// The percentage inside the drawer's ring while a run is going.
pub fn ring_percent(ring: &DeploymentRing) -> String {
    format!("{}%", js_round(ring.value))
}

/// `Math.round`, which prints NaN as "NaN".
fn js_round(value: f64) -> String {
    if value.is_nan() {
        "NaN".to_string()
    } else {
        format!("{}", (value + 0.5).floor())
    }
}

/// What the drawer shows above its footer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawerBody {
    Status,
    /// Waiting for the device code, or for the user to enter it.
    Authorizing,
    SignIn,
}

impl Deployment {
    pub fn drawer_body(&self) -> DrawerBody {
        if self.signed_in {
            DrawerBody::Status
        } else if self.signing_in || self.device.is_some() {
            DrawerBody::Authorizing
        } else {
            DrawerBody::SignIn
        }
    }

    /// The live site: the project's own URL, else GitHub Pages'.
    pub fn live_site_url(&self, site_url: Option<&str>) -> Option<String> {
        site_url
            .map(str::to_string)
            .or_else(|| self.pages_url.clone())
    }
}

pub const CONTROL_LABEL: &str = "Deployment status";
pub const DRAWER_TITLE: &str = "Deployments";

#[cfg(test)]
mod tests {
    use super::*;

    fn run(id: u64, status: &str) -> WorkflowRun {
        WorkflowRun {
            id,
            name: "Deploy".to_string(),
            workflow_id: 7,
            status: status.to_string(),
            conclusion: (status == "completed").then(|| "success".to_string()),
            run_started_at: Some("2026-12-01T10:00:00Z".to_string()),
            updated_at: "2026-12-01T10:02:00Z".to_string(),
            created_at: "2026-12-01T10:00:00Z".to_string(),
            html_url: format!("https://github.com/o/r/actions/runs/{id}"),
        }
    }

    fn slug() -> GitHubSlug {
        GitHubSlug {
            owner: "o".to_string(),
            name: "r".to_string(),
        }
    }

    fn signed_in_at(root: &str, branch: Option<&str>) -> Deployment {
        let mut deployment = Deployment::default();
        deployment.auth_status_loaded(Ok(AuthStatus {
            signed_in: true,
            user: None,
        }));
        assert_eq!(
            deployment.set_site(Some(root), branch),
            Some(root.to_string())
        );
        assert_eq!(deployment.slug_loaded(root, Some(slug())), Some(slug()));
        deployment
    }

    #[test]
    fn polls_the_branch_and_falls_back_to_main() {
        let deployment = signed_in_at("/site", None);
        assert_eq!(
            deployment
                .runs_request()
                .map(|request| request.branch)
                .as_deref(),
            Some("main")
        );
        let deployment = signed_in_at("/site", Some("drafts"));
        assert_eq!(
            deployment
                .runs_request()
                .map(|request| request.branch)
                .as_deref(),
            Some("drafts")
        );
        assert_eq!(
            deployment.actions_url().as_deref(),
            Some("https://github.com/o/r/actions")
        );
    }

    #[test]
    fn signed_out_fetches_nothing() {
        let mut deployment = Deployment::default();
        assert_eq!(deployment.set_site(Some("/site"), None), None);
        assert_eq!(deployment.runs_request(), None);
        assert!(!deployment.has_ring());
        deployment.auth_status_loaded(Err("Keychain locked".to_string()));
        assert_eq!(
            deployment.credential_error.as_deref(),
            Some("Keychain locked")
        );
    }

    #[test]
    fn drops_runs_for_another_branch() {
        let mut deployment = signed_in_at("/site", None);
        let stale = deployment.runs_request().expect("request");
        deployment.set_site(Some("/site"), Some("drafts"));
        assert!(!deployment.runs_loaded(&stale, Ok(vec![run(1, "completed")]), 0.0));
        assert!(deployment.runs.is_empty());
    }

    #[test]
    fn a_running_run_ticks_and_a_finished_one_shows_done() {
        let mut deployment = signed_in_at("/site", None);
        let request = deployment.runs_request().expect("request");
        let start = 1_796_119_200_000.0;
        deployment.runs_loaded(&request, Ok(vec![run(2, "in_progress")]), start);
        assert!(deployment.running() && deployment.has_ring());
        let early = deployment.ring().value;
        deployment.tick(start + 60_000.0);
        assert!(deployment.ring().value > early);
        deployment.runs_loaded(&request, Ok(vec![run(2, "completed")]), start + 120_000.0);
        assert!(!deployment.running());
        assert!(deployment.ring().done && deployment.ring().success);
    }

    #[test]
    fn an_expected_run_stops_the_follow_up_fetches() {
        let mut deployment = signed_in_at("/site", None);
        let request = deployment.runs_request().expect("request");
        deployment.runs_loaded(&request, Ok(vec![run(5, "completed")]), 0.0);
        let token = deployment.expect_new_run(deployment.latest_run_id());
        assert!(deployment.expecting(token));
        assert!(!deployment.runs_loaded(&request, Ok(vec![run(5, "completed")]), 0.0));
        assert!(deployment.expecting(token));
        assert!(deployment.runs_loaded(
            &request,
            Ok(vec![run(6, "queued"), run(5, "completed")]),
            0.0
        ));
        assert!(!deployment.expecting(token));

        let token = deployment.expect_new_run(None);
        deployment.set_site(Some("/other"), None);
        assert!(!deployment.expecting(token));
    }

    #[test]
    fn words_and_colors_follow_the_ring() {
        let ring = |state, value| DeploymentRing {
            value,
            state,
            done: false,
            success: false,
        };
        assert_eq!(
            ring_tooltip(&ring(DeploymentState::Running, 42.5)),
            "Deploying\u{2026} 43%"
        );
        assert_eq!(
            ring_tooltip(&ring(DeploymentState::Running, f64::NAN)),
            "Deploying\u{2026} NaN%"
        );
        assert_eq!(
            ring_tooltip(&ring(DeploymentState::Idle, 0.0)),
            "Deployment status"
        );
        assert_eq!(
            status_text(&ring(DeploymentState::Idle, 0.0)),
            "No recent deployments"
        );
        assert_eq!(ring_percent(&ring(DeploymentState::Running, 9.4)), "9%");
        assert_eq!(ring_color(DeploymentState::Success), RingColor::Teal);
        assert_eq!(ring_color(DeploymentState::Queued), RingColor::Gray);
    }

    #[test]
    fn the_drawer_shows_sign_in_until_signed_in() {
        let mut deployment = Deployment::default();
        assert_eq!(deployment.drawer_body(), DrawerBody::SignIn);
        deployment.begin_sign_in();
        assert_eq!(deployment.drawer_body(), DrawerBody::Authorizing);
        deployment.sign_in_finished(Err("denied".to_string()));
        assert_eq!(deployment.drawer_body(), DrawerBody::SignIn);
        let deployment = signed_in_at("/site", None);
        assert_eq!(deployment.drawer_body(), DrawerBody::Status);
        assert_eq!(
            deployment.live_site_url(Some("https://example.com/")),
            Some("https://example.com/".to_string())
        );
    }

    #[test]
    fn signing_out_forgets_the_repository() {
        let mut deployment = signed_in_at("/site", None);
        deployment.sign_out_finished(Ok(()));
        assert!(!deployment.signed_in);
        assert_eq!(deployment.slug, None);
        assert_eq!(deployment.runs_request(), None);
    }
}
