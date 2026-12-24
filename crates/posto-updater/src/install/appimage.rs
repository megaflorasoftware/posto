//! Linux AppImage: the feed serves the AppImage itself, which replaces the
//! running one. The running copy stays mounted from the old file until
//! Posto quits.

use std::{fs, io, os::unix::fs::PermissionsExt, path::Path};

use crate::{Error, Result};

pub(crate) fn install(download: &Path, target: &Path) -> Result<()> {
    let dir = target
        .parent()
        .ok_or_else(|| Error::Install(format!("{} has no parent folder", target.display())))?;
    // Written next to the target, then renamed over it: a failure part way
    // leaves the old AppImage untouched, which the plugin's copy-in-place
    // did not guarantee.
    let mut staged = tempfile::Builder::new()
        .prefix(".posto-update-")
        .tempfile_in(dir)
        .map_err(|e| match e.kind() {
            io::ErrorKind::PermissionDenied => Error::Install(format!(
                "no permission to write to {}; download the new AppImage instead",
                dir.display()
            )),
            _ => Error::Io(e),
        })?;
    io::copy(&mut fs::File::open(download)?, staged.as_file_mut())?;
    staged.as_file().sync_all()?;
    let mode = fs::metadata(target)
        .map(|m| m.permissions().mode())
        .unwrap_or(0o755)
        | 0o111;
    fs::set_permissions(staged.path(), fs::Permissions::from_mode(mode))?;
    staged.persist(target).map_err(|e| Error::Io(e.error))?;
    Ok(())
}
