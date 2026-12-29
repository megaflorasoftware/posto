//! How git authenticates and signs. The desktop build uses the user's own git
//! setup; the `mobile` feature uses the stored GitHub session.

use git2::{Cred, CredentialType, RemoteCallbacks, Repository, Signature};
use std::path::PathBuf;

/// Platform seam for network authentication. Shared git code never branches
/// on the platform; it takes whatever `platform_creds()` hands it.
/// `attempt` counts prior tries within one operation, letting a provider
/// walk through multiple candidates (agent, then key files, …).
pub trait CredentialProvider {
    fn credential(
        &self,
        config: &git2::Config,
        url: &str,
        username_from_url: Option<&str>,
        allowed: CredentialType,
        attempt: usize,
    ) -> Result<Cred, git2::Error>;
}

#[cfg_attr(feature = "mobile", allow(dead_code))]
/// Desktop: defer to the user's own git setup — the configured credential
/// helpers (osxkeychain, manager, gh, …) for HTTPS; for ssh remotes the
/// ssh-agent first, then the default key files OpenSSH would try (the agent
/// is often empty on macOS, where CLI git loads ~/.ssh keys directly).
pub struct DesktopCreds;

#[cfg_attr(feature = "mobile", allow(dead_code))]
/// Default OpenSSH identity files, in OpenSSH's own preference order.
fn default_ssh_keys() -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    ["id_ed25519", "id_ecdsa", "id_rsa"]
        .iter()
        .map(|name| home.join(".ssh").join(name))
        .filter(|p| p.exists())
        .collect()
}

impl CredentialProvider for DesktopCreds {
    fn credential(
        &self,
        config: &git2::Config,
        url: &str,
        username_from_url: Option<&str>,
        allowed: CredentialType,
        attempt: usize,
    ) -> Result<Cred, git2::Error> {
        if allowed.contains(CredentialType::SSH_KEY) {
            let username = username_from_url.unwrap_or("git");
            if attempt == 0 {
                return Cred::ssh_key_from_agent(username);
            }
            let keys = default_ssh_keys();
            if let Some(key) = keys.get(attempt - 1) {
                let public = key.with_extension("pub");
                return Cred::ssh_key(username, public.exists().then_some(&public), key, None);
            }
            return Err(git2::Error::from_str(
                "ssh authentication failed — add your key to the ssh-agent, or switch the remote to HTTPS",
            ));
        }
        if allowed.contains(CredentialType::USER_PASS_PLAINTEXT) {
            let mut helper = git2::CredentialHelper::new(url);
            helper.config(config);
            if let Some(username) = username_from_url {
                helper.username(Some(username));
            }
            if let Some((username, password)) = helper.execute() {
                return Cred::userpass_plaintext(&username, &password);
            }
            return Err(git2::Error::from_str(
                "no stored credentials for this remote — sign in with your git credential helper",
            ));
        }
        if allowed.contains(CredentialType::DEFAULT) {
            return Cred::default();
        }
        Err(git2::Error::from_str("no supported authentication method"))
    }
}

#[cfg(feature = "mobile")]
pub struct MobileCreds;

#[cfg(feature = "mobile")]
impl CredentialProvider for MobileCreds {
    fn credential(
        &self,
        _config: &git2::Config,
        _url: &str,
        _username_from_url: Option<&str>,
        allowed: CredentialType,
        _attempt: usize,
    ) -> Result<Cred, git2::Error> {
        if !allowed.contains(CredentialType::USER_PASS_PLAINTEXT) {
            return Err(git2::Error::from_str(
                "mobile repositories must use a GitHub HTTPS remote",
            ));
        }
        let token = crate::auth::stored_token().map_err(|error| git2::Error::from_str(&error))?;
        Cred::userpass_plaintext("x-access-token", &token)
    }
}

#[cfg(not(feature = "mobile"))]
pub fn platform_signature(repo: &Repository) -> Result<Signature<'static>, String> {
    repo.signature()
        .map_err(|_| "Set your git identity (user.name and user.email) first".to_string())
}

