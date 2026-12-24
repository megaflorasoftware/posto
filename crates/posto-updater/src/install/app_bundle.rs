//! macOS: the `.app.tar.gz` holds one `Posto.app` folder, which replaces
//! the installed bundle. tauri-plugin-updater 2.10 reads the same archive.

use std::{
    ffi::OsString,
    fs::{self, File},
    io,
    path::{Component, Path, PathBuf},
};

use flate2::read::GzDecoder;

use crate::{Error, Result};

pub(crate) fn install(archive: &Path, bundle: &Path) -> Result<()> {
    let parent = bundle
        .parent()
        .ok_or_else(|| Error::Install(format!("{} has no parent folder", bundle.display())))?;

    // Staging next to the bundle keeps both on one volume, so the swap is two
    // renames. A folder the user can't write to (an admin-owned
    // /Applications) stages in the temp folder and asks for a password.
    let (staging, writable) = match tempfile::Builder::new()
        .prefix(".posto-update-")
        .tempdir_in(parent)
    {
        Ok(dir) => (dir, true),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => (
            tempfile::Builder::new().prefix("posto-update-").tempdir()?,
            false,
        ),
        Err(e) => return Err(e.into()),
    };

    let new_bundle = extract(archive, staging.path())?;
    if !new_bundle.join("Contents/Info.plist").is_file()
        || !new_bundle.join("Contents/MacOS").is_dir()
    {
        return Err(Error::Install(
            "the archive does not hold an app bundle".into(),
        ));
    }

    let swapped = if writable {
        swap(bundle, &new_bundle, &staging.path().join("previous.app"))
    } else {
        Err(io::Error::from(io::ErrorKind::PermissionDenied))
    };
    match swapped {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            replace_as_admin(bundle, &new_bundle)?
        }
        Err(e) => return Err(e.into()),
    }

    // Finder and LaunchServices cache bundle details by modification time.
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("touch").arg(bundle).status();
    Ok(())
}

/// Unpacks the archive into `dest` and returns the one bundle folder in it.
/// Every entry must sit inside that folder: no absolute paths, no `..`.
pub(crate) fn extract(archive: &Path, dest: &Path) -> Result<PathBuf> {
    let mut tar = tar::Archive::new(GzDecoder::new(File::open(archive)?));
    tar.set_preserve_permissions(true);
    let bad = |why: &str| Error::Install(format!("the archive is not valid: {why}"));

    let mut top: Option<OsString> = None;
    for entry in tar.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        let mut parts = path.components().filter(|c| *c != Component::CurDir);
        let first = match parts.next() {
            Some(Component::Normal(name)) => name.to_os_string(),
            _ => return Err(bad("an entry is outside the app folder")),
        };
        if parts.any(|c| !matches!(c, Component::Normal(_))) {
            return Err(bad("an entry is outside the app folder"));
        }
        if Path::new(&first).extension().is_none_or(|ext| ext != "app") {
            return Err(bad("the top folder is not an app"));
        }
        match &top {
            Some(existing) if *existing != first => return Err(bad("it holds more than one app")),
            Some(_) => {}
            None => top = Some(first),
        }
        if !entry.unpack_in(dest)? {
            return Err(bad("an entry is outside the app folder"));
        }
    }
    top.map(|name| dest.join(name))
        .ok_or_else(|| bad("it is empty"))
}

/// Moves `bundle` aside to `backup`, then `new_bundle` into its place,
/// putting the old one back if the second move fails.
fn swap(bundle: &Path, new_bundle: &Path, backup: &Path) -> io::Result<()> {
    let had_old = bundle.exists();
    if had_old {
        fs::rename(bundle, backup)?;
    }
    if let Err(e) = fs::rename(new_bundle, bundle) {
        if had_old {
            if let Err(restore) = fs::rename(backup, bundle) {
                log::error!("could not put the previous app back: {restore}");
            }
        }
        return Err(e);
    }
    Ok(())
}

/// The Tauri updater's fallback for bundles the user can't replace: an
/// administrator prompt through AppleScript. Paths go in as arguments, so no
/// quoting can break out of the shell command.
#[cfg(target_os = "macos")]
fn replace_as_admin(bundle: &Path, new_bundle: &Path) -> Result<()> {
    let script = [
        "on run argv",
        "do shell script \"rm -rf \" & quoted form of item 1 of argv & \" && mv -f \" & quoted form of item 2 of argv & \" \" & quoted form of item 1 of argv with administrator privileges",
        "end run",
    ];
    let mut command = std::process::Command::new("/usr/bin/osascript");
    for line in script {
        command.arg("-e").arg(line);
    }
    let status = command.arg(bundle).arg(new_bundle).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::Install(
            "Posto could not be replaced: permission was not given".into(),
        ))
    }
}

#[cfg(not(target_os = "macos"))]
fn replace_as_admin(bundle: &Path, _new_bundle: &Path) -> Result<()> {
    Err(Error::Install(format!(
        "no permission to replace {}",
        bundle.display()
    )))
}
