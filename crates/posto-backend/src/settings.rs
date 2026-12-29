//! Process-wide settings in `<config dir>/settings.json`: the last opened
//! site, recent sites, each site's work directory, developer mode and themes.
//! Every window shares them.

use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::Backend;

/// The last opened repository and the work directory chosen inside it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RootSelection {
    pub root: String,
    pub work_dir: Option<String>,
}

/// Serializes read-modify-write cycles, so two windows saving at once can't
/// drop each other's change.
fn write_lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

fn settings_path(backend: &Backend) -> Option<std::path::PathBuf> {
    backend
        .dirs()
        .config_dir()
        .ok()
        .map(|d| d.join("settings.json"))
}

fn read_settings(backend: &Backend) -> serde_json::Value {
    settings_path(backend)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .filter(serde_json::Value::is_object)
        .map(|settings| match cfg!(windows) {
            true => with_slashes(settings),
            false => settings,
        })
        .unwrap_or_else(|| serde_json::json!({}))
}

/// Not a file cut short, should this be interrupted: nothing could be read from
/// one, and the next change would be all there is.
fn write_settings(path: &Path, settings: &serde_json::Value) -> Result<(), String> {
    let partial = path.with_extension("partial");
    std::fs::write(&partial, settings.to_string()).map_err(|error| error.to_string())?;
    std::fs::rename(partial, path).map_err(|error| error.to_string())
}

