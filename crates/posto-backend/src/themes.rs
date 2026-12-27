//! The themes people import: getting them from the web, and keeping them in
//! `<config dir>/themes`. What's in them is up to the caller.

use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::time::Duration;

use crate::Backend;

/// The largest themes embed fonts and pictures, and come to a few megabytes.
const MAX_BYTES: usize = 16 * 1024 * 1024;
/// The longest side of a theme's picture, in image pixels.
const PICTURE_SIZE: u32 = 280;

/// Gets a text file from the web. `None` if there's no such file.
pub async fn download(url: String) -> Result<Option<String>, String> {
    let bytes = fetch(url).await?;
    Ok(bytes.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
}

/// Gets a picture from the web and makes it small enough to show a list of
/// them. Returns the file it's in, which is kept for the next time.
pub async fn picture(backend: &Backend, url: String) -> Result<PathBuf, String> {
    let name = format!("{:x}.png", Sha256::digest(&url));
    let folder = backend.dirs().cache_dir()?.join("theme-pictures");
    let file = folder.join(name);
    if file.is_file() {
        return Ok(file);
    }
    let bytes = fetch(url).await?.ok_or("There's no such picture")?;
    crate::runtime::blocking(move || {
        let small = posto_images::decode_bytes(&bytes)?.thumbnail(PICTURE_SIZE, PICTURE_SIZE);
        std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
        small.save(&file).map_err(|error| error.to_string())?;
        Ok(file)
    })
    .await
}

async fn fetch(url: String) -> Result<Option<Vec<u8>>, String> {
    let client = reqwest::Client::builder()
        .user_agent("Posto")
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|error| error.to_string())?;
    let mut response = client.get(url).send().await.map_err(unreachable)?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(format!("The server answered {}", response.status()));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(unreachable)? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > MAX_BYTES {
            return Err("The file is too large".to_string());
        }
    }
    Ok(Some(bytes))
}

fn unreachable(error: reqwest::Error) -> String {
    match error.is_connect() || error.is_timeout() {
        true => "There's no connection to the server".to_string(),
        false => error.without_url().to_string(),
    }
}

fn folder(backend: &Backend) -> Result<PathBuf, String> {
    Ok(backend.dirs().config_dir()?.join("themes"))
}

/// Where the theme of a repository, `owner/name`, is kept.
fn file(backend: &Backend, id: &str) -> Result<PathBuf, String> {
    let name = id.to_lowercase().replace('/', ".");
    let valid = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
    if name.is_empty() || name.starts_with('.') || !name.bytes().all(valid) {
        return Err(format!("{id} isn't the name of a theme"));
    }
    Ok(folder(backend)?.join(format!("{name}.json")))
}

/// All that were saved, in no particular order.
pub fn load(backend: &Backend) -> Vec<String> {
    let Ok(files) =
        folder(backend).and_then(|dir| std::fs::read_dir(dir).map_err(|error| error.to_string()))
    else {
        return Vec::new();
    };
    files
        .flatten()
        .map(|file| file.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .collect()
}

pub fn save(backend: &Backend, id: &str, theme: &str) -> Result<(), String> {
    let file = file(backend, id)?;
    std::fs::create_dir_all(folder(backend)?).map_err(|error| error.to_string())?;
    // Not a file cut short, should this be interrupted.
    let partial = file.with_extension("partial");
    std::fs::write(&partial, theme).map_err(|error| error.to_string())?;
    std::fs::rename(partial, file).map_err(|error| error.to_string())
}

pub fn remove(backend: &Backend, id: &str) -> Result<(), String> {
    match std::fs::remove_file(file(backend, id)?) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AppDirs;

    #[test]
    fn keeps_themes() {
        let root = tempfile::tempdir().unwrap();
        let backend = Backend::new(AppDirs::in_root(root.path()));
        assert!(load(&backend).is_empty());
        save(&backend, "One/nord", "first").unwrap();
        save(&backend, "one/Nord", "second").unwrap();
        save(&backend, "two/nord", "third").unwrap();
        let mut themes = load(&backend);
        themes.sort();
        assert_eq!(themes, ["second", "third"]);
        remove(&backend, "one/nord").unwrap();
        remove(&backend, "one/nord").unwrap();
        assert_eq!(load(&backend), ["third"]);
    }

    #[test]
    fn stays_in_its_folder() {
        let root = tempfile::tempdir().unwrap();
        let backend = Backend::new(AppDirs::in_root(root.path()));
        for id in ["../settings", "a\\b", "", "a b"] {
            assert!(save(&backend, id, "").is_err(), "{id}");
        }
    }
}
