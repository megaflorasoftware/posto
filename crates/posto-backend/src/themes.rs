//! The themes people import: getting them from the web, and keeping them in
//! `<config dir>/themes`. What's in them is up to the caller.

use sha2::{Digest, Sha256};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::Semaphore;

use crate::Backend;

/// The largest themes embed fonts and pictures, and come to 45 megabytes.
const LARGEST_THEME: usize = 64 * 1024 * 1024;
const LARGEST_PAGE: usize = 256 * 1024;
const LARGEST_PICTURE: usize = 16 * 1024 * 1024;
/// The longest side of a theme's picture, in image pixels.
const PICTURE_SIZE: u32 = 280;
/// A small file can hold a picture that takes gigabytes.
const PICTURE_MEMORY: u64 = 200 * 1024 * 1024;
/// How long a picture is kept before looking for a newer one.
const PICTURE_AGE: Duration = Duration::from_secs(14 * 24 * 60 * 60);

/// Gets a text file from the web. `None` if there's no such file.
pub async fn download(url: String) -> Result<Option<String>, String> {
    let bytes = fetch(url, LARGEST_THEME).await?;
    Ok(bytes.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
}

/// The same for one that's never more than a few pages, such as a license.
pub async fn download_page(url: String) -> Result<Option<String>, String> {
    let bytes = fetch(url, LARGEST_PAGE).await?;
    Ok(bytes.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
}

/// The same for something that isn't worth waiting for longer than this.
pub async fn download_within(url: String, time: Duration) -> Result<Option<String>, String> {
    let answer = tokio::time::timeout(time, download(url)).await;
    answer.unwrap_or_else(|_| Err("The server didn't answer in time".to_string()))
}

/// Gets a picture from the web and makes it small enough to show a list of
/// them. Returns the file it's in, which is kept for the next time.
///
/// Only a few are fetched at a time, as a list asks for all it scrolls past.
pub async fn picture(backend: Backend, url: String) -> Result<PathBuf, String> {
    static ROOM: Semaphore = Semaphore::const_new(6);
    let name = format!("{:x}.png", Sha256::digest(&url));
    let folder = backend.dirs().cache_dir()?.join("theme-pictures");
    let file = folder.join(name);
    if is_recent(&file) {
        return Ok(file);
    }
    let _room = ROOM.acquire().await.map_err(|error| error.to_string())?;
    let bytes = match fetch(url, LARGEST_PICTURE).await {
        Ok(Some(bytes)) => bytes,
        // An old one is better than none.
        _ if file.is_file() => return Ok(file),
        Ok(None) => return Err("There's no such picture".to_string()),
        Err(error) => return Err(error),
    };
    crate::runtime::blocking(move || {
        let small = decode(&bytes)?.thumbnail(PICTURE_SIZE, PICTURE_SIZE);
        std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
        // Another window may be about the same one.
        let partial = tempfile_beside(&file);
        small
            .save_with_format(&partial, image::ImageFormat::Png)
            .map_err(|error| error.to_string())?;
        std::fs::rename(partial, &file).map_err(|error| error.to_string())?;
        Ok(file)
    })
    .await
}

fn is_recent(file: &Path) -> bool {
    let changed = std::fs::metadata(file).and_then(|file| file.modified());
    changed.is_ok_and(|changed| changed.elapsed().is_ok_and(|age| age < PICTURE_AGE))
}

fn tempfile_beside(file: &Path) -> PathBuf {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    file.with_extension(format!("{}-{count}.partial", std::process::id()))
}

fn decode(bytes: &[u8]) -> Result<image::DynamicImage, String> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(PICTURE_MEMORY);
    reader.limits(limits);
    reader.decode().map_err(|error| error.to_string())
}

async fn fetch(url: String, largest: usize) -> Result<Option<Vec<u8>>, String> {
    let client = reqwest::Client::builder()
        .user_agent("Posto")
        .connect_timeout(Duration::from_secs(20))
        // Of nothing at all. A large theme may well take minutes.
        .read_timeout(Duration::from_secs(30))
        .build()
        .map_err(|error| error.to_string())?;
    // GitHub's API otherwise answers with what it knows about a file.
    let request = client
        .get(url)
        .header("Accept", "application/vnd.github.raw, */*");
    let mut response = request.send().await.map_err(unreachable)?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(format!("The server answered {}", response.status()));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(unreachable)? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > largest {
            return Err("The file is too large".to_string());
        }
    }
    Ok(Some(bytes))
}