/// Settings with `/` in their paths, as Posto names sites. On Windows the app
/// used to save them as the folder dialog gave them.
fn with_slashes(mut settings: serde_json::Value) -> serde_json::Value {
    let slashed = |path: &str| path.replace('\\', "/");
    if let Some(root) = settings["last_root"].as_str().map(slashed) {
        settings["last_root"] = root.into();
    }
    if let Some(saved) = settings["recent_roots"].as_array() {
        let mut roots: Vec<String> = Vec::new();
        for root in saved.iter().filter_map(|root| root.as_str().map(slashed)) {
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
        settings["recent_roots"] = roots.into();
    }
    if let Some(saved) = settings["work_dirs"].as_object() {
        let dirs: serde_json::Map<_, _> = saved
            .iter()
            .filter_map(|(root, dir)| Some((slashed(root), slashed(dir.as_str()?).into())))
            .collect();
        settings["work_dirs"] = dirs.into();
    }
    settings
}

const MAX_RECENT_ROOTS: usize = 10;

fn saved_work_dir(settings: &serde_json::Value, root: &str) -> Option<String> {
    settings
        .get("work_dirs")
        .and_then(|value| value.get(root))
        .and_then(serde_json::Value::as_str)
        .filter(|path| Path::new(path).is_dir() && Path::new(path).starts_with(root))
        .map(str::to_string)
}

/// The last opened site, if its folder still exists.
pub fn get_last_root(backend: &Backend) -> Option<String> {
    let settings = read_settings(backend);
    let root = settings.get("last_root")?.as_str()?.to_string();
    Path::new(&root).is_dir().then_some(root)
}

/// The last opened site and its saved work directory, if the site's folder
/// still exists.
pub fn get_last_selection(backend: &Backend) -> Option<RootSelection> {
    let settings = read_settings(backend);
    let root = settings.get("last_root")?.as_str()?.to_string();
    if !Path::new(&root).is_dir() {
        return None;
    }
    let work_dir = saved_work_dir(&settings, &root);
    Some(RootSelection { root, work_dir })
}

/// The work directory saved for `root`, if it still exists inside it.
pub fn get_work_dir(backend: &Backend, root: String) -> Option<String> {
    saved_work_dir(&read_settings(backend), &root)
}

/// Most-recently-opened roots, newest first; entries whose directory no
/// longer exists are dropped.
pub fn get_recent_roots(backend: &Backend) -> Vec<String> {
    read_settings(backend)
        .get("recent_roots")
        .and_then(serde_json::Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .filter(|p| Path::new(p).is_dir())
                .take(MAX_RECENT_ROOTS)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The folders whose sites may run something. Before there was that, all did, so those
/// that were opened then have it.
pub(crate) fn get_trusted_roots(backend: &Backend) -> Vec<String> {
    trusted_roots(&read_settings(backend))
}

fn trusted_roots(settings: &serde_json::Value) -> Vec<String> {
    let text = |value: &serde_json::Value| value.as_str().map(str::to_string);
    if let Some(trusted) = settings.get("trusted_roots") {
        let trusted = trusted.as_array().into_iter().flatten();
        return trusted.filter_map(text).collect();
    }
    let recent = settings["recent_roots"].as_array().into_iter().flatten();
    let recent = recent.chain(settings.get("last_root")).filter_map(text);
    let mut opened = Vec::new();
    for root in recent {
        let site = settings["work_dirs"].get(&root).and_then(text);
        // Any other folder can have projects that were never opened.
        if site.is_none() || crate::trust::is_repository(&root) {
            opened.push(root);
        }
        opened.extend(site);
    }
    opened
}

pub(crate) fn add_trusted_roots(
    backend: &Backend,
    roots: impl IntoIterator<Item = String>,
) -> Result<(), String> {
    change(backend, |settings| {
        let mut trusted = trusted_roots(settings);
        for root in roots {
            if !trusted.contains(&root) {
                trusted.push(root);
            }
        }
        settings["trusted_roots"] = serde_json::json!(trusted);
    })
}

/// Whether developer mode is on (off when unset).
pub fn get_developer_mode(backend: &Backend) -> bool {
    read_settings(backend)
        .get("developer_mode")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

pub fn set_developer_mode(backend: &Backend, enabled: bool) -> Result<(), String> {
    set(backend, "developer_mode", enabled.into())
}

/// Whether files are formatted when they're saved, with what their site is set up
/// for (on when unset).
pub fn get_format_on_save(backend: &Backend) -> bool {
    read_settings(backend)
        .get("format_on_save")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true)
}

pub fn set_format_on_save(backend: &Backend, enabled: bool) -> Result<(), String> {
    set(backend, "format_on_save", enabled.into())
}

/// The formatter chosen for a site, or `None` to go by its configuration.
#[cfg(feature = "format")]
pub fn get_formatter(backend: &Backend, root: &str) -> Option<crate::format::Formatter> {
    let settings = read_settings(backend);
    // A later version may know of others.
    Deserialize::deserialize(settings.get("formatters")?.get(root)?).ok()
}

#[cfg(feature = "desktop")]
pub fn set_formatter(
    backend: &Backend,
    root: &str,
    formatter: Option<crate::format::Formatter>,
) -> Result<(), String> {
    change(backend, |settings| {
        let all = &mut settings["formatters"];
        if !all.is_object() {
            *all = serde_json::json!({});
        }
        match (formatter, all.as_object_mut()) {
            (Some(formatter), _) => all[root] = serde_json::json!(formatter),
            (None, Some(all)) => drop(all.remove(root)),
            (None, None) => {}
        }
    })
}

/// Whether to be light or dark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    /// As the system is.
    #[default]
    System,
    Light,
    Dark,
}

/// The theme to use, by its ID, or `None` for Posto's own.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ThemeChoice {
    pub appearance: Appearance,
    pub id: Option<String>,
}

pub fn get_theme(backend: &Backend) -> ThemeChoice {
    let settings = read_settings(backend);
    let theme = &settings["theme"];
    ThemeChoice {
        // A later version may know of others.
        appearance: Appearance::deserialize(&theme["appearance"]).unwrap_or_default(),
        id: theme["id"].as_str().map(str::to_string),
    }
}

pub fn set_theme(backend: &Backend, choice: &ThemeChoice) -> Result<(), String> {
    set(backend, "theme", serde_json::json!(choice))
}

fn set(backend: &Backend, name: &str, value: serde_json::Value) -> Result<(), String> {
    change(backend, |settings| settings[name] = value)
}

fn change(backend: &Backend, change: impl FnOnce(&mut serde_json::Value)) -> Result<(), String> {
    let _lock = write_lock();
    let path =
        settings_path(backend).ok_or_else(|| "App config directory is unavailable".to_string())?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    let mut settings = read_settings(backend);
    change(&mut settings);
    write_settings(&path, &settings)
}

/// Records `root` as the last opened site and moves it to the front of the
/// recent list, with its work directory when one was chosen. Best effort:
/// a settings file that can't be written is left as it was.
pub fn set_last_root(backend: &Backend, root: String, work_dir: Option<String>) {
    let _lock = write_lock();
    let Some(path) = settings_path(backend) else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut settings = read_settings(backend);
    // Before this one is among those that were opened.
    settings["trusted_roots"] = serde_json::json!(trusted_roots(&settings));
    let mut recents: Vec<String> = settings
        .get("recent_roots")
        .and_then(serde_json::Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    recents.retain(|r| r != &root);
    recents.insert(0, root.clone());
    recents.truncate(MAX_RECENT_ROOTS);
    let retained: std::collections::HashSet<&str> = recents.iter().map(String::as_str).collect();
    if let Some(work_dirs) = settings
        .get_mut("work_dirs")
        .and_then(serde_json::Value::as_object_mut)
    {
        work_dirs.retain(|root, _| retained.contains(root.as_str()));
    }
    settings["last_root"] = serde_json::Value::String(root.clone());
    if let Some(work_dir) = work_dir {
        if !settings
            .get("work_dirs")
            .is_some_and(serde_json::Value::is_object)
        {
            settings["work_dirs"] = serde_json::json!({});
        }
        settings["work_dirs"][&root] = serde_json::Value::String(work_dir);
    }
    settings["recent_roots"] = serde_json::json!(recents);
    let _ = write_settings(&path, &settings);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AppDirs;

    #[test]
    fn the_theme_is_kept_beside_other_settings() {
        let root = tempfile::tempdir().unwrap();
        let backend = Backend::new(AppDirs::in_root(root.path()));
        assert_eq!(get_theme(&backend), ThemeChoice::default());
        set_developer_mode(&backend, true).unwrap();
        let choice = ThemeChoice {
            appearance: Appearance::Dark,
            id: Some("nord".to_string()),
        };
        set_theme(&backend, &choice).unwrap();
        assert_eq!(get_theme(&backend), choice);
        assert!(get_developer_mode(&backend));
        // Settings by a later version, which this one can't read.
        let later = serde_json::json!({"appearance": "sepia", "id": "nord"});
        set(&backend, "theme", later).unwrap();
        let choice = ThemeChoice {
            appearance: Appearance::System,
            ..choice
        };
        assert_eq!(get_theme(&backend), choice);
    }

    #[test]
    fn saved_windows_paths_get_slashes() {
        let settings = with_slashes(serde_json::json!({
            "last_root": r"C:\a\site",
            "recent_roots": [r"C:\a\site", "C:/a/site", r"C:\b"],
            "work_dirs": { r"C:\a\site": r"C:\a\site\blog" },
            "developer_mode": true,
        }));
        assert_eq!(
            settings,
            serde_json::json!({
                "last_root": "C:/a/site",
                "recent_roots": ["C:/a/site", "C:/b"],
                "work_dirs": { "C:/a/site": "C:/a/site/blog" },
                "developer_mode": true,
            })
        );
        let empty = with_slashes(serde_json::json!({}));
        assert!(empty.get("recent_roots").is_none());
    }

    #[test]
    fn missing_saved_work_dir_does_not_fall_back_to_repository_root() {
        let repository = tempfile::tempdir().unwrap();
        let work_dir = repository.path().join("apps/docs");
        std::fs::create_dir_all(&work_dir).unwrap();
        let root = repository.path().to_string_lossy().to_string();
        let settings = serde_json::json!({
            "work_dirs": { root.clone(): work_dir.to_string_lossy() }
        });

        assert_eq!(
            saved_work_dir(&settings, &root),
            Some(work_dir.to_string_lossy().to_string())
        );
        std::fs::remove_dir_all(&work_dir).unwrap();
        assert_eq!(saved_work_dir(&settings, &root), None);
    }
}
