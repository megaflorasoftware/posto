//! A made-up GitHub session for trying the sign-in screens without the
//! credential store or GitHub. Debug and driver builds only:
//!
//! `POSTO_FAKE_GITHUB=signed-out|signed-in|credential-error` sets where it
//! starts. Signing in shows a code after two seconds and succeeds six
//! seconds later; approving access after a credential error signs in.

use super::AuthCalls;
use gpui_kit::{App, Task};
use posto_backend::auth::{AuthStatus, DeviceAuthorization, GitHubUser};
use std::time::Duration;

pub struct FakeAuth {
    start: Start,
}

#[derive(Clone, Copy)]
enum Start {
    SignedOut,
    SignedIn,
    CredentialError,
}

/// A driver build always gets one, so trying the app never reads the keychain.
pub fn from_env() -> Option<FakeAuth> {
    let start = match std::env::var("POSTO_FAKE_GITHUB") {
        Err(_) if !cfg!(feature = "driver") => return None,
        start => start.unwrap_or_default(),
    };
    let start = match start.as_str() {
        "signed-in" => Start::SignedIn,
        "credential-error" => Start::CredentialError,
        _ => Start::SignedOut,
    };
    Some(FakeAuth { start })
}

fn user() -> GitHubUser {
    GitHubUser {
        id: 1,
        login: "octocat".into(),
        name: "The Octocat".into(),
        avatar_url: String::new(),
        commit_email: "1+octocat@users.noreply.github.com".into(),
    }
}

fn signed_in() -> AuthStatus {
    AuthStatus {
        signed_in: true,
        user: Some(user()),
    }
}

fn after<T: Send + 'static>(
    delay: Duration,
    cx: &App,
    value: impl FnOnce() -> T + Send + 'static,
) -> Task<T> {
    let executor = cx.background_executor().clone();
    cx.background_executor().spawn(async move {
        executor.timer(delay).await;
        value()
    })
}

impl AuthCalls for FakeAuth {
    fn status(&self, cx: &App) -> Task<Result<AuthStatus, String>> {
        let start = self.start;
        after(Duration::from_millis(300), cx, move || match start {
            Start::SignedOut => Ok(AuthStatus {
                signed_in: false,
                user: None,
            }),
            Start::SignedIn => Ok(signed_in()),
            Start::CredentialError => Err("User canceled the operation.".to_string()),
        })
    }

    fn retry_status(&self, cx: &App) -> Task<Result<AuthStatus, String>> {
        after(Duration::from_secs(1), cx, || Ok(signed_in()))
    }

    fn sign_in(
        &self,
        device: async_channel::Sender<DeviceAuthorization>,
        cx: &App,
    ) -> Task<Result<GitHubUser, String>> {
        let executor = cx.background_executor().clone();
        cx.background_executor().spawn(async move {
            executor.timer(Duration::from_secs(2)).await;
            device
                .try_send(DeviceAuthorization {
                    user_code: "WDJB-MJHT".into(),
                    verification_uri: "https://github.com/login/device".into(),
                    expires_in: 900,
                })
                .ok();
            executor.timer(Duration::from_secs(6)).await;
            Ok(user())
        })
    }

    fn sign_out(&self, cx: &App) -> Task<Result<(), String>> {
        after(Duration::from_millis(300), cx, || Ok(()))
    }
}
