//! Assembling `latest.json` from what each build produced, checking every
//! file it names before writing it.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::release::RELEASE_KEYS;

/// What one build wrote next to its files: `platforms-<target>.json`.
#[derive(Debug, Serialize, Deserialize)]
pub struct Fragment {
    pub target: String,
    pub version: String,
    /// Feed key -> file name in the same folder.
    pub platforms: BTreeMap<String, String>,
}

pub struct Options<'a> {
    pub dir: &'a Path,
    pub version: &'a str,
    pub base_url: &'a str,
    pub notes: Option<String>,
    pub pub_date: Option<String>,
    pub pubkey: &'a str,
    /// Require every key of the 0.10 feed (a real release).
    pub complete: bool,
}

pub fn write(options: &Options, out: &Path) -> Result<()> {
    let json = build(options)?;
    fs::write(out, serde_json::to_string_pretty(&json)? + "\n")?;
    Ok(())
}

pub fn build(options: &Options) -> Result<serde_json::Value> {
    let mut fragments: Vec<PathBuf> = fs::read_dir(options.dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with("platforms-") && name.ends_with(".json")
        })
        .collect();
    fragments.sort();
    if fragments.is_empty() {
        bail!("no platforms-*.json in {}", options.dir.display());
    }

    let mut platforms = BTreeMap::new();
    for path in &fragments {
        let fragment: Fragment = serde_json::from_slice(&fs::read(path)?)
            .with_context(|| format!("reading {}", path.display()))?;
        if fragment.version != options.version {
            bail!(
                "{} was built for {}, not {}",
                path.display(),
                fragment.version,
                options.version
            );
        }
        for (key, file) in fragment.platforms {
            let entry = entry(options, &file)?;
            if platforms.insert(key.clone(), entry).is_some() {
                bail!("two builds published {key}");
            }
        }
    }

    if options.complete {
        let missing: Vec<&str> = RELEASE_KEYS
            .iter()
            .copied()
            .filter(|k| !platforms.contains_key(*k))
            .collect();
        if !missing.is_empty() {
            bail!("the feed would have no download for {}", missing.join(", "));
        }
    }

    let pub_date = match &options.pub_date {
        Some(date) => date.clone(),
        None => humantime::format_rfc3339_seconds(std::time::SystemTime::now()).to_string(),
    };
    Ok(serde_json::json!({
        "version": options.version,
        "notes": options.notes.clone().unwrap_or_default(),
        "pub_date": pub_date,
        "platforms": platforms,
    }))
}

/// The feed entry for one file, after checking that the file is there and
/// that its signature verifies with the key installs trust, for this
/// version. A feed naming a file that fails here would make every client
/// refuse the update, so the release stops instead.
fn entry(options: &Options, file: &str) -> Result<serde_json::Value> {
    if file.contains(['/', '\\']) {
        bail!("{file} is not a plain file name");
    }
    let path = options.dir.join(file);
    let sig_path = options.dir.join(format!("{file}.sig"));
    let signature = fs::read_to_string(&sig_path)
        .with_context(|| format!("{file} has no signature ({})", sig_path.display()))?;
    let signature = signature.trim().to_string();
    let signed = posto_updater::verify_file(&path, &signature, options.pubkey)
        .with_context(|| format!("{file} does not verify"))?;
    if let Some(signed) = signed {
        if signed != options.version {
            bail!("{file} was signed for {signed}, not {}", options.version);
        }
    }
    Ok(serde_json::json!({
        "signature": signature,
        "url": format!("{}/{file}", options.base_url.trim_end_matches('/')),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sign;

    /// A release folder with one signed macOS archive, signed by a key made
    /// for the test.
    fn release(version: &str) -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let key_path = dir.path().join("key");
        sign::generate(&key_path).unwrap();
        let secret =
            sign::parse_key(&fs::read_to_string(&key_path).unwrap(), String::new()).unwrap();
        let pubkey = fs::read_to_string(key_path.with_extension("pub")).unwrap();
        fs::remove_file(&key_path).unwrap();
        fs::remove_file(key_path.with_extension("pub")).unwrap();

        let file = format!("Posto_{version}_aarch64.app.tar.gz");
        fs::write(dir.path().join(&file), b"archive").unwrap();
        sign::sign_file(&secret, &dir.path().join(&file), version).unwrap();
        let fragment = Fragment {
            target: "aarch64-apple-darwin".into(),
            version: version.into(),
            platforms: [("darwin-aarch64-app", &file), ("darwin-aarch64", &file)]
                .into_iter()
                .map(|(k, f)| (k.to_string(), f.clone()))
                .collect(),
        };
        fs::write(
            dir.path().join("platforms-aarch64-apple-darwin.json"),
            serde_json::to_vec(&fragment).unwrap(),
        )
        .unwrap();
        (dir, pubkey)
    }

    fn options<'a>(dir: &'a Path, pubkey: &'a str, complete: bool) -> Options<'a> {
        Options {
            dir,
            version: "1.2.3",
            base_url: "https://github.com/o/r/releases/download/v1.2.3/",
            notes: None,
            pub_date: Some("2026-12-01T00:00:00Z".into()),
            pubkey,
            complete,
        }
    }

    #[test]
    fn writes_a_feed_the_updater_reads() {
        let (dir, pubkey) = release("1.2.3");
        let json = build(&options(dir.path(), &pubkey, false)).unwrap();
        let manifest = posto_updater::Manifest::parse(json.to_string().as_bytes()).unwrap();
        assert_eq!(manifest.version.to_string(), "1.2.3");
        let keys = ["darwin-aarch64-app".to_string()];
        let (_, entry) = manifest.entry_for(&keys).unwrap();
        assert_eq!(
            entry.url,
            "https://github.com/o/r/releases/download/v1.2.3/Posto_1.2.3_aarch64.app.tar.gz"
        );
        let file = dir.path().join("Posto_1.2.3_aarch64.app.tar.gz");
        assert_eq!(
            posto_updater::verify_file(&file, &entry.signature, &pubkey)
                .unwrap()
                .as_deref(),
            Some("1.2.3")
        );
    }

    #[test]
    fn refuses_files_that_do_not_verify() {
        let (dir, pubkey) = release("1.2.3");
        fs::write(
            dir.path().join("Posto_1.2.3_aarch64.app.tar.gz"),
            b"tampered",
        )
        .unwrap();
        assert!(build(&options(dir.path(), &pubkey, false)).is_err());

        let (dir, _) = release("1.2.3");
        assert!(build(&options(dir.path(), posto_updater::PUBKEY, false)).is_err());
    }

    #[test]
    fn refuses_a_release_missing_platforms_or_versions() {
        let (dir, pubkey) = release("1.2.3");
        let err = build(&options(dir.path(), &pubkey, true)).unwrap_err();
        assert!(err.to_string().contains("windows-x86_64"), "{err}");

        let (dir, pubkey) = release("1.2.2");
        assert!(build(&options(dir.path(), &pubkey, false)).is_err());
    }
}
