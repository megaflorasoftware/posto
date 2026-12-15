//! What kind of package the running app came from, which decides the feed
//! entry to download and how to install it.
//!
//! The Tauri builds learned this from a marker the bundler patched into the
//! binary. This app looks at where it runs instead, which needs no patching.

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

/// The package name in the `.deb` and `.rpm` (tauri-bundler kebab-cases the
/// product name).
const PACKAGE_NAME: &str = "posto";

impl Installation {
    /// Finds the installation of the running app. `None` for builds run out
    /// of `target/`, which have nothing to update.
    pub fn detect() -> Option<Installation> {
        let exe = std::env::current_exe().ok()?;
        Self::detect_from(&exe)
    }

    fn detect_from(exe: &Path) -> Option<Installation> {
        if cfg!(target_os = "macos") {
            return app_bundle_of(exe).map(|bundle| Installation::MacApp { bundle });
        }
        if cfg!(windows) {
            let dir = exe.parent()?;
            if dir.join("uninstall.exe").is_file() {
                return Some(Installation::WindowsNsis {
                    exe: exe.to_path_buf(),
                });
            }
            // The MSI records its folder under the same key the NSIS
            // installer uses; a copy of posto.exe anywhere else is not ours
            // to upgrade.
            let msi_dir = windows_msi_install_dir()?;
            let same = |a: &Path, b: &Path| {
                let norm = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
                norm(a) == norm(b)
            };
            return same(dir, &msi_dir).then(|| Installation::WindowsMsi {
                exe: exe.to_path_buf(),
            });
        }
        if cfg!(target_os = "linux") {
            // The AppImage runtime sets APPIMAGE to the image's own path.
            if let Some(path) = std::env::var_os("APPIMAGE") {
                return Some(Installation::AppImage { path: path.into() });
            }
            let exe = strip_deleted(exe);
            if !exe.starts_with("/usr") {
                return None;
            }
            if Path::new("/var/lib/dpkg/info")
                .join(format!("{PACKAGE_NAME}.list"))
                .is_file()
            {
                return Some(Installation::Deb { exe });
            }
            let owned_by_rpm = std::process::Command::new("rpm")
                .args(["-q", "--quiet", PACKAGE_NAME])
                .status()
                .is_ok_and(|status| status.success());
            if owned_by_rpm {
                return Some(Installation::Rpm { exe });
            }
        }
        None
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

/// `HKCU\Software\megaflora\Posto` `InstallDir`, which the MSI writes
/// ("megaflora" is the publisher tauri-bundler takes from the identifier).
/// Read through `reg.exe` rather than the registry API, to stay safe Rust.
fn windows_msi_install_dir() -> Option<PathBuf> {
    let output = std::process::Command::new("reg")
        .args([
            "query",
            r"HKCU\Software\megaflora\Posto",
            "/v",
            "InstallDir",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_reg_value(&String::from_utf8_lossy(&output.stdout), "InstallDir").map(PathBuf::from)
}

/// Picks `value` out of `reg query` output: `    InstallDir    REG_SZ    C:\...`.
fn parse_reg_value(output: &str, name: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let rest = line.trim_start().strip_prefix(name)?;
        let (_, value) = rest.split_once("REG_SZ")?;
        Some(value.trim().to_string()).filter(|v| !v.is_empty())
    })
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
    fn reads_the_msi_folder_from_reg_output() {
        let output = "\r\nHKEY_CURRENT_USER\\Software\\megaflora\\Posto\r\n    InstallDir    REG_SZ    C:\\Program Files\\Posto\\\r\n\r\n";
        assert_eq!(
            parse_reg_value(output, "InstallDir").as_deref(),
            Some("C:\\Program Files\\Posto\\")
        );
        assert_eq!(parse_reg_value(output, "Other"), None);
    }

    #[test]
    fn strips_the_deleted_marker() {
        assert_eq!(
            strip_deleted(Path::new("/usr/bin/posto (deleted)")),
            PathBuf::from("/usr/bin/posto")
        );
    }
}
