//! Linux `.deb` and `.rpm`: upgraded in place by the system package tool,
//! which needs root. pkexec shows the desktop's own password prompt, the
//! first thing the Tauri updater tried. Its fallbacks (a zenity or kdialog
//! password box piped into `sudo -S`, then `sudo` on a terminal the app
//! doesn't have) are left out: handling the user's password ourselves is a
//! risk pkexec exists to avoid.

use std::{io, path::Path, process::Command};

use crate::{Error, Result};

pub(crate) fn install(package: &Path, tool: &str, flag: &str) -> Result<()> {
    match Command::new("pkexec").arg(tool).arg(flag).arg(package).status() {
        Ok(status) if status.success() => Ok(()),
        // 126: the user dismissed the prompt; 127: not authorized.
        Ok(status) => Err(Error::Install(format!(
            "{tool} did not finish ({status}); the package is the same as on the download page"
        ))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(Error::Install(
            "pkexec is not installed, so the update can't ask for permission; install the new package from the download page".into(),
        )),
        Err(e) => Err(e.into()),
    }
}
