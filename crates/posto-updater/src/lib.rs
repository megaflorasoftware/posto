//! Posto's updater: reads the release feed the Tauri builds poll, downloads
//! the package for this installation, checks its minisign signature, and
//! installs it. No UI and no async runtime of its own: every call blocks, so
//! the app runs them on a background thread.
//!
//! The flow matches the Tauri app's: one [`check`] per launch whose failures
//! stay quiet, then, if the user agrees, [`download`] and [`install`], then
//! [`relaunch`] when the user asks for it. On Windows [`install`] starts the
//! installer, which restarts Posto itself, and the app must quit right away.

mod download;
mod error;
mod install;
mod installation;
mod manifest;
mod relaunch;
mod signature;

use std::time::Duration;

pub use download::Download;
pub use error::{Error, Result};
pub use install::Installed;
pub use installation::{updater_arch, Installation};
pub use manifest::{parse_version, Manifest, PlatformEntry, Platforms};
pub use relaunch::relaunch;
pub use signature::verify_file;

/// The feed every Posto release since the Tauri builds has been read from
/// (`plugins.updater.endpoints` in `src-tauri/tauri.conf.json`).
pub const ENDPOINT: &str =
    "https://github.com/megaflorasoftware/posto/releases/latest/download/latest.json";

/// The minisign public key updates are signed with, base64 encoded as in
/// `src-tauri/tauri.conf.json`. Its secret half is the
/// `TAURI_SIGNING_PRIVATE_KEY` release secret.
pub const PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDkxMjY4RDQzQzFGQTE4QzgKUldUSUdQckJRNDBta1FVUFdiV2YzRWhza1owamUwMzZaaVNzOWlZYjEyU0l0Ym5pQUVrdVRsRGIK";

const USER_AGENT: &str = concat!("posto-updater/", env!("CARGO_PKG_VERSION"));

/// A newer release, found by [`check`].
#[derive(Debug, Clone)]
pub struct Update {
    /// The version on offer, without a leading `v`.
    pub version: String,
    /// The version that asked.
    pub current_version: String,
    /// Release notes from the feed, if any.
    pub notes: Option<String>,
    /// RFC 3339 publish time from the feed, if any.
    pub pub_date: Option<String>,
    /// The feed key the download came from, e.g. `darwin-aarch64-app`.
    pub platform_key: String,
    pub(crate) url: String,
    pub(crate) signature: String,
    pub(crate) installation: Installation,
}

/// Progress of a download: bytes so far, and the total when the server
/// sent one.
pub type Progress<'a> = &'a mut dyn FnMut(u64, Option<u64>);

/// Settings for one feed. [`Updater::new`] is Posto's real feed; tests and
/// tools point it elsewhere.
#[derive(Debug, Clone)]
pub struct Updater {
    endpoint: String,
    pubkey: String,
    installation: Option<Installation>,
    allow_http: bool,
    check_timeout: Duration,
}

impl Default for Updater {
    fn default() -> Self {
        Self::new()
    }
}

impl Updater {
    pub fn new() -> Self {
        Updater {
            endpoint: ENDPOINT.to_string(),
            pubkey: PUBKEY.to_string(),
            installation: None,
            allow_http: false,
            check_timeout: Duration::from_secs(30),
        }
    }

    /// Another feed and key.
    pub fn with_feed(endpoint: impl Into<String>, pubkey: impl Into<String>) -> Self {
        Updater {
            endpoint: endpoint.into(),
            pubkey: pubkey.into(),
            ..Self::new()
        }
    }

    /// Updates this installation instead of the detected one.
    pub fn installation(mut self, installation: Installation) -> Self {
        self.installation = Some(installation);
        self
    }

    /// Allows `http://` feeds and downloads. Only for local test servers:
    /// the signature still protects the file, but not the feed.
    pub fn allow_http(mut self, allow: bool) -> Self {
        self.allow_http = allow;
        self
    }

    fn resolve_installation(&self) -> Result<Installation> {
        match &self.installation {
            Some(installation) => Ok(installation.clone()),
            None => Installation::detect().ok_or(Error::NotInstalled),
        }
    }

    fn require_https(&self, url: &str) -> Result<()> {
        if url.starts_with("https://") || (self.allow_http && url.starts_with("http://")) {
            Ok(())
        } else {
            Err(Error::Insecure(url.to_string()))
        }
    }

    /// Reads the feed. `Ok(None)` when it offers nothing newer than
    /// `current_version` (or answers 204 No Content).
    pub fn check(&self, current_version: &str) -> Result<Option<Update>> {
        let current = parse_version(current_version)?;
        let installation = self.resolve_installation()?;
        self.require_https(&self.endpoint)?;

        let client = reqwest::blocking::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(self.check_timeout)
            .build()?;
        let response = client
            .get(&self.endpoint)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()?;
        let status = response.status();
        if status == reqwest::StatusCode::NO_CONTENT {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(Error::Status(status.as_u16()));
        }
        let manifest = Manifest::parse(&response.bytes()?)?;

        if manifest.version <= current {
            return Ok(None);
        }
        let (key, entry) = manifest.entry_for(&installation.platform_keys())?;
        self.require_https(&entry.url)?;
        Ok(Some(Update {
            version: manifest.version.to_string(),
            current_version: current.to_string(),
            notes: manifest.notes.clone(),
            pub_date: manifest.pub_date.clone(),
            platform_key: key.to_string(),
            url: entry.url.clone(),
            signature: entry.signature.clone(),
            installation,
        }))
    }

    /// Downloads the update to a temporary folder and verifies its
    /// signature. Only a verified [`Download`] comes back, so nothing can
    /// install an unverified file.
    pub fn download(&self, update: &Update, progress: Progress) -> Result<Download> {
        self.require_https(&update.url)?;
        download::download(update, &self.pubkey, progress)
    }

    /// Installs a verified download over the installation it was checked
    /// for. See [`Installed`] for what the app does next.
    pub fn install(&self, download: Download) -> Result<Installed> {
        install::install(download)
    }
}

/// [`Updater::check`] on Posto's feed.
pub fn check(current_version: &str) -> Result<Option<Update>> {
    Updater::new().check(current_version)
}

/// [`Updater::download`] with Posto's key.
pub fn download(update: &Update, progress: impl FnMut(u64, Option<u64>)) -> Result<Download> {
    let mut progress = progress;
    Updater::new().download(update, &mut progress)
}

/// [`Updater::install`].
pub fn install(download: Download) -> Result<Installed> {
    install::install(download)
}
