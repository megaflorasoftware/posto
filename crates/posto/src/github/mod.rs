//! The GitHub session every window shares, and the screens that sign in to
//! it. The connections and deployments sidebars show them; see
//! `DeploymentDrawer.tsx`.
//!
//! The screens only read a [`GitHub`] entity, and the entity reaches the
//! credential store only through [`AuthCalls`], so either can be tried with
//! made-up state: see [`fake`].

mod account;
#[cfg(any(debug_assertions, feature = "driver"))]
pub mod fake;

pub use account::{Account, SignInPanel};

use crate::backend::run;
use gpui_kit::{App, AppContext as _, ClipboardItem, Context, Entity, Global, Task};
use posto_backend::auth::{self, AuthStatus, DeviceAuthorization, GitHubUser};
use posto_engine::github_session::{AccountScreen, GitHubSession};
use std::rc::Rc;

/// What the session asks of GitHub and the credential store.
pub trait AuthCalls {
    fn status(&self, cx: &App) -> Task<Result<AuthStatus, String>>;
    /// Reads the store again after the user agreed to approve its prompt.
    fn retry_status(&self, cx: &App) -> Task<Result<AuthStatus, String>>;
    /// Signs in with the device flow, sending the code once GitHub issues it.
    fn sign_in(
        &self,
        device: async_channel::Sender<DeviceAuthorization>,
        cx: &App,
    ) -> Task<Result<GitHubUser, String>>;
    fn sign_out(&self, cx: &App) -> Task<Result<(), String>>;
}

/// The real thing: `posto_backend::auth`.
struct Backend;

impl AuthCalls for Backend {
    fn status(&self, cx: &App) -> Task<Result<AuthStatus, String>> {
        run(cx, |_| auth::auth_status())
    }

    fn retry_status(&self, cx: &App) -> Task<Result<AuthStatus, String>> {
        run(cx, |_| auth::retry_auth_status())
    }

    fn sign_in(
        &self,
        device: async_channel::Sender<DeviceAuthorization>,
        cx: &App,
    ) -> Task<Result<GitHubUser, String>> {
        let backend = crate::backend::backend(cx);
        // Waiting for the user can take minutes, so this waits on the
        // backend's runtime instead of holding one of GPUI's threads.
        let signed_in = posto_backend::runtime::spawn(async move {
            auth::sign_in(&backend, move |code| {
                device.try_send(code).ok();
            })
            .await
        });
        cx.background_executor().spawn(async move {
            signed_in
                .await
                .unwrap_or_else(|error| Err(format!("The GitHub sign-in stopped: {error}")))
        })
    }

    fn sign_out(&self, cx: &App) -> Task<Result<(), String>> {
        run(cx, |_| auth::sign_out())
    }
}

/// The app's GitHub session.
pub struct GitHub {
    state: GitHubSession,
    calls: Rc<dyn AuthCalls>,
    /// Whether the stored session has been asked for.
    loaded: bool,
    /// The code was just copied.
    copied: bool,
}

struct GlobalGitHub(Entity<GitHub>);

impl Global for GlobalGitHub {}

/// The session, which reads the stored one the first time it's asked for.
/// Reading may show the system's credential prompt. A build for the UI driver
/// never reads it.
pub fn session(cx: &mut App) -> Entity<GitHub> {
    if let Some(github) = cx.try_global::<GlobalGitHub>() {
        return github.0.clone();
    }
    let calls = calls();
    let github = cx.new(|_| GitHub::new(calls));
    cx.set_global(GlobalGitHub(github.clone()));
    github.update(cx, GitHub::load);
    github
}

fn calls() -> Rc<dyn AuthCalls> {
    #[cfg(any(debug_assertions, feature = "driver"))]
    if let Some(fake) = fake::from_env() {
        return Rc::new(fake);
    }
    Rc::new(Backend)
}

impl GitHub {
    pub fn new(calls: Rc<dyn AuthCalls>) -> Self {
        Self {
            state: GitHubSession::default(),
            calls,
            loaded: false,
            copied: false,
        }
    }

    pub fn state(&self) -> &GitHubSession {
        &self.state
    }

    pub fn screen(&self) -> AccountScreen {
        self.state.screen()
    }

    pub fn signed_in(&self) -> bool {
        self.state.signed_in
    }

    /// Whether the device code was copied a moment ago.
    pub fn copied(&self) -> bool {
        self.copied
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.loaded, true) {
            return;
        }
        let status = self.calls.status(cx);
        self.spawn(cx, async move |this, cx| {
            let status = status.await;
            this.update(cx, |this, cx| {
                this.state.status_loaded(status);
                cx.notify();
            })
            .ok();
        });
    }

    pub fn sign_in(&mut self, cx: &mut Context<Self>) {
        if self.state.signing_in {
            return;
        }
        self.state.sign_in_started();
        cx.notify();
        let (sender, codes) = async_channel::unbounded();
        let signed_in = self.calls.sign_in(sender, cx);
        self.spawn(cx, async move |this, cx| {
            while let Ok(code) = codes.recv().await {
                let shown = this.update(cx, |this, cx| {
                    this.state.device_code(code);
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
        });
        self.spawn(cx, async move |this, cx| {
            let result = signed_in.await;
            this.update(cx, |this, cx| {
                this.state.sign_in_finished(result);
                cx.notify();
            })
            .ok();
        });
    }

    pub fn retry_credential_access(&mut self, cx: &mut Context<Self>) {
        if self.state.retrying_credential_access {
            return;
        }
        self.state.retry_started();
        cx.notify();
        let status = self.calls.retry_status(cx);
        self.spawn(cx, async move |this, cx| {
            let status = status.await;
            this.update(cx, |this, cx| {
                this.state.retry_finished(status);
                cx.notify();
            })
            .ok();
        });
    }

    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        self.state.sign_out_started();
        cx.notify();
        let signed_out = self.calls.sign_out(cx);
        self.spawn(cx, async move |this, cx| {
            let result = signed_out.await;
            this.update(cx, |this, cx| {
                this.state.sign_out_finished(result);
                cx.notify();
            })
            .ok();
        });
    }

    /// Opens the page that takes the code, in the browser.
    pub fn open_verification(this: &Entity<Self>, cx: &mut App) {
        let device = this.read(cx).state.device.clone();
        if let Some(device) = device {
            cx.open_url(&device.verification_uri);
        }
    }

    /// Copies the code, and shows that it did for a moment.
    pub fn copy_code(&mut self, cx: &mut Context<Self>) {
        let Some(device) = &self.state.device else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(device.user_code.clone()));
        self.copied = true;
        cx.notify();
        self.spawn(cx, async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1500))
                .await;
            this.update(cx, |this, cx| {
                this.copied = false;
                cx.notify();
            })
            .ok();
        });
    }

    /// The session lasts as long as the app, so its work runs to the end.
    fn spawn(
        &mut self,
        cx: &mut Context<Self>,
        work: impl AsyncFnOnce(gpui_kit::WeakEntity<Self>, &mut gpui_kit::AsyncApp) + 'static,
    ) {
        cx.spawn(work).detach();
    }
}