fn unreachable(error: reqwest::Error) -> String {
    match (error.is_connect(), error.is_timeout()) {
        (true, _) => "There's no connection to the server".to_string(),
        (_, true) => "The server stopped answering".to_string(),
        _ => error.without_url().to_string(),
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

/// Keeps a theme, with the fonts that belong to it.
pub fn save(backend: &Backend, id: &str, theme: &str, fonts: &[Vec<u8>]) -> Result<(), String> {
    let file = file(backend, id)?;
    std::fs::create_dir_all(folder(backend)?).map_err(|error| error.to_string())?;
    // The fonts of the version before stay until the new one is there, so it works
    // whenever this is interrupted.
    let folder = file.with_extension("fonts");
    let kept = save_fonts(&folder, fonts).map_err(|error| error.to_string())?;
    save_text(&file, theme)?;
    // Fonts that are left over do no harm.
    remove_others(&folder, &kept).ok();
    Ok(())
}

/// Changes what's kept of a theme, and leaves its fonts.
pub fn update(backend: &Backend, id: &str, theme: &str) -> Result<(), String> {
    save_text(&file(backend, id)?, theme)
}

fn save_text(file: &Path, theme: &str) -> Result<(), String> {
    write_whole(file, theme.as_bytes()).map_err(|error| error.to_string())
}

/// Leaves no file cut short, should this be interrupted.
fn write_whole(file: &Path, content: &[u8]) -> std::io::Result<()> {
    let partial = tempfile_beside(file);
    let written = std::fs::write(&partial, content).and_then(|()| std::fs::rename(&partial, file));
    if written.is_err() {
        std::fs::remove_file(partial).ok();
    }
    written
}

/// Adds fonts to a folder, and returns their files, which are named by what's in
/// them.
fn save_fonts(folder: &Path, fonts: &[Vec<u8>]) -> std::io::Result<Vec<PathBuf>> {
    if !fonts.is_empty() {
        std::fs::create_dir_all(folder)?;
    }
    let mut files = Vec::new();
    for font in fonts {
        let file = folder.join(format!("{:x}.ttf", Sha256::digest(font)));
        if !file.is_file() {
            write_whole(&file, font)?;
        }
        files.push(file);
    }
    Ok(files)
}

fn remove_others(folder: &Path, kept: &[PathBuf]) -> std::io::Result<()> {
    if kept.is_empty() {
        return remove_folder(folder);
    }
    for file in std::fs::read_dir(folder)?.flatten() {
        if !kept.contains(&file.path()) {
            std::fs::remove_file(file.path())?;
        }
    }
    Ok(())
}

fn remove_folder(folder: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(folder) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// The files of the fonts kept with a theme.
pub fn font_files(backend: &Backend, id: &str) -> Vec<String> {
    use crate::paths::PathExt as _;
    let Ok(theme) = file(backend, id) else {
        return Vec::new();
    };
    let files = std::fs::read_dir(theme.with_extension("fonts"));
    let files = files.into_iter().flatten().flatten();
    files
        .map(|file| file.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "ttf"))
        .map(|path| path.to_text())
        .collect()
}

/// The fonts kept with a theme, as many as can be read.
pub fn load_fonts(backend: &Backend, id: &str) -> Vec<Vec<u8>> {
    let files = font_files(backend, id).into_iter();
    files.filter_map(|path| std::fs::read(path).ok()).collect()
}

pub fn remove(backend: &Backend, id: &str) -> Result<(), String> {
    let theme = file(backend, id)?;
    match std::fs::remove_file(&theme) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.to_string()),
        _ => {}
    }
    remove_folder(&theme.with_extension("fonts")).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{block_on, AppDirs};
    use axum::http::StatusCode;
    use axum::routing::get;

    /// Serves a picture, and answers to test for.
    fn serve(picture: Vec<u8>) -> String {
        block_on(async {
            let app = axum::Router::new()
                .route("/theme.css", get(|| async { "body {}" }))
                .route("/busy", get(|| async { StatusCode::TOO_MANY_REQUESTS }))
                .route("/picture.png", get(move || async move { picture }));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            crate::runtime::spawn(async move { axum::serve(listener, app).await });
            format!("http://{address}")
        })
    }

    #[test]
    fn tells_a_missing_file_from_a_failure() {
        let server = serve(Vec::new());
        let get = |path: &str| block_on(download(format!("{server}{path}")));
        assert_eq!(get("/theme.css"), Ok(Some("body {}".to_string())));
        assert_eq!(get("/nothing"), Ok(None));
        assert!(get("/busy").unwrap_err().contains("429"));
        let too_much = block_on(fetch(format!("{server}/theme.css"), 3));
        assert_eq!(too_much.unwrap_err(), "The file is too large");
    }

    #[test]
    fn makes_pictures_small_and_keeps_them() {
        let mut png = Cursor::new(Vec::new());
        image::RgbImage::new(1000, 500)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let server = serve(png.into_inner());
        let root = tempfile::tempdir().unwrap();
        let backend = Backend::new(AppDirs::in_root(root.path()));
        let url = format!("{server}/picture.png");
        let file = block_on(picture(backend.clone(), url.clone())).unwrap();
        assert_eq!(image::image_dimensions(&file).unwrap(), (280, 140));
        let folder = std::fs::read_dir(file.parent().unwrap()).unwrap();
        assert_eq!(folder.count(), 1, "nothing else is left there");
        std::fs::write(&file, "kept").unwrap();
        block_on(picture(backend.clone(), url)).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"kept");
        assert!(block_on(picture(backend, format!("{server}/nothing"))).is_err());
    }

    #[test]
    fn keeps_fonts_with_their_theme() {
        let root = tempfile::tempdir().unwrap();
        let backend = Backend::new(AppDirs::in_root(root.path()));
        let fonts = |id| {
            let mut fonts = load_fonts(&backend, id);
            fonts.sort();
            fonts
        };
        save(&backend, "A/b", "{}", &[vec![1], vec![2]]).unwrap();
        save(&backend, "a/c", "{}", &[]).unwrap();
        update(&backend, "A/b", "{1}").unwrap();
        assert_eq!(fonts("a/B"), [[1], [2]]);
        let mut themes = load(&backend);
        themes.sort();
        assert_eq!(themes, ["{1}", "{}"]);
        // One that can't be saved leaves what was there.
        let file = file(&backend, "a/b").unwrap();
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(save(&backend, "a/b", "{}", &[vec![9]]).is_err());
        assert!(fonts("a/b").contains(&vec![1]));
        let left = std::fs::read_dir(file.parent().unwrap()).unwrap().flatten();
        let names = left.map(|file| file.file_name().into_string().unwrap());
        assert!(!names.into_iter().any(|name| name.ends_with("partial")));
        std::fs::remove_dir(&file).unwrap();
        // A newer version may have fewer.
        save(&backend, "a/b", "{}", &[vec![3]]).unwrap();
        assert_eq!(fonts("a/b"), [[3]]);
        remove(&backend, "a/b").unwrap();
        remove(&backend, "a/b").unwrap();
        assert!(fonts("a/b").is_empty() && load(&backend).len() == 1);
    }

    #[test]
    fn refuses_pictures_that_take_too_much_memory() {
        let mut png = Cursor::new(Vec::new());
        image::GrayImage::new(15_000, 15_000)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let png = png.into_inner();
        assert!(png.len() < 4 * 1024 * 1024, "{}", png.len());
        assert!(decode(&png).is_err());
    }

    #[test]
    fn keeps_themes() {
        let root = tempfile::tempdir().unwrap();
        let backend = Backend::new(AppDirs::in_root(root.path()));
        assert!(load(&backend).is_empty());
        save(&backend, "One/nord", "first", &[]).unwrap();
        save(&backend, "one/Nord", "second", &[]).unwrap();
        save(&backend, "two/nord", "third", &[]).unwrap();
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
            assert!(save(&backend, id, "", &[]).is_err(), "{id}");
        }
    }
}
