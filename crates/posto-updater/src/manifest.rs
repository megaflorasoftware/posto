//! The release feed, `latest.json`. Its format is tauri-plugin-updater's, so
//! the Tauri builds of Posto (0.10.x and older) read the same file.

use std::collections::BTreeMap;

use semver::Version;
use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// One platform's download in the feed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformEntry {
    pub url: String,
    /// The minisign signature file, base64 encoded as tauri-cli writes it.
    pub signature: String,
}

/// A parsed feed. The plugin accepts two shapes: the static file with a
/// `platforms` map, and a "dynamic" server answer with one `url` and
/// `signature` meant for whoever asked. Both are kept.
#[derive(Debug, Clone)]
pub struct Manifest {
    pub version: Version,
    pub notes: Option<String>,
    pub pub_date: Option<String>,
    pub platforms: Platforms,
}

#[derive(Debug, Clone)]
pub enum Platforms {
    Static(BTreeMap<String, PlatformEntry>),
    Dynamic(PlatformEntry),
}

#[derive(Deserialize)]
struct RawManifest {
    #[serde(alias = "name")]
    version: String,
    notes: Option<String>,
    pub_date: Option<String>,
    platforms: Option<BTreeMap<String, PlatformEntry>>,
    url: Option<String>,
    signature: Option<String>,
}

impl Manifest {
    pub fn parse(json: &[u8]) -> Result<Self> {
        let raw: RawManifest =
            serde_json::from_slice(json).map_err(|e| Error::Manifest(e.to_string()))?;
        let version = parse_version(&raw.version)?;
        let platforms = match (raw.platforms, raw.url, raw.signature) {
            (Some(platforms), _, _) => Platforms::Static(platforms),
            (None, Some(url), Some(signature)) => {
                Platforms::Dynamic(PlatformEntry { url, signature })
            }
            (None, None, _) => return Err(Error::Manifest("no `platforms` and no `url`".into())),
            (None, Some(_), None) => return Err(Error::Manifest("no `signature`".into())),
        };
        Ok(Manifest {
            version,
            notes: raw.notes,
            pub_date: raw.pub_date,
            platforms,
        })
    }

    /// The first of `keys` the feed has a download for, in order. The plugin
    /// looks up `{os}-{arch}-{installer}` before `{os}-{arch}`; callers pass
    /// the keys in that order.
    pub fn entry_for<'a>(&'a self, keys: &[String]) -> Result<(&'a str, &'a PlatformEntry)> {
        match &self.platforms {
            Platforms::Dynamic(entry) => Ok(("", entry)),
            Platforms::Static(map) => keys
                .iter()
                .find_map(|key| map.get_key_value(key.as_str()))
                .map(|(key, entry)| (key.as_str(), entry))
                .ok_or_else(|| Error::NoPlatform(keys.to_vec())),
        }
    }
}

/// Versions in the feed may carry a leading `v`, as tags do.
pub fn parse_version(text: &str) -> Result<Version> {
    let trimmed = text.trim();
    Version::parse(trimmed.strip_prefix('v').unwrap_or(trimmed))
        .map_err(|_| Error::Version(text.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED: &str = r#"{
      "version": "0.11.0",
      "notes": "Notes",
      "pub_date": "2026-11-20T21:13:59.864Z",
      "platforms": {
        "darwin-aarch64": { "signature": "a", "url": "https://example.com/a" },
        "darwin-aarch64-app": { "signature": "b", "url": "https://example.com/b" },
        "linux-x86_64": { "signature": "c", "url": "https://example.com/c" }
      }
    }"#;

    #[test]
    fn parses_the_static_feed() {
        let manifest = Manifest::parse(FEED.as_bytes()).unwrap();
        assert_eq!(manifest.version, Version::new(0, 11, 0));
        assert_eq!(manifest.notes.as_deref(), Some("Notes"));
        assert!(matches!(manifest.platforms, Platforms::Static(ref m) if m.len() == 3));
    }

    #[test]
    fn prefers_the_installer_specific_key() {
        let manifest = Manifest::parse(FEED.as_bytes()).unwrap();
        let keys = [
            "darwin-aarch64-app".to_string(),
            "darwin-aarch64".to_string(),
        ];
        let (key, entry) = manifest.entry_for(&keys).unwrap();
        assert_eq!(key, "darwin-aarch64-app");
        assert_eq!(entry.signature, "b");
    }

    #[test]
    fn falls_back_to_the_plain_key() {
        let manifest = Manifest::parse(FEED.as_bytes()).unwrap();
        let keys = ["linux-x86_64-deb".to_string(), "linux-x86_64".to_string()];
        assert_eq!(manifest.entry_for(&keys).unwrap().0, "linux-x86_64");
    }

    #[test]
    fn reports_every_key_it_tried() {
        let manifest = Manifest::parse(FEED.as_bytes()).unwrap();
        let keys = [
            "windows-x86_64-nsis".to_string(),
            "windows-x86_64".to_string(),
        ];
        match manifest.entry_for(&keys) {
            Err(Error::NoPlatform(tried)) => assert_eq!(tried, keys),
            other => panic!("expected NoPlatform, got {other:?}"),
        }
    }

    #[test]
    fn accepts_the_dynamic_shape_and_a_v_prefix() {
        let json = r#"{ "name": "v1.2.3", "url": "https://example.com/x", "signature": "s" }"#;
        let manifest = Manifest::parse(json.as_bytes()).unwrap();
        assert_eq!(manifest.version, Version::new(1, 2, 3));
        assert_eq!(
            manifest.entry_for(&[]).unwrap().1.url,
            "https://example.com/x"
        );
    }

    #[test]
    fn rejects_broken_feeds() {
        assert!(matches!(Manifest::parse(b"{}"), Err(Error::Manifest(_))));
        assert!(matches!(
            Manifest::parse(br#"{ "version": "soon", "platforms": {} }"#),
            Err(Error::Version(_))
        ));
        assert!(matches!(
            Manifest::parse(br#"{ "version": "1.0.0", "url": "https://x" }"#),
            Err(Error::Manifest(_))
        ));
    }
}
