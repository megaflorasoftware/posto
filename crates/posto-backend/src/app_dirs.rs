//! The app's own directories: settings, caches, managed Node, cloned
//! repositories and logs.
//!
//! The desktop app replaced a Tauri app and must keep finding that app's
//! files, so [`AppDirs::for_identifier`] resolves them exactly as Tauri v2's
//! path resolver did (`tauri::path::PathResolver::app_*_dir`, which builds
//! on the `dirs` crate). The mobile wrappers pass in the directories their
//! platform gives them instead.

use std::path::{Path, PathBuf};

/// The bundle identifier of the desktop app, shared with the Tauri app it
/// replaced. Tauri named the app's folders after it.
pub const APP_IDENTIFIER: &str = "net.megaflora.posto";

/// Where the app keeps its files. A directory left `None` is unavailable on
/// this platform; asking for it fails with "unknown path", as Tauri's
/// resolver did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppDirs {
    /// Long-lived app data: managed Node, corepack shims, cloned repositories.
    pub data: Option<PathBuf>,
    /// Disposable files: thumbnails, imported images, import locks.
    pub cache: Option<PathBuf>,
    /// `settings.json` and dev server pid files.
    pub config: Option<PathBuf>,
    /// Log files.
    pub log: Option<PathBuf>,
}

/// The per-user base folders Tauri derives app directories from.
#[derive(Clone, Debug, Default)]
struct BaseDirs {
    home: Option<PathBuf>,
    data: Option<PathBuf>,
    data_local: Option<PathBuf>,
    config: Option<PathBuf>,
    cache: Option<PathBuf>,
}

impl BaseDirs {
    fn current() -> Self {
        Self {
            home: dirs::home_dir(),
            data: dirs::data_dir(),
            data_local: dirs::data_local_dir(),
            config: dirs::config_dir(),
            cache: dirs::cache_dir(),
        }
    }
}

/// Tauri v2's desktop rules: data, config and cache are the base folder plus
/// the identifier. Logs go to `~/Library/Logs/<identifier>` on macOS and to
/// `<local data>/<identifier>/logs` elsewhere.
fn previous_app_layout(base: BaseDirs, identifier: &str, macos: bool) -> AppDirs {
    let join = |dir: Option<PathBuf>| dir.map(|dir| dir.join(identifier));
    let log = if macos {
        base.home
            .map(|home| home.join("Library/Logs").join(identifier))
    } else {
        base.data_local.map(|dir| dir.join(identifier).join("logs"))
    };
    AppDirs {
        data: join(base.data),
        cache: join(base.cache),
        config: join(base.config),
        log,
    }
}

impl AppDirs {
    /// The folders Tauri v2 used on this desktop platform for an app with
    /// `identifier`. For Posto that's [`APP_IDENTIFIER`]:
    ///
    /// | | macOS | Windows | Linux |
    /// |---|---|---|---|
    /// | data | `~/Library/Application Support/<id>` | `%APPDATA%\<id>` | `$XDG_DATA_HOME/<id>` |
    /// | config | same as data | same as data | `$XDG_CONFIG_HOME/<id>` |
    /// | cache | `~/Library/Caches/<id>` | `%LOCALAPPDATA%\<id>` | `$XDG_CACHE_HOME/<id>` |
    /// | log | `~/Library/Logs/<id>` | `%LOCALAPPDATA%\<id>\logs` | `$XDG_DATA_HOME/<id>/logs` |
    pub fn for_identifier(identifier: &str) -> Self {
        previous_app_layout(BaseDirs::current(), identifier, cfg!(target_os = "macos"))
    }

    /// Every directory inside `root`, for tests and portable setups.
    pub fn in_root(root: &Path) -> Self {
        Self {
            data: Some(root.join("data")),
            cache: Some(root.join("cache")),
            config: Some(root.join("config")),
            log: Some(root.join("logs")),
        }
    }

    pub fn data_dir(&self) -> Result<PathBuf, String> {
        known(&self.data)
    }

