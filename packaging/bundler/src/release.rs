//! Release file names and feed keys, as the 0.10 releases had them.
//!
//! tauri-bundler already names most files the way the releases do. The macOS
//! updater archive is the exception: it comes out as `Posto.app.tar.gz`, and
//! tauri-action renamed it to `Posto_<version>_<arch>.app.tar.gz` on upload.

use std::path::Path;

use anyhow::{bail, Result};
use tauri_bundler::PackageType;

use crate::config::PRODUCT_NAME;

/// One file a build publishes, and the feed keys that point at it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub file: String,
    /// Feed keys, most specific first. Empty for files the updater never
    /// downloads (the disk image).
    pub keys: Vec<String>,
}

/// The feed arch for a Rust target triple (the plugin's names).
pub fn feed_arch(target: &str) -> Result<&'static str> {
    Ok(match target.split('-').next().unwrap_or_default() {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        other => bail!("no feed arch for {other}"),
    })
}

/// The arch spelled as in tauri-bundler's file names for macOS and Windows.
fn file_arch(target: &str) -> Result<&'static str> {
    Ok(match feed_arch(target)? {
        "x86_64" => "x64",
        _ => "aarch64",
    })
}

/// The published name and feed keys for one bundle output.
pub fn artifact(
    package_type: &PackageType,
    path: &Path,
    target: &str,
    version: &str,
) -> Result<Option<Artifact>> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let arch = feed_arch(target)?;
    let keys = |os: &str, installer: Option<&str>| -> Vec<String> {
        let base = format!("{os}-{arch}");
        match installer {
            Some(installer) => vec![format!("{base}-{installer}"), base],
            None => vec![base],
        }
    };
    let artifact = |file: String, keys: Vec<String>| Some(Artifact { file, keys });
    Ok(match package_type {
        PackageType::Updater if name.ends_with(".app.tar.gz") => artifact(
            format!("{PRODUCT_NAME}_{version}_{}.app.tar.gz", file_arch(target)?),
            keys("darwin", Some("app")),
        ),
        PackageType::Dmg if name.ends_with(".dmg") => artifact(name, Vec::new()),
        // The plain `windows-x86_64` key goes to the setup program, the
        // download most people use. Installs from either installer read
        // their own key first.
        PackageType::Nsis if name.ends_with(".exe") => {
            artifact(name, keys("windows", Some("nsis")))
        }
        PackageType::WindowsMsi if name.ends_with(".msi") => {
            let mut k = keys("windows", Some("msi"));
            k.truncate(1);
            artifact(name, k)
        }
        PackageType::AppImage if name.ends_with(".AppImage") => {
            artifact(name, keys("linux", Some("appimage")))
        }
        PackageType::Deb if name.ends_with(".deb") => {
            let mut k = keys("linux", Some("deb"));
            k.truncate(1);
            artifact(name, k)
        }
        PackageType::Rpm if name.ends_with(".rpm") => {
            let mut k = keys("linux", Some("rpm"));
            k.truncate(1);
            artifact(name, k)
        }
        _ => None,
    })
}

/// Every key the 0.10.2 feed had. A release feed must have all of them, or
/// some existing installs would find no update.
pub const RELEASE_KEYS: &[&str] = &[
    "darwin-aarch64",
    "darwin-aarch64-app",
    "darwin-x86_64",
    "darwin-x86_64-app",
    "linux-x86_64",
    "linux-x86_64-appimage",
    "linux-x86_64-deb",
    "linux-x86_64-rpm",
    "windows-x86_64",
    "windows-x86_64-msi",
    "windows-x86_64-nsis",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn of(t: PackageType, file: &str, target: &str) -> Artifact {
        artifact(&t, Path::new(file), target, "1.2.3")
            .unwrap()
            .unwrap()
    }

    #[test]
    fn names_and_keys_match_the_old_releases() {
        let mac = of(
            PackageType::Updater,
            "Posto.app.tar.gz",
            "aarch64-apple-darwin",
        );
        assert_eq!(mac.file, "Posto_1.2.3_aarch64.app.tar.gz");
        assert_eq!(mac.keys, ["darwin-aarch64-app", "darwin-aarch64"]);
        let intel = of(
            PackageType::Updater,
            "Posto.app.tar.gz",
            "x86_64-apple-darwin",
        );
        assert_eq!(intel.file, "Posto_1.2.3_x64.app.tar.gz");
        assert_eq!(intel.keys, ["darwin-x86_64-app", "darwin-x86_64"]);
        let target = "x86_64-pc-windows-msvc";
        let nsis = of(PackageType::Nsis, "Posto_1.2.3_x64-setup.exe", target);
        assert_eq!(nsis.keys, ["windows-x86_64-nsis", "windows-x86_64"]);
        let msi = of(PackageType::WindowsMsi, "Posto_1.2.3_x64_en-US.msi", target);
        assert_eq!(msi.keys, ["windows-x86_64-msi"]);
        let target = "x86_64-unknown-linux-gnu";
        let image = of(PackageType::AppImage, "Posto_1.2.3_amd64.AppImage", target);
        assert_eq!(image.keys, ["linux-x86_64-appimage", "linux-x86_64"]);
        assert_eq!(
            of(PackageType::Deb, "Posto_1.2.3_amd64.deb", target).keys,
            ["linux-x86_64-deb"]
        );
        assert_eq!(
            of(PackageType::Rpm, "Posto-1.2.3-1.x86_64.rpm", target).keys,
            ["linux-x86_64-rpm"]
        );
        assert!(of(
            PackageType::Dmg,
            "Posto_1.2.3_aarch64.dmg",
            "aarch64-apple-darwin"
        )
        .keys
        .is_empty());
        // The .app folder itself is not published.
        let app = artifact(
            &PackageType::MacOsBundle,
            Path::new("Posto.app"),
            "aarch64-apple-darwin",
            "1.2.3",
        );
        assert_eq!(app.unwrap(), None);
    }
}
