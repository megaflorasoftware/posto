//! What kind of package the running app came from, which decides the feed
//! entry to download and how to install it.
//!
//! On Windows and Linux the bundler writes the package type into the binary,
//! as it did for the Tauri builds. Looking at the environment instead can be
//! wrong: an editor that is an AppImage hands its own `APPIMAGE` to every
//! program started in its terminal, and the MSI only tells the registry of
//! the person who ran it.

use std::path::{Path, PathBuf};

/// The installed copy of Posto an update replaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installation {
    /// A macOS app bundle, `Posto.app`. Updated from `.app.tar.gz`.
    MacApp { bundle: PathBuf },
    /// Installed by the NSIS setup program, which leaves `uninstall.exe`
    /// next to `posto.exe`. Updated by running the new setup program.
    WindowsNsis { exe: PathBuf },
    /// Installed from the `.msi`. Updated through `msiexec`.
    WindowsMsi { exe: PathBuf },
    /// A Linux AppImage, replaced as one file.
    AppImage { path: PathBuf },
    /// Installed from the `.deb`, upgraded with `dpkg -i`.
    Deb { exe: PathBuf },
    /// Installed from the `.rpm`, upgraded with `rpm -U`.
    Rpm { exe: PathBuf },
}

/// The bundler finds these bytes in the finished binary and replaces `UNK`
/// with the package type, so they must appear in it exactly once.
static PACKAGE_MARKER: [u8; 27] = *b"__TAURI_BUNDLE_TYPE_VAR_UNK";

/// The package type in this binary: `UNK` unless it came out of a package.
fn package_type() -> [u8; 3] {
    // The compiler must not read the value at build time: it changes after.
    let marker = std::hint::black_box(&PACKAGE_MARKER);
    [marker[24], marker[25], marker[26]]
}

impl Installation {
    /// Finds the installation of the running app. `None` for builds run out
    /// of `target/`, which have nothing to update.
    pub fn detect() -> Option<Installation> {
        let exe = std::env::current_exe().ok()?;
        if cfg!(target_os = "macos") {
            return app_bundle_of(&exe).map(|bundle| Installation::MacApp { bundle });
        }
        Self::from_package_type(
            &package_type(),
            strip_deleted(&exe),
            std::env::var_os("APPIMAGE").map(PathBuf::from),
        )
    }

    fn from_package_type(
        package_type: &[u8; 3],
        exe: PathBuf,
        appimage: Option<PathBuf>,
    ) -> Option<Installation> {
        match package_type {
            b"NSS" => Some(Installation::WindowsNsis { exe }),
            b"MSI" => Some(Installation::WindowsMsi { exe }),
            b"DEB" => Some(Installation::Deb { exe }),
            b"RPM" => Some(Installation::Rpm { exe }),
            // The AppImage runtime sets APPIMAGE to the image's own path.
            b"APP" => appimage.map(|path| Installation::AppImage { path }),
            _ => None,
        }
    }

    /// The installer part of the feed key, as tauri-plugin-updater names it.
    pub fn installer(&self) -> &'static str {
        match self {
            Installation::MacApp { .. } => "app",
            Installation::WindowsNsis { .. } => "nsis",
            Installation::WindowsMsi { .. } => "msi",
            Installation::AppImage { .. } => "appimage",
            Installation::Deb { .. } => "deb",
            Installation::Rpm { .. } => "rpm",
        }
    }

    /// The feed keys to try, most specific first: `darwin-aarch64-app`, then
    /// `darwin-aarch64`. The old plugin uses the same order.
    pub fn platform_keys(&self) -> Vec<String> {
        let os = match self {
            Installation::MacApp { .. } => "darwin",
            Installation::WindowsNsis { .. } | Installation::WindowsMsi { .. } => "windows",
            _ => "linux",
        };
        let base = format!("{os}-{}", updater_arch());
        vec![format!("{base}-{}", self.installer()), base]
    }
}

/// The arch names the feed uses (the plugin's, not Rust's: `i686`, `armv7`).
pub fn updater_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86" => "i686",
        "arm" => "armv7",
        other => other,
    }
}

/// `/Applications/Posto.app/Contents/MacOS/posto` -> `/Applications/Posto.app`.
pub(crate) fn app_bundle_of(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    let is_bundle = macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && bundle.extension()? == "app";
    is_bundle.then(|| bundle.to_path_buf())
}

/// Once a package upgrade replaces the running binary, Linux reports its path
/// with " (deleted)" appended.
pub(crate) fn strip_deleted(exe: &Path) -> PathBuf {
    let text = exe.to_string_lossy();
    match text.strip_suffix(" (deleted)") {
        Some(path) => PathBuf::from(path),
        None => exe.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_app_bundle_of_the_executable() {
        assert_eq!(
            app_bundle_of(Path::new("/Applications/Posto.app/Contents/MacOS/posto")),
            Some(PathBuf::from("/Applications/Posto.app"))
        );
        assert_eq!(app_bundle_of(Path::new("/repo/target/release/posto")), None);
    }

    #[test]
    fn keys_go_from_specific_to_general() {
        let keys = Installation::WindowsNsis {
            exe: PathBuf::from("posto.exe"),
        }
        .platform_keys();
        let arch = updater_arch();
        assert_eq!(
            keys,
            vec![format!("windows-{arch}-nsis"), format!("windows-{arch}")]
        );
        let keys = Installation::MacApp {
            bundle: PathBuf::from("Posto.app"),
        }
        .platform_keys();
        assert_eq!(keys[0], format!("darwin-{arch}-app"));
    }

    #[test]
    fn the_package_decides_how_to_update() {
        let exe = PathBuf::from("/usr/bin/posto");
        let other = Some(PathBuf::from("/home/u/Editor.AppImage"));
        let detect = |kind: &[u8; 3], appimage: &Option<PathBuf>| {
            Installation::from_package_type(kind, exe.clone(), appimage.clone())
        };
        // Started from another AppImage's terminal.
        assert_eq!(
            detect(b"DEB", &other),
            Some(Installation::Deb { exe: exe.clone() })
        );
        assert_eq!(
            detect(b"APP", &other),
            other.clone().map(|path| Installation::AppImage { path })
        );
        assert_eq!(detect(b"APP", &None), None);
        assert_eq!(detect(b"UNK", &other), None);
        assert_eq!(&package_type(), b"UNK");
    }

    #[test]
    fn strips_the_deleted_marker() {
        assert_eq!(
            strip_deleted(Path::new("/usr/bin/posto (deleted)")),
            PathBuf::from("/usr/bin/posto")
        );
    }
}
