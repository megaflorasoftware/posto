//! Windows: the feed serves the NSIS setup program and the MSI themselves.
//! They are started the way tauri-plugin-updater 2.10 starts them, with the
//! same arguments, so the installers (built by the same tauri-bundler) see
//! the update they expect: passive UI, the running app closed, Posto
//! restarted afterwards.

use std::{
    ffi::{OsStr, OsString},
    os::windows::ffi::OsStrExt,
    path::Path,
};

use tempfile::TempDir;

use crate::{Error, Result};

pub(crate) enum Kind {
    Nsis,
    Msi,
}

pub(crate) fn install(dir: TempDir, download: &Path, kind: Kind) -> Result<()> {
    // The installer outlives this process, so its folder must too.
    let dir = dir.keep();
    let extension = match kind {
        Kind::Nsis => "exe",
        Kind::Msi => "msi",
    };
    let installer = dir.join(format!("Posto-installer.{extension}"));
    std::fs::rename(download, &installer)?;

    let (file, parameters): (OsString, OsString) = match kind {
        // `/P` passive and `/R` restart are the plugin's default "passive"
        // install mode; `/UPDATE` skips the reinstall page; `/ARGS` passes
        // (no) arguments to the restarted app.
        Kind::Nsis => (installer.into_os_string(), "/P /R /UPDATE /ARGS".into()),
        Kind::Msi => {
            let msiexec: OsString = match std::env::var_os("SYSTEMROOT") {
                Some(root) => Path::new(&root).join("System32").join("msiexec.exe").into(),
                None => OsString::from("msiexec.exe"),
            };
            let mut parameters = OsString::from("/i \"");
            parameters.push(installer.as_os_str());
            parameters.push("\" /passive /promptrestart AUTOLAUNCHAPP=True LAUNCHAPPARGS=\"\"");
            (msiexec, parameters)
        }
    };
    shell_execute(&file, &parameters)
}

/// `ShellExecuteW` rather than `Command`: the shell shows the UAC prompt an
/// elevated installer needs, where CreateProcess would fail with
/// ERROR_ELEVATION_REQUIRED.
fn shell_execute(file: &OsStr, parameters: &OsStr) -> Result<()> {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOW};

    let wide = |s: &OsStr| s.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let operation = wide(OsStr::new("open"));
    let file = wide(file);
    let parameters = wide(parameters);
    // SAFETY: every pointer is a NUL-terminated UTF-16 buffer that outlives
    // the call; null window and directory are documented as allowed.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            parameters.as_ptr(),
            std::ptr::null(),
            SW_SHOW,
        )
    };
    // Values above 32 mean success; the rest are error codes.
    if result as isize > 32 {
        Ok(())
    } else {
        Err(Error::Install(format!(
            "the installer could not be started (error {})",
            result as isize
        )))
    }
}