    pub fn cache_dir(&self) -> Result<PathBuf, String> {
        known(&self.cache)
    }

    pub fn config_dir(&self) -> Result<PathBuf, String> {
        known(&self.config)
    }

    pub fn log_dir(&self) -> Result<PathBuf, String> {
        known(&self.log)
    }
}

fn known(dir: &Option<PathBuf>) -> Result<PathBuf, String> {
    dir.clone().ok_or_else(|| "unknown path".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = APP_IDENTIFIER;

    #[test]
    fn macos_layout_matches_the_previous_app() {
        let home = PathBuf::from("/Users/ada");
        let support = home.join("Library/Application Support");
        let base = BaseDirs {
            home: Some(home.clone()),
            data: Some(support.clone()),
            data_local: Some(support.clone()),
            config: Some(support.clone()),
            cache: Some(home.join("Library/Caches")),
        };
        assert_eq!(
            previous_app_layout(base, ID, true),
            AppDirs {
                data: Some(support.join(ID)),
                cache: Some(PathBuf::from("/Users/ada/Library/Caches").join(ID)),
                config: Some(support.join(ID)),
                log: Some(PathBuf::from("/Users/ada/Library/Logs").join(ID)),
            }
        );
    }

    #[test]
    fn windows_layout_matches_the_previous_app() {
        let roaming = PathBuf::from(r"C:\Users\ada\AppData\Roaming");
        let local = PathBuf::from(r"C:\Users\ada\AppData\Local");
        let base = BaseDirs {
            home: Some(PathBuf::from(r"C:\Users\ada")),
            data: Some(roaming.clone()),
            data_local: Some(local.clone()),
            config: Some(roaming.clone()),
            cache: Some(local.clone()),
        };
        assert_eq!(
            previous_app_layout(base, ID, false),
            AppDirs {
                data: Some(roaming.join(ID)),
                cache: Some(local.join(ID)),
                config: Some(roaming.join(ID)),
                log: Some(local.join(ID).join("logs")),
            }
        );
    }

    #[test]
    fn linux_layout_matches_the_previous_app() {
        let share = PathBuf::from("/home/ada/.local/share");
        let base = BaseDirs {
            home: Some(PathBuf::from("/home/ada")),
            data: Some(share.clone()),
            data_local: Some(share.clone()),
            config: Some(PathBuf::from("/home/ada/.config")),
            cache: Some(PathBuf::from("/home/ada/.cache")),
        };
        assert_eq!(
            previous_app_layout(base, ID, false),
            AppDirs {
                data: Some(share.join(ID)),
                cache: Some(PathBuf::from("/home/ada/.cache").join(ID)),
                config: Some(PathBuf::from("/home/ada/.config").join(ID)),
                log: Some(share.join(ID).join("logs")),
            }
        );
    }

    /// The real folders on this Mac, from `HOME` as the `dirs` crate reads it.
    #[cfg(target_os = "macos")]
    #[test]
    fn this_mac_resolves_the_previous_app_folders() {
        let home = PathBuf::from(std::env::var_os("HOME").expect("HOME is set"));
        let dirs = AppDirs::for_identifier(ID);
        let support = home.join("Library/Application Support/net.megaflora.posto");
        assert_eq!(dirs.data_dir().unwrap(), support);
        assert_eq!(dirs.config_dir().unwrap(), support);
        assert_eq!(
            dirs.cache_dir().unwrap(),
            home.join("Library/Caches/net.megaflora.posto")
        );
        assert_eq!(
            dirs.log_dir().unwrap(),
            home.join("Library/Logs/net.megaflora.posto")
        );
    }

    #[test]
    fn missing_directories_are_unknown_paths() {
        let dirs = AppDirs {
            data: Some(PathBuf::from("/data")),
            ..AppDirs::default()
        };
        assert_eq!(dirs.data_dir().unwrap(), Path::new("/data"));
        assert_eq!(dirs.cache_dir().unwrap_err(), "unknown path");
    }
}