#[cfg(feature = "mobile")]
pub fn platform_signature(_repo: &Repository) -> Result<Signature<'static>, String> {
    let (name, email) = crate::auth::stored_identity()?;
    Signature::now(&name, &email).map_err(|error| error.to_string())
}

#[cfg(not(feature = "mobile"))]
pub fn platform_creds() -> impl CredentialProvider {
    DesktopCreds
}

#[cfg(feature = "mobile")]
pub fn platform_creds() -> impl CredentialProvider {
    MobileCreds
}

/// The configuration that says what to ask for credentials. A folder can come with a `.git`
/// of its own, whose helpers would be any program, so the repository's counts once the site
/// that was opened is trusted.
pub fn credential_config(
    repo: &Repository,
    opened: &std::path::Path,
) -> Result<git2::Config, git2::Error> {
    #[cfg(feature = "desktop")]
    if !crate::trust::is_known(opened) {
        return git2::Config::open_default();
    }
    #[cfg(not(feature = "desktop"))]
    let _ = opened;
    repo.config()
}

/// How many candidate credentials one operation may offer before giving up.
/// The cap matters: libgit2 re-asks the callback after every rejected
/// credential, and a provider that keeps returning the same bad answer
/// would loop forever.
const MAX_ATTEMPTS: usize = 6;

/// Remote callbacks wired to a credential provider.
pub fn remote_callbacks<'a>(
    config: git2::Config,
    provider: impl CredentialProvider + 'a,
) -> RemoteCallbacks<'a> {
    let mut callbacks = RemoteCallbacks::new();
    let mut attempts = 0;
    callbacks.credentials(move |url, username_from_url, allowed| {
        if attempts >= MAX_ATTEMPTS {
            return Err(git2::Error::from_str(
                "authentication failed — check your git credentials for this remote",
            ));
        }
        attempts += 1;
        provider.credential(&config, url, username_from_url, allowed, attempts - 1)
    });
    callbacks
}

#[cfg(all(test, feature = "desktop"))]
mod tests {
    use crate::git::Client;
    use crate::paths::PathExt as _;
    use crate::{trust, AppDirs, Backend};

    #[test]
    fn a_repository_only_names_helpers_once_its_site_is_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let backend = Backend::new(AppDirs::in_root(&dir.path().join("app")));
        let repository = |path: &str| {
            let path = dir.path().join(path);
            let repo = git2::Repository::init(&path).unwrap();
            let mut config = repo.config().unwrap();
            config.set_str("credential.helper", "!of-the-site").unwrap();
            path.to_text()
        };
        let asks_site = |opened: &str| {
            let client = Client::open(opened).unwrap();
            let config = super::credential_config(&client.repo, &client.opened).unwrap();
            let mut names = config.entries(Some("credential.helper")).unwrap();
            let mut found = false;
            while let Some(entry) = names.next() {
                found |= entry
                    .unwrap()
                    .value()
                    .is_ok_and(|value| value == "!of-the-site");
            }
            found
        };
        let (good, evil) = (repository("sites/good"), repository("sites/evil"));
        let site = format!("{good}/site");
        std::fs::create_dir(&site).unwrap();
        assert!(!asks_site(&good) && !asks_site(&site) && !asks_site(&evil));

        // Only a site in a folder of the repository was opened.
        trust::trust(&backend, &site, &site).unwrap();
        assert!(trust::is_trusted(&backend, &site));
        assert!(asks_site(&site));

        // One that says it's all of a trusted folder.
        let sites = dir.path().join("sites").to_text();
        crate::settings::add_trusted_roots(&backend, [sites.clone()]).unwrap();
        assert!(trust::is_trusted(&backend, &sites));
        let config = git2::Repository::open(&evil).unwrap().config();
        config.unwrap().set_str("core.worktree", "../..").unwrap();
        assert!(!trust::is_trusted(&backend, &evil));
        assert!(!asks_site(&evil));
    }
}
