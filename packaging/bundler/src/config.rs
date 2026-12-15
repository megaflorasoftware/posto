//! What tauri-cli used to read from `src-tauri/tauri.conf.json`, as
//! tauri-bundler settings.
//!
//! The values marked frozen identify the installed app. Changing any of them
//! makes the next installer treat Posto as a different program: a second
//! copy next to the first instead of an upgrade.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use tauri_bundler::{
    AppImageSettings, BundleBinary, BundleSettings, DebianSettings, DmgSettings, Entitlements,
    MacOsSettings, PackageSettings, PackageType, PlistKind, Position, RpmSettings, Settings,
    SettingsBuilder, Size, UpdaterSettings, WindowsSettings,
};

/// Frozen. The bundle identifier; the NSIS installer also derives its
/// publisher ("megaflora", the registry key `Software\megaflora\Posto`) from
/// the second part.
pub const IDENTIFIER: &str = "net.megaflora.posto";
/// Frozen. The product name: `Posto.app`, the uninstall key, the MSI
/// upgrade code (`Posto.exe.app.x64`), the deb and rpm package name `posto`.
pub const PRODUCT_NAME: &str = "Posto";
/// Frozen. The executable inside every package (`Contents/MacOS/posto`,
/// `posto.exe`, `/usr/bin/posto`). The Tauri updater relaunches by this name.
pub const BINARY: &str = "posto";

/// GPUI's floor (Zed's too). The Tauri builds allowed 10.13; see
/// docs/releasing.md for what that means for the first update.
const MACOS_MINIMUM: &str = "10.15.7";

/// Runtime libraries the binary links, by Debian package. The packaging
/// workflow checks this list against the binary's real ELF dependencies.
const DEB_DEPENDS: &[&str] = &[
    "libwebkit2gtk-4.1-0",
    "libgtk-3-0",
    "libxkbcommon0",
    "libxkbcommon-x11-0",
    "libfontconfig1",
    "libfreetype6",
    "libx11-6",
    "libx11-xcb1",
    "libxcb1",
];
/// GPUI renders through Vulkan, loaded at run time, so it is not a link
/// dependency; desktops have it, and without it wgpu falls back to GL.
const DEB_RECOMMENDS: &[&str] = &["libvulkan1"];
/// The same libraries by soname, which is how RPM-based distributions name
/// them (tauri-cli wrote its two the same way).
const RPM_REQUIRES: &[&str] = &[
    "libwebkit2gtk-4.1.so.0()(64bit)",
    "libgtk-3.so.0()(64bit)",
    "libxkbcommon.so.0()(64bit)",
    "libxkbcommon-x11.so.0()(64bit)",
    "libfontconfig.so.1()(64bit)",
    "libfreetype.so.6()(64bit)",
    "libX11.so.6()(64bit)",
    "libX11-xcb.so.1()(64bit)",
    "libxcb.so.1()(64bit)",
];

pub struct Package {
    pub version: String,
    pub description: String,
    pub homepage: Option<String>,
    pub license: Option<String>,
}

pub fn settings(
    repo: &Path,
    out_dir: &Path,
    target: &str,
    package: &Package,
    types: Option<Vec<PackageType>>,
) -> Result<Settings> {
    let packaging = repo.join("packaging");
    let icon = |name: &str| packaging.join("icons").join(name).display().to_string();

    #[allow(deprecated)] // `icon_path`: empty means "the .ico in `icon`", as tauri-cli sets it.
    let windows = WindowsSettings {
        icon_path: PathBuf::new(),
        ..WindowsSettings::default()
    };

    let bundle = BundleSettings {
        identifier: Some(IDENTIFIER.into()),
        homepage: package.homepage.clone(),
        icon: Some(vec![
            icon("32x32.png"),
            icon("128x128.png"),
            icon("128x128@2x.png"),
            icon("icon.icns"),
            icon("icon.ico"),
        ]),
        license: package.license.clone(),
        deb: DebianSettings {
            depends: Some(strings(DEB_DEPENDS)),
            recommends: Some(strings(DEB_RECOMMENDS)),
            ..DebianSettings::default()
        },
        rpm: RpmSettings {
            depends: Some(strings(RPM_REQUIRES)),
            // tauri.conf.json's default; it is in the file name.
            release: "1".into(),
            ..RpmSettings::default()
        },
        appimage: AppImageSettings::default(),
        // tauri.conf.json's defaults, which the 0.10 disk images used.
        dmg: DmgSettings {
            background: None,
            window_position: None,
            window_size: Size {
                width: 660,
                height: 400,
            },
            app_position: Position { x: 180, y: 170 },
            application_folder_position: Position { x: 480, y: 170 },
        },
        macos: MacOsSettings {
            minimum_system_version: Some(MACOS_MINIMUM.into()),
            // The same variables tauri-action handed tauri-cli.
            signing_identity: std::env::var("APPLE_SIGNING_IDENTITY").ok(),
            provider_short_name: std::env::var("APPLE_PROVIDER_SHORT_NAME").ok(),
            hardened_runtime: true,
            entitlements: Some(Entitlements::Path(
                packaging.join("macos/entitlements.plist"),
            )),
            info_plist: Some(PlistKind::Path(packaging.join("macos/Info.plist"))),
            ..MacOsSettings::default()
        },
        windows,
        updater: Some(UpdaterSettings {
            v1_compatible: false,
            pubkey: posto_updater::PUBKEY.into(),
            // The plugin's default "passive" install mode.
            msiexec_args: &["/passive"],
        }),
        ..BundleSettings::default()
    };

    let mut builder = SettingsBuilder::new()
        .project_out_directory(out_dir)
        .package_settings(PackageSettings {
            product_name: PRODUCT_NAME.into(),
            version: package.version.clone(),
            description: package.description.clone(),
            homepage: package.homepage.clone(),
            authors: None,
            default_run: Some(BINARY.into()),
        })
        .bundle_settings(bundle)
        .binaries(vec![BundleBinary::new(BINARY.into(), true)])
        .target(target.into())
        // The marker tauri's updater reads is not in this binary;
        // posto-updater looks at where the app is installed instead.
        .binary_patching(false);
    if let Some(types) = types {
        builder = builder.package_types(types);
    }
    builder.build().context("invalid bundle settings")
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}
