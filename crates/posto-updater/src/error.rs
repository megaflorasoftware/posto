use std::io;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The app is not running from an installed package (for example a
    /// `cargo run` build), so there is nothing the updater could replace.
    #[error("Posto is not running from an installed package")]
    NotInstalled,
    #[error("the update server could not be reached: {0}")]
    Network(String),
    #[error("the update server answered with status {0}")]
    Status(u16),
    #[error("the update feed is not valid: {0}")]
    Manifest(String),
    #[error("{0} is not a valid version")]
    Version(String),
    /// The feed has a newer version, but nothing for this platform under any
    /// of the listed keys.
    #[error("the update has no download for {}", .0.join(" or "))]
    NoPlatform(Vec<String>),
    #[error("refusing to download an update over plain HTTP: {0}")]
    Insecure(String),
    #[error("the download stopped after {received} of {expected} bytes")]
    Incomplete { received: u64, expected: u64 },
    /// The download does not match its signature, or the signature is not
    /// from Posto's key. Nothing was installed.
    #[error("the update's signature is not valid: {0}")]
    Signature(String),
    #[error("the update could not be installed: {0}")]
    Install(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl From<reqwest::Error> for Error {
    fn from(err: reqwest::Error) -> Self {
        Error::Network(err.to_string())
    }
}
