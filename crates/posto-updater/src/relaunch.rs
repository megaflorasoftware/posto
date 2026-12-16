use std::{io, process::Command};

/// Starts the installed (new) copy of Posto. The caller quits right after,
/// so the two overlap only briefly.
///
/// macOS goes through LaunchServices (`open -n`), as Tauri's restart does,
/// so the new process gets its own session instead of inheriting ours. On
/// Linux an AppImage is started from its own path, and a binary a package
/// upgrade replaced from its path, not the deleted file. Windows
/// rarely needs this: the installer restarts Posto.
pub fn relaunch() -> io::Result<()> {
    let exe = std::env::current_exe()?;

    #[cfg(target_os = "macos")]
    if let Some(bundle) = crate::installation::app_bundle_of(&exe) {
        let status = Command::new("/usr/bin/open")
            .arg("-n")
            .arg(bundle)
            .stdin(std::process::Stdio::null())
            .status()?;
        return if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!("open exited with {status}")))
        };
    }

    #[cfg(target_os = "linux")]
    let exe = match crate::Installation::detect() {
        Some(crate::Installation::AppImage { path }) => path,
        _ => crate::installation::strip_deleted(&exe),
    };

    Command::new(exe)
        .args(std::env::args_os().skip(1))
        .spawn()?;
    Ok(())
}
