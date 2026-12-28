//! A Prettier of Posto's own, for sites that configure it without installing it, as
//! editors with a Prettier extension allow.

use crate::Backend;
use base64::Engine as _;
use sha2::{Digest as _, Sha512};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Mutex, PoisonError};

const VERSION: &str = "3.10.3";
/// The `integrity` that npm's registry has for it.
const SHA512: &str =
    "BTnIlluKDaNehpeqxmLdnGWzqQymkp9A7bk0oPcKBeXaTGreVa0Kc/Wmu/T1baKNCbxvDPBVCaRP4ZGCfL16QA==";

fn folder(backend: &Backend) -> Option<PathBuf> {
    let data = backend.dirs().data_dir().ok()?;
    Some(data.join("prettier").join(VERSION))
}

/// Its script, for Node to run, once it has been downloaded.
pub(super) fn installed(backend: &Backend) -> Option<PathBuf> {
    let script = folder(backend)?.join("bin/prettier.cjs");
    script.is_file().then_some(script)
}

/// Downloads it, unless it's there. Blocks.
pub(super) fn install(backend: &Backend) -> Result<(), String> {
    static INSTALLING: Mutex<()> = Mutex::new(());
    let _one = INSTALLING.lock().unwrap_or_else(PoisonError::into_inner);
    if installed(backend).is_some() {
        return Ok(());
    }
    let folder = folder(backend).ok_or("No app data directory available")?;
    let failed = |what: &str| format!("Prettier couldn't be {what}");
    let parent = folder.parent().unwrap_or(&folder);
    std::fs::create_dir_all(parent).map_err(|_| failed("saved"))?;
    // Everything is made beside its place, so what's in there is always whole.
    let partial = tempfile_in(parent).map_err(|_| failed("saved"))?;
    let archive = partial.join("prettier.tgz");
    let url = format!("https://registry.npmjs.org/prettier/-/prettier-{VERSION}.tgz");
    // Both come with macOS, Windows 10 and almost every Linux.
    let result = Command::new("curl")
        .args(["-fsSL", "--retry", "2", "--max-time", "120", "-o"])
        .arg(&archive)
        .arg(&url)
        .status()
        .is_ok_and(|status| status.success())
        .then_some(())
        .ok_or_else(|| failed("downloaded"))
        .and_then(|()| {
            let bytes = std::fs::read(&archive).map_err(|_| failed("downloaded"))?;
            let digest = base64::engine::general_purpose::STANDARD.encode(Sha512::digest(&bytes));
            if digest != SHA512 {
                return Err(failed("verified after downloading it"));
            }
            let unpacked = Command::new("tar")
                .arg("-xzf")
                .arg(&archive)
                .arg("-C")
                .arg(&partial)
                .status()
                .is_ok_and(|status| status.success());
            if !unpacked {
                return Err(failed("unpacked"));
            }
            let moved = std::fs::rename(partial.join("package"), &folder);
            // Another Posto can have been faster.
            match moved.is_ok() || installed(backend).is_some() {
                true => Ok(()),
                false => Err(failed("saved")),
            }
        });
    let _ = std::fs::remove_dir_all(&partial);
    result
}

/// An empty folder that nothing else uses.
fn tempfile_in(parent: &std::path::Path) -> std::io::Result<PathBuf> {
    let folder = parent.join(format!(".partial-{}", std::process::id()));
    std::fs::create_dir_all(&folder)?;
    Ok(folder)
}
