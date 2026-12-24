//! Updater signatures, made the way tauri-cli 2.12.6 made them: minisign,
//! prehashed, a trusted comment with the file name and version, and the
//! signature file base64 encoded next to the file as `<file>.sig`.

use std::{
    fs::{self, File},
    io::BufReader,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{bail, Context, Result};
use base64::Engine;
use minisign::{KeyPair, PublicKeyBox, SecretKey, SecretKeyBox};

/// The secret key from `TAURI_SIGNING_PRIVATE_KEY` (the base64 text, or a
/// path to it) and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` (empty when unset,
/// as tauri-cli assumes in CI). `None` when no key is set.
pub fn key_from_env() -> Result<Option<SecretKey>> {
    let Ok(key) = std::env::var("TAURI_SIGNING_PRIVATE_KEY") else {
        return Ok(None);
    };
    let key = match Path::new(&key).is_file() {
        true => fs::read_to_string(&key).context("reading TAURI_SIGNING_PRIVATE_KEY")?,
        false => key,
    };
    let password = std::env::var("TAURI_SIGNING_PRIVATE_KEY_PASSWORD").unwrap_or_default();
    parse_key(&key, password)
        .context("TAURI_SIGNING_PRIVATE_KEY could not be read")
        .map(Some)
}

/// A base64 secret key, as tauri-cli stores them, decrypted with `password`.
pub fn parse_key(key: &str, password: String) -> Result<SecretKey> {
    let text = decode(key).context("the key is not base64 text")?;
    SecretKeyBox::from_string(&text)
        .and_then(|b| b.into_secret_key(Some(password)))
        .context("the key could not be decrypted")
}

/// Signs `path` and writes `<path>.sig`.
pub fn sign_file(key: &SecretKey, path: &Path, version: &str) -> Result<PathBuf> {
    let name = path
        .file_name()
        .context("not a file path")?
        .to_string_lossy()
        .into_owned();
    if name.contains(['\t', '\r', '\n']) || version.contains(['\t', '\r', '\n']) {
        bail!("{name} or {version} has a tab or newline, which the trusted comment can't hold");
    }
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let trusted = format!("timestamp:{timestamp}\tfile:{name}\tversion:{version}");
    let reader = BufReader::new(File::open(path)?);
    let signature = minisign::sign(
        None,
        key,
        reader,
        Some(&trusted),
        Some("signature from tauri secret key"),
    )
    .with_context(|| format!("signing {name}"))?;
    let sig_path = path.with_file_name(format!("{name}.sig"));
    fs::write(&sig_path, encode(signature.to_string().as_bytes()))?;
    Ok(sig_path)
}

/// A throwaway key pair for unsigned CI builds and tests: the secret half
/// (encrypted with an empty password, like tauri-cli's keys without one) to
/// `path`, the public half to `path.pub`, both base64 encoded.
pub fn generate(path: &Path) -> Result<()> {
    let KeyPair { pk, sk } =
        KeyPair::generate_encrypted_keypair(Some(String::new())).context("generating a key")?;
    let public: PublicKeyBox = pk.to_box()?;
    fs::write(path, encode(sk.to_box(None)?.to_string().as_bytes()))?;
    fs::write(
        path.with_extension("pub"),
        encode(public.to_string().as_bytes()),
    )?;
    Ok(())
}

fn encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn decode(text: &str) -> Result<String> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(text.trim())?;
    Ok(String::from_utf8(bytes)?)
}
