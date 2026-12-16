//! The GitHub sign-in as the interface sees it: whether there is a session,
//! the device code while signing in, and what went wrong. Ported from the
//! sign-in half of `useDeployment.ts`; each method is one of its callbacks
//! or the settling of the call that callback made.

use posto_backend::auth::{AuthStatus, DeviceAuthorization, GitHubUser};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GitHubSession {
    pub signed_in: bool,
    pub user: Option<GitHubUser>,
    /// The pending device-flow code, while sign-in is in progress.
    pub device: Option<DeviceAuthorization>,
    pub signing_in: bool,
    pub retrying_credential_access: bool,
    /// The credential store refused or failed to read the saved session.
    pub credential_error: Option<String>,
    /// The last sign-in or sign-out failure.
    pub error: Option<String>,
}

/// Which of the sign-in screens to show.
#[derive(Clone, Debug, PartialEq)]
pub enum AccountScreen {
    /// "Connect GitHub".
    SignIn,
    /// Waiting for GitHub to issue a code.
    RequestingCode,
    /// The code to enter on GitHub.
    EnterCode(DeviceAuthorization),
    SignedIn(Option<GitHubUser>),
}

impl GitHubSession {
    /// The stored session was read (or could not be).
    pub fn status_loaded(&mut self, status: Result<AuthStatus, String>) {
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

    pub fn sign_in_started(&mut self) {
        self.error = None;
        self.credential_error = None;
        self.device = None;
        self.signing_in = true;
    }

    pub fn device_code(&mut self, device: DeviceAuthorization) {
        // A code that arrives after the sign-in settled belongs to nothing.
        if self.signing_in {
            self.device = Some(device);
        }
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

    pub fn retry_started(&mut self) {
        self.retrying_credential_access = true;
    }

    pub fn retry_finished(&mut self, status: Result<AuthStatus, String>) {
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

    pub fn sign_out_started(&mut self) {
        self.error = None;
    }

    pub fn sign_out_finished(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.signed_in = false;
                self.user = None;
                self.device = None;
                self.credential_error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    /// Mirrors the drawer's choice between `Status`, `Authorizing` and
    /// `SignIn`.
    pub fn screen(&self) -> AccountScreen {
        if self.signed_in {
            AccountScreen::SignedIn(self.user.clone())
        } else if let Some(device) = &self.device {
            AccountScreen::EnterCode(device.clone())
        } else if self.signing_in {
            AccountScreen::RequestingCode
        } else {
            AccountScreen::SignIn
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user() -> GitHubUser {
        GitHubUser {
            id: 1,
            login: "octocat".into(),
            name: "The Octocat".into(),
            avatar_url: "https://example.com/a.png".into(),
            commit_email: "1+octocat@users.noreply.github.com".into(),
        }
    }

    fn device() -> DeviceAuthorization {
        DeviceAuthorization {
            user_code: "ABCD-1234".into(),
            verification_uri: "https://github.com/login/device".into(),
            expires_in: 900,
        }
    }

    #[test]
    fn signs_in_through_the_device_code() {
        let mut session = GitHubSession::default();
        session.status_loaded(Ok(AuthStatus {
            signed_in: false,
            user: None,
        }));
        assert_eq!(session.screen(), AccountScreen::SignIn);

        session.sign_in_started();
        assert_eq!(session.screen(), AccountScreen::RequestingCode);
        session.device_code(device());
        assert_eq!(session.screen(), AccountScreen::EnterCode(device()));

        session.sign_in_finished(Ok(user()));
        assert_eq!(session.screen(), AccountScreen::SignedIn(Some(user())));
        assert_eq!(session.device, None);
        assert!(!session.signing_in);
    }

    #[test]
    fn a_failed_sign_in_returns_to_the_start_with_its_error() {
        let mut session = GitHubSession::default();
        session.sign_in_started();
        session.device_code(device());
        session.sign_in_finished(Err("The GitHub sign-in was cancelled".into()));
        assert_eq!(session.screen(), AccountScreen::SignIn);
        assert_eq!(
            session.error.as_deref(),
            Some("The GitHub sign-in was cancelled")
        );
        // Starting over clears it.
        session.sign_in_started();
        assert_eq!(session.error, None);
    }

    #[test]
    fn a_late_device_code_is_ignored() {
        let mut session = GitHubSession::default();
        session.device_code(device());
        assert_eq!(session.device, None);
    }

    #[test]
    fn a_refused_credential_read_can_be_retried() {
        let mut session = GitHubSession::default();
        session.status_loaded(Err("User canceled the operation.".into()));
        assert!(!session.signed_in);
        assert_eq!(
            session.credential_error.as_deref(),
            Some("User canceled the operation.")
        );

        session.retry_started();
        assert!(session.retrying_credential_access);
        session.retry_finished(Err("Still no".into()));
        assert_eq!(session.credential_error.as_deref(), Some("Still no"));
        assert!(!session.retrying_credential_access);

        session.retry_started();
        session.retry_finished(Ok(AuthStatus {
            signed_in: true,
            user: Some(user()),
        }));
        assert_eq!(session.credential_error, None);
        assert_eq!(session.screen(), AccountScreen::SignedIn(Some(user())));
    }

    #[test]
    fn signing_in_clears_a_credential_error() {
        let mut session = GitHubSession::default();
        session.status_loaded(Err("denied".into()));
        session.sign_in_started();
        assert_eq!(session.credential_error, None);
    }

    #[test]
    fn signs_out_or_keeps_the_session_on_failure() {
        let mut session = GitHubSession::default();
        session.status_loaded(Ok(AuthStatus {
            signed_in: true,
            user: Some(user()),
        }));
        session.sign_out_started();
        session.sign_out_finished(Err("keychain locked".into()));
        assert!(session.signed_in);
        assert_eq!(session.error.as_deref(), Some("keychain locked"));

        session.sign_out_started();
        assert_eq!(session.error, None);
        session.sign_out_finished(Ok(()));
        assert_eq!(session.screen(), AccountScreen::SignIn);
        assert_eq!(session.user, None);
    }
}
