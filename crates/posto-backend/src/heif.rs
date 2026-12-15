//! Turning the HEIC photos phones take into JPEGs a site can show. The app in
//! a web view does this with a canvas; this is for the app without one.

use crate::fs::{decode_oriented_image, probe_image_is_heif};
use crate::Backend;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

const QUALITY: u8 = 92;

static COUNT: AtomicUsize = AtomicUsize::new(0);

/// Converted JPEGs and the originals they came from.
static CONVERTED: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

/// The original a converted JPEG came from. Converting drops a photo's
/// metadata, so the date it was taken has to be read from there.
pub fn converted_from(path: &str) -> Option<String> {
    let converted = CONVERTED.lock().unwrap_or_else(PoisonError::into_inner);
    converted.as_ref()?.get(path).cloned()
}

/// A path to import `path` from: a JPEG made from it when it's a HEIC photo,
/// and the same path otherwise. Goes by content, since names can be wrong.
pub fn prepare_image_source(backend: &Backend, path: String) -> Result<String, String> {
    if !probe_image_is_heif(path.clone())? {
        return Ok(path);
    }
    let imports = backend
        .dirs()
        .cache_dir()
        .map_err(|error| format!("Could not locate app cache: {error}"))?
        .join("image-imports");
    let failed = |error: std::io::Error| format!("Could not prepare the image for import: {error}");
    std::fs::create_dir_all(&imports).map_err(failed)?;
    // Its own folder, so the JPEG can keep the photo's name.
    let since = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let folder = imports.join(format!("heic-{}-{count}", since.as_nanos()));
    std::fs::create_dir(&folder).map_err(failed)?;
    let source = Path::new(&path);
    let stem = source.file_stem().unwrap_or("image".as_ref());
    let mut name = stem.to_os_string();
    name.push(".jpg");
    let destination = folder.join(name);
    if let Err(error) = convert(source, &folder, &destination) {
        let _ = std::fs::remove_dir_all(folder);
        return Err(error);
    }
    let converted = destination.to_string_lossy().into_owned();
    CONVERTED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default()
        .insert(converted.clone(), path);
    Ok(converted)
}

/// Encodes the pixels alone, the right way up: whatever else the photo holds,
/// such as where it was taken, must not end up on a site.
fn convert(source: &Path, folder: &Path, destination: &Path) -> Result<(), String> {
    let decoded = decode(source, folder)?;
    let (image, _) = decode_oriented_image(&decoded)?;
    let _ = std::fs::remove_file(decoded);
    let failed = |error: String| format!("Could not convert the image to JPEG: {error}");
    let mut file = std::io::BufWriter::new(
        std::fs::File::create(destination).map_err(|error| failed(error.to_string()))?,
    );
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, QUALITY)
        .encode_image(&image.into_rgb8())
        .map_err(|error| failed(error.to_string()))?;
    std::io::Write::flush(&mut file).map_err(|error| failed(error.to_string()))
}

/// Has the system decode the photo, into a format the `image` crate reads.
#[cfg(target_os = "macos")]
fn decode(source: &Path, folder: &Path) -> Result<PathBuf, String> {
    let decoded = folder.join("decoded");
    // Colors are matched to sRGB, since the JPEG won't say what they're in.
    let output = std::process::Command::new("/usr/bin/sips")
        .args(["-s", "format", "jpeg", "-s", "formatOptions", "100"])
        .args([
            "-m",
            "/System/Library/ColorSync/Profiles/sRGB Profile.icc",
        ])
        .arg(source)
        .arg("--out")
        .arg(&decoded)
        .output()
        .map_err(|error| format!("Could not decode the selected image: {error}"))?;
    if output.status.success() && decoded.is_file() {
        Ok(decoded)
    } else {
        Err("Could not decode the selected image.".to_string())
    }
}

#[cfg(not(target_os = "macos"))]
fn decode(_: &Path, _: &Path) -> Result<PathBuf, String> {
    Err("HEIC photos can't be imported on this system. Save it as a JPEG first.".to_string())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use crate::AppDirs;

    #[test]
    fn heic_photos_become_jpegs_without_metadata() {
        let temp = tempfile::tempdir().unwrap();
        let png = temp.path().join("photo.png");
        image::RgbImage::from_pixel(64, 32, image::Rgb([200, 40, 40]))
            .save(&png)
            .unwrap();
        // Named as phones sometimes hand them over.
        let photo = temp.path().join("IMG_1.jpeg");
        let made = std::process::Command::new("/usr/bin/sips")
            .args(["-s", "format", "heic", "-s", "description", "secret place"])
            .arg(&png)
            .arg("--out")
            .arg(&photo)
            .output()
            .unwrap();
        assert!(made.status.success());
        let path = photo.to_string_lossy().into_owned();
        if !probe_image_is_heif(path.clone()).unwrap() {
            eprintln!("this Mac can't write HEIC, so there is nothing to convert");
            return;
        }

        let backend = Backend::new(AppDirs::in_root(&temp.path().join("app")));
        let converted = prepare_image_source(&backend, path.clone()).unwrap();
        assert!(converted.ends_with("/IMG_1.jpg"));
        assert_eq!(converted_from(&converted), Some(path));
        let image = image::open(&converted).unwrap().into_rgb8();
        assert_eq!(image.dimensions(), (64, 32));
        let pixel = image.get_pixel(30, 15);
        assert!(pixel[0] > 180 && pixel[1] < 70, "{pixel:?}");
        let bytes = std::fs::read(&converted).unwrap();
        assert!(!bytes.windows(6).any(|window| window == b"secret"));
        assert!(!bytes.windows(4).any(|window| window == b"Exif"));

        let plain = png.to_string_lossy().into_owned();
        assert_eq!(prepare_image_source(&backend, plain.clone()), Ok(plain));
    }
}
