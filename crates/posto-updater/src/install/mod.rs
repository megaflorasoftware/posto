//! Installing a verified download. Each platform reads the same package the
//! Tauri updater installed, so the formats stay interchangeable.

#[cfg(unix)]
mod app_bundle;
#[cfg(unix)]
mod appimage;
#[cfg(target_os = "linux")]
mod package;
#[cfg(windows)]
mod windows;

use std::{fs::File, io::Read, path::Path};

use crate::{Download, Error, Installation, Result};

/// What the app does after [`crate::install`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Installed {
    /// The new version replaced the old one on disk. It runs after
    /// [`crate::relaunch`] or at the next launch.
    Ready,
    /// An installer is running (Windows). It closes Posto if it is still
    /// open, installs, and starts the new version, so the app quits now.
    HandedOff,
}

pub(crate) fn install(download: Download) -> Result<Installed> {
    let (dir, path, installation) = download.into_parts();
    // The download lives in `dir`, which is deleted when it drops: here at
    // the end of the install, or (Windows) once the installer has the file.
    #[cfg(not(windows))]
    let _dir = dir;
    match installation {
        #[cfg(unix)]
        Installation::MacApp { bundle } => {
            expect_format(&path, Format::Gzip)?;
            app_bundle::install(&path, &bundle)?;
            Ok(Installed::Ready)
        }
        #[cfg(unix)]
        Installation::AppImage { path: target } => {
            expect_format(&path, Format::Elf)?;
            appimage::install(&path, &target)?;
            Ok(Installed::Ready)
        }
        #[cfg(target_os = "linux")]
        Installation::Deb { .. } => {
            expect_format(&path, Format::Deb)?;
            package::install(&path, "dpkg", "-i")?;
            Ok(Installed::Ready)
        }
        #[cfg(target_os = "linux")]
        Installation::Rpm { .. } => {
            expect_format(&path, Format::Rpm)?;
            package::install(&path, "rpm", "-U")?;
            Ok(Installed::Ready)
        }
        #[cfg(windows)]
        Installation::WindowsNsis { .. } => {
            expect_format(&path, Format::Exe)?;
            windows::install(dir, &path, windows::Kind::Nsis)?;
            Ok(Installed::HandedOff)
        }
        #[cfg(windows)]
        Installation::WindowsMsi { .. } => {
            expect_format(&path, Format::Msi)?;
            windows::install(dir, &path, windows::Kind::Msi)?;
            Ok(Installed::HandedOff)
        }
        #[allow(unreachable_patterns)]
        other => Err(Error::Install(format!(
            "{} packages can't be installed on this system",
            other.installer()
        ))),
    }
}

/// The formats the feed serves, told apart by their first bytes. Checking
/// them means a mislabeled feed entry fails cleanly instead of, say, an MSI
/// install of Posto being "upgraded" with the NSIS installer into a second
/// copy.
// Each platform installs only its own formats.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    Gzip,
    Elf,
    Deb,
    Rpm,
    Exe,
    Msi,
}

impl Format {
    fn magic(self) -> &'static [u8] {
        match self {
            Format::Gzip => &[0x1f, 0x8b],
            Format::Elf => b"\x7fELF",
            Format::Deb => b"!<arch>\ndebian-binary",
            Format::Rpm => &[0xed, 0xab, 0xee, 0xdb],
            Format::Exe => b"MZ",
            Format::Msi => &[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1],
        }
    }
}

pub(crate) fn expect_format(path: &Path, format: Format) -> Result<()> {
    let magic = format.magic();
    let mut head = vec![0u8; magic.len()];
    let matches = File::open(path)?.read_exact(&mut head).is_ok() && head == magic;
    if matches {
        Ok(())
    } else {
        Err(Error::Install(format!(
            "the download is not the expected {format:?} file"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn tells_formats_apart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        File::create(&path)
            .unwrap()
            .write_all(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1, 0])
            .unwrap();
        assert!(expect_format(&path, Format::Msi).is_ok());
        assert!(expect_format(&path, Format::Exe).is_err());
        File::create(&path).unwrap().write_all(b"M").unwrap();
        assert!(expect_format(&path, Format::Exe).is_err());
    }
}
