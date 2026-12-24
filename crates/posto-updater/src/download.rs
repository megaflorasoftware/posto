use std::{
    fs::File,
    io::{BufWriter, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use tempfile::TempDir;

use crate::{
    installation::Installation, manifest::parse_version, signature::Checked, Error, Progress,
    Result, Update, USER_AGENT,
};

/// A downloaded update whose signature has been verified. It lives in a
/// temporary folder that goes away when this is dropped.
#[derive(Debug)]
pub struct Download {
    // Kept for its Drop, which deletes the folder.
    dir: TempDir,
    path: PathBuf,
    version: String,
    pub(crate) installation: Installation,
}

impl Download {
    /// The verified file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The version it installs.
    pub fn version(&self) -> &str {
        &self.version
    }

    pub(crate) fn into_parts(self) -> (TempDir, PathBuf, Installation) {
        (self.dir, self.path, self.installation)
    }
}

pub(crate) fn download(update: &Update, pubkey: &str, progress: Progress) -> Result<Download> {
    // Decoding first means a feed signed with another key fails before a
    // single byte is fetched.
    let checked = Checked::new(pubkey, &update.signature)?;
    if let Some(signed) = checked.signed_version() {
        // A file signed for one release can't be passed off as another,
        // which would otherwise let an old, vulnerable build be replayed
        // under a newer version number.
        if parse_version(signed)? != parse_version(&update.version)? {
            return Err(Error::Signature(format!(
                "the file was signed for version {signed}, not {}",
                update.version
            )));
        }
    }

    let client = reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(30))
        // Big files on slow links take as long as they take.
        .timeout(None)
        .build()?;
    let mut response = client
        .get(&update.url)
        // GitHub's API asset URLs, which tauri-action wrote into older
        // feeds, return JSON metadata without this.
        .header(reqwest::header::ACCEPT, "application/octet-stream")
        .send()?;
    if !response.status().is_success() {
        return Err(Error::Status(response.status().as_u16()));
    }
    let total = response.content_length();

    let dir = tempfile::Builder::new().prefix("posto-update-").tempdir()?;
    let path = dir.path().join(file_name(&update.url));
    let mut file = BufWriter::new(File::create(&path)?);
    let mut received: u64 = 0;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = response
            .read(&mut buf)
            .map_err(|e| Error::Network(format!("the download was interrupted: {e}")))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        received += n as u64;
        progress(received, total);
    }
    if let Some(expected) = total {
        if received != expected {
            return Err(Error::Incomplete { received, expected });
        }
    }
    file.into_inner().map_err(|e| e.into_error())?.sync_all()?;

    checked.verify_file(&path)?;

    Ok(Download {
        dir,
        path,
        version: update.version.clone(),
        installation: update.installation.clone(),
    })
}

/// The last URL segment, kept to safe characters. The installers look at
/// the content, not the name; this only makes the temp folder readable.
fn file_name(url: &str) -> String {
    let last = url
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .rsplit('/')
        .next()
        .unwrap_or_default();
    let safe: String = last
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect();
    if safe.is_empty() || safe.starts_with('.') {
        "update".to_string()
    } else {
        safe
    }
}

#[cfg(test)]
mod tests {
    use super::file_name;

    #[test]
    fn names_the_file_after_the_url() {
        assert_eq!(
            file_name("https://github.com/o/r/releases/download/v1/Posto_1_x64-setup.exe"),
            "Posto_1_x64-setup.exe"
        );
        assert_eq!(
            file_name("https://api.github.com/repos/o/r/releases/assets/77"),
            "77"
        );
        assert_eq!(file_name("https://example.com/../..?x=1"), "update");
    }
}
