//! The file system as the editor sees it: the sidebar's file groups, text
//! files, media folders and image-library pairs, imports, and thumbnails.
//! Every function blocks; call them off the UI thread.

use fs2::FileExt;
use posto_core::frontmatter::{can_have_frontmatter, FrontmatterFormat};
use posto_core::project::detect::detect_project;
use posto_core::project::detect::project_files;
use posto_core::project::folders::{has_pages, is_build_folder, is_package_folder};
use posto_core::project::Project;
use posto_core::schema::matching::CONTENT_EXTENSIONS;
pub use posto_core::{FileEntry, FileGroup};
use serde::{Deserialize, Serialize};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

use crate::front_matter::{front_matter, prepare};
use crate::paths::PathExt as _;
use crate::{Backend, NativeIo};

#[cfg(feature = "mobile")]
const MAX_THUMBNAIL_CACHE_BYTES: u64 = 48 * 1024 * 1024;
#[cfg(not(feature = "mobile"))]
const MAX_THUMBNAIL_CACHE_BYTES: u64 = 96 * 1024 * 1024;

static TRANSACTION_TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// The start of a text file, enough to say which frontmatter it has.
fn read_opening(path: &Path) -> Option<String> {
    let mut opening = Vec::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(256).read_to_end(&mut opening).ok()?;
    Some(String::from_utf8_lossy(&opening).into_owned())
}

/// A file's scalar frontmatter by the names that templates have for it, for
/// sidebar labels and sort keys.
fn frontmatter_scalars(path: &str) -> Option<std::collections::BTreeMap<String, String>> {
    let scalars = front_matter(path)?.scalars.clone();
    (!scalars.is_empty()).then(|| scalars.into_iter().collect())
}

/// The frontmatter format most of the content files under
/// `dir` that `accept` takes start with; `None` when none has frontmatter. Blocks.
pub fn frontmatter_format(dir: &str, accept: impl Fn(&str) -> bool) -> Option<FrontmatterFormat> {
    let mut files = Vec::new();
    collect_dir_files(Path::new(dir), &[], &[], &mut files);
    let mut counts = std::collections::BTreeMap::new();
    let accepted = |path: &str| can_have_frontmatter(path) && accept(path);
    for file in files.iter().filter(|file| accepted(&file.path)) {
        let opening = read_opening(Path::new(&file.path));
        if let Some(format) = opening.as_deref().and_then(FrontmatterFormat::of_opening) {
            *counts.entry(format).or_insert(0usize) += 1;
        }
    }
    // The first of equals, which is YAML before the others.
    counts
        .into_iter()
        .rev()
        .max_by_key(|(_, count)| *count)
        .map(|(format, _)| format)
}

/// Display label from frontmatter: `title:`, else `name:`.
fn frontmatter_title(
    frontmatter: Option<&std::collections::BTreeMap<String, String>>,
) -> Option<String> {
    let pairs = frontmatter?;
    pairs.get("title").or_else(|| pairs.get("name")).cloned()
}

/// Whether the folder `name` in `dir` has installed packages, or is what a
/// project in `dir` was built into. `top` is for the site's own folder, which
/// can be a project without a file that says so.
fn is_skipped(dir: &Path, name: &str, top: bool) -> bool {
    if !is_build_folder(name) {
        return is_package_folder(name);
    }
    if !top && !project_files().any(|file| dir.join(file).exists()) {
        return false;
    }
    let root = dir.to_text();
    let project = detect_project(&root, &NativeIo);
    !project.is_ok_and(|project| has_pages(&project.into(), &root, name, &NativeIo))
}

/// What the site's framework writes when it builds, as full paths.
fn output_paths(root: &str) -> Vec<PathBuf> {
    // Without knowing the framework, everything is listed.
    let Ok(project) = detect_project(root, &NativeIo) else {
        return Vec::new();
    };
    Project::from(project)
        .output_paths(root, &NativeIo)
        .iter()
        .map(|path| Path::new(root).join(path))
        .collect()
}

/// What in the site isn't its own, as full paths: what its framework writes
/// when it builds, and packages it fetched.
fn foreign_paths(root: &str) -> Vec<PathBuf> {
    let mut paths = output_paths(root);
    let Ok(project) = detect_project(root, &NativeIo) else {
        return paths;
    };
    for folder in Project::from(project).package_folders(root, &NativeIo) {
        paths.extend(fetched_packages(root, &Path::new(root).join(folder)));
    }
    paths
}

/// The packages in a folder that git doesn't keep with the site: they have a
/// repository of their own, as submodules do, or are ignored. The others are
/// part of the site, so whoever edits it may well edit them.
fn fetched_packages(root: &str, folder: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let packages = entries
        .map(|entry| entry.path())
        .filter(|path| path.is_dir());
    let (mut fetched, kept): (Vec<_>, Vec<_>) =
        packages.partition(|path| path.join(".git").exists());
    if !kept.is_empty() {
        let kept = kept.iter().map(|path| path.to_text()).collect();
        let ignored = crate::git::ignored_paths(root.to_string(), kept);
        fetched.extend(ignored.unwrap_or_default().into_iter().map(PathBuf::from));
    }
    fetched
}

fn collect_groups(
    root: &Path,
    dir: &Path,
    output: &[PathBuf],
    is_entry: &dyn Fn(&str) -> bool,
    groups: &mut Vec<FileGroup>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<FileEntry> = Vec::new();
    let mut subdirs: Vec<std::path::PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            if !is_skipped(dir, &name, dir == root) && !output.contains(&path) {
                subdirs.push(path);
            }
        } else {
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            // Code (.ts, .css, config files, …) isn't content, unless a
            // collection says so.
            let file = path.to_text();
            if CONTENT_EXTENSIONS.contains(&ext.as_str()) || is_entry(&file) {
                files.push(FileEntry {
                    name,
                    path: file,
                    ..FileEntry::default()
                });
            }
        }
    }
    if !files.is_empty() {
        groups.push(FileGroup {
            label: dir.strip_prefix(root).unwrap_or(dir).to_text(),
            path: dir.to_text(),
            kind: None,
            files,
            data_collection: None,
        });
    }
    for sub in subdirs {
        collect_groups(root, &sub, output, is_entry, groups);
    }
}

/// The sidebar: one flat group per folder under `root` that directly holds
/// text files (each `label` is the folder relative to `root`, "" for the
/// root itself), leaving out what its framework's builds write and packages
/// it fetched, sorted by
/// label, then one `kind: "styles"` group with every
/// stylesheet. Files sort by frontmatter title, else name.
pub fn list_files(root: String) -> Result<Vec<FileGroup>, String> {
    list_entry_files(root, &|_| false)
}

/// [`list_files`], with the files of other types that collections have:
/// `is_entry` says which those are, by their path.
pub fn list_entry_files(
    root: String,
    is_entry: &dyn Fn(&str) -> bool,
) -> Result<Vec<FileGroup>, String> {
    let path = Path::new(&root);
    if !path.is_dir() {
        return Err(format!("Not a directory: {root}"));
    }
    let mut groups = Vec::new();
    let output = foreign_paths(&root);
    collect_groups(path, path, &output, is_entry, &mut groups);
    let files = groups.iter().flat_map(|group| &group.files);
    prepare(&files.map(|file| file.path.clone()).collect::<Vec<_>>());
    for group in &mut groups {
        for file in &mut group.files {
            file.frontmatter = frontmatter_scalars(&file.path);
            file.title = frontmatter_title(file.frontmatter.as_ref());
        }
        // Sort by what the sidebar displays: frontmatter title, else filename.
        // Of the same title, `index.md` comes before `index.fr.md`, and not
        // whichever the disk lists first.
        group.files.sort_by_cached_key(|file| {
            let shown = file.title.as_ref().unwrap_or(&file.name).to_lowercase();
            let path = Path::new(&file.path).with_extension("");
            (shown, path, file.path.clone())
        });
    }
    // Root files first, then directories alphabetically by their path label.
    groups.sort_by(|a, b| a.label.cmp(&b.label));
    // All stylesheets in the tree form one flat "Styles" section, appended
    // last so it lands at the bottom of the sidebar.
    let mut styles = Vec::new();
    collect_dir_files(path, &["css".to_string()], &output, &mut styles);
    if !styles.is_empty() {
        styles.sort_by_key(|f| f.name.to_lowercase());
        groups.push(FileGroup {
            label: "Styles".to_string(),
            path: root.clone(),
            kind: Some("styles".to_string()),
            files: styles,
            data_collection: None,
        });
    }
    Ok(groups)
}

fn collect_dir_files(
    dir: &Path,
    extensions: &[String],
    output: &[PathBuf],
    out: &mut Vec<FileEntry>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            if !is_skipped(dir, &name, false) && !output.contains(&path) {
                collect_dir_files(&path, extensions, output, out);
            }
        } else {
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if extensions.is_empty() || extensions.iter().any(|e| e == &ext) {
                out.push(FileEntry {
                    name,
                    path: path.to_text(),
                    ..FileEntry::default()
                });
            }
        }
    }
}

/// A file of a site, as [`site_files`] finds it.
pub struct SiteFile {
    pub path: String,
    pub size: u64,
    /// In a repository of its own inside of the site's, such as a theme.
    pub separate: bool,
}

/// Every file of the site at `root` but for hidden folders, installed
/// packages, and what its framework's builds write. Folders that are links
/// aren't followed.
pub fn site_files(root: &str) -> Vec<SiteFile> {
    fn collect(
        root: &Path,
        dir: &Path,
        output: &[PathBuf],
        separate: bool,
        files: &mut Vec<SiteFile>,
    ) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                let skipped = name.starts_with('.') || is_skipped(dir, &name, dir == root);
                if !skipped && !output.contains(&path) {
                    let separate = separate || path.join(".git").exists();
                    collect(root, &path, output, separate, files);
                }
            } else if let Ok(metadata) = std::fs::metadata(&path) {
                if metadata.is_file() {
                    files.push(SiteFile {
                        path: path.to_text(),
                        size: metadata.len(),
                        separate,
                    });
                }
            }
        }
    }
    let mut files = Vec::new();
    let top = Path::new(root);
    collect(top, top, &output_paths(root), false, &mut files);
    files.sort_by(|a, b| a.path.cmp(&b.path));
    files
}

/// Lists files under `dir` recursively, filtered by extension (any file when
/// `extensions` is empty). Used by media browsers, whose files (images) are
/// outside `list_files`'s text-only view.
pub fn list_dir_files(dir: String, extensions: Vec<String>) -> Result<Vec<FileEntry>, String> {
    let path = Path::new(&dir);
    if !path.is_dir() {
        return Err(format!("Not a directory: {dir}"));
    }
    let mut files = Vec::new();
    collect_dir_files(path, &extensions, &[], &mut files);
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

/// Lists files when a directory exists. Absence is an expected `None`, while
/// permission and other I/O failures remain errors the frontend can surface.
pub fn list_dir_files_optional(
    dir: String,
    extensions: Vec<String>,
) -> Result<Option<Vec<FileEntry>>, String> {
    let path = Path::new(&dir);
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_dir() => list_dir_files(dir, extensions).map(Some),
        Ok(_) => Err(format!("Not a directory: {dir}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("Failed to inspect {dir}: {error}")),
    }
}

/// Checks path metadata without reading directory contents. Missing paths are
/// expected; permissions and other metadata failures remain actionable errors.
pub fn path_exists(path: String, kind: Option<String>) -> Result<bool, String> {
    let metadata = match std::fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("Failed to inspect {path}: {error}")),
    };
    match kind.as_deref() {
        Some("file") => Ok(metadata.is_file()),
        Some("directory") => Ok(metadata.is_dir()),
        Some(other) => Err(format!("Unknown path kind: {other}")),
        None => Ok(true),
    }
}

fn cached_image_thumbnail(
    cache_root: &Path,
    source: &Path,
    max_width: u32,
    max_height: u32,
) -> Result<PathBuf, String> {
    let max_width = max_width.clamp(1, 2048);
    let max_height = max_height.clamp(1, 2048);
    let metadata = source
        .metadata()
        .map_err(|error| format!("Could not inspect {}: {error}", source.display()))?;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let mut hasher = DefaultHasher::new();
    source.hash(&mut hasher);
    max_width.hash(&mut hasher);
    max_height.hash(&mut hasher);
    // Goes up when previews are made differently, so old ones aren't reused.
    2u32.hash(&mut hasher);
    let source_key = format!("{:016x}", hasher.finish());
    let mut revision_hasher = DefaultHasher::new();
    metadata.len().hash(&mut revision_hasher);
    modified.hash(&mut revision_hasher);
    let revision = revision_hasher.finish();
    let cache_directory = cache_root.join("image-thumbnails");
    let destination = cache_directory.join(format!("{source_key}-{revision:016x}.png"));
    if destination.is_file() {
        return Ok(destination);
    }

    std::fs::create_dir_all(&cache_directory)
        .map_err(|error| format!("Could not create thumbnail cache: {error}"))?;
    let (image, _) = decode_oriented_image(source)?;
    // Small images stay as they are rather than being blown up.
    let preview = if image.width() <= max_width && image.height() <= max_height {
        image
    } else {
        image.thumbnail(max_width, max_height)
    };
    preview
        .save_with_format(&destination, image::ImageFormat::Png)
        .map_err(|error| {
            format!(
                "Could not cache thumbnail for {}: {error}",
                source.display()
            )
        })?;
    if let Ok(entries) = std::fs::read_dir(&cache_directory) {
        for entry in entries.flatten() {
            let path = entry.path();
            let is_previous_revision = path != destination
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(&source_key));
            if is_previous_revision {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    prune_thumbnail_cache(&cache_directory);
    Ok(destination)
}

pub(crate) fn decode_oriented_image(
    source: &Path,
) -> Result<(image::DynamicImage, image::ImageFormat), String> {
    use image::ImageDecoder;

    let reader = image::ImageReader::open(source)
        .map_err(|error| format!("Could not open {}: {error}", source.display()))?
        .with_guessed_format()
        .map_err(|error| format!("Could not identify {}: {error}", source.display()))?;
    let format = reader
        .format()
        .ok_or_else(|| format!("Could not identify image format for {}", source.display()))?;
    let mut decoder = reader
        .into_decoder()
        .map_err(|error| format!("Could not decode {}: {error}", source.display()))?;
    let orientation = decoder.orientation().map_err(|error| {
        format!(
            "Could not read orientation for {}: {error}",
            source.display()
        )
    })?;
    let mut image = image::DynamicImage::from_decoder(decoder)
        .map_err(|error| format!("Could not decode {}: {error}", source.display()))?;
    image.apply_orientation(orientation);
    Ok((image, format))
}

fn prune_thumbnail_cache(directory: &Path) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut files = entries
        .flatten()
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            metadata.is_file().then(|| {
                (
                    entry.path(),
                    metadata.len(),
                    metadata.modified().unwrap_or(UNIX_EPOCH),
                )
            })
        })
        .collect::<Vec<_>>();
    let mut total = files.iter().map(|(_, length, _)| length).sum::<u64>();
    if total <= MAX_THUMBNAIL_CACHE_BYTES {
        return;
    }
    files.sort_by_key(|(_, _, modified)| *modified);
    for (path, length, _) in files {
        if total <= MAX_THUMBNAIL_CACHE_BYTES {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            total = total.saturating_sub(length);
        }
    }
}

/// Generates a bounded image preview once and returns its cache path. The
/// source size and modification timestamp form part of the key, so edits
/// naturally produce a fresh URL without loading stale webview cache data.
pub fn image_thumbnail(
    backend: &Backend,
    path: String,
    max_width: u32,
    max_height: u32,
) -> Result<String, String> {
    let cache_root = backend
        .dirs()
        .cache_dir()
        .map_err(|error| format!("Could not locate app cache: {error}"))?;
    cached_image_thumbnail(&cache_root, Path::new(&path), max_width, max_height)
        .map(|path| path.to_text())
}

fn collect_directories(dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() && !name.starts_with('.') && !is_skipped(dir, &name, false) {
            out.push(path.to_text());
            collect_directories(&path, out);
        }
    }
}

/// Lists visible directories under `dir` recursively, including empty ones.
pub fn list_directories(dir: String) -> Result<Vec<String>, String> {
    let path = Path::new(&dir);
    if !path.is_dir() {
        return Err(format!("Not a directory: {dir}"));
    }
    let mut directories = Vec::new();
    collect_directories(path, &mut directories);
    directories.sort();
    Ok(directories)
}

/// Lists only visible immediate child directories. Used by bounded folder
/// browsers that navigate one level at a time without walking the repository.
pub fn list_child_directories(dir: String) -> Result<Vec<String>, String> {
    let path = Path::new(&dir);
    if !path.is_dir() {
        return Err(format!("Not a directory: {dir}"));
    }
    let mut directories = std::fs::read_dir(path)
        .map_err(|error| format!("Failed to read {dir}: {error}"))?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            (entry.path().is_dir() && !name.starts_with('.') && !is_skipped(path, &name, false))
                .then(|| entry.path().to_text())
        })
        .collect::<Vec<_>>();
    directories.sort();
    Ok(directories)
}

/// Why a file couldn't be read, for the user.
fn read_error(path: &str, error: std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::InvalidData => format!(
            "{path} isn't UTF-8 text, which is all Posto can read. \
             Another app may have saved it in another encoding."
        ),
        _ => format!("Failed to read {path}: {error}"),
    }
}

pub fn read_text_file(path: String) -> Result<String, String> {
    std::fs::read_to_string(&path).map_err(|error| read_error(&path, error))
}

/// Reads a UTF-8 text file when present. Absence is expected; all other I/O
/// failures reject so callers never confuse an unreadable config with none.
pub fn read_text_file_optional(path: String) -> Result<Option<String>, String> {
    match std::fs::read_to_string(&path) {
        Ok(content) => Ok(Some(content)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(read_error(&path, error)),
    }
}

/// Whether `path` is in a repository's `.git`, or is that. What's written there can start
/// programs, and a site can name it as one of its folders or have a link to it, so nothing
/// that a site has a say in may change it.
fn is_gits_own(path: &Path) -> bool {
    // As much of it as is there. Links in that can lead anywhere.
    let there = path
        .ancestors()
        .find_map(|part| Some((part, part.canonicalize().ok()?)));
    let Some((part, found)) = there else {
        return false;
    };
    let missing = path.strip_prefix(part).unwrap_or(path);
    // A folder that isn't there would be made, and the way back from it isn't known yet.
    if missing
        .components()
        .any(|part| part == Component::ParentDir)
    {
        return true;
    }
    let path = found.join(missing);
    // Repositories can be kept in the `.git` of another.
    let mut folders = path.ancestors().skip(1);
    let root = folders.find(|folder| folder.join(".git").exists());
    let inside = root.and_then(|root| path.strip_prefix(root).ok());
    let mut parts = inside.unwrap_or(&path).components();
    parts.any(|part| part.as_os_str().eq_ignore_ascii_case(".git"))
}

/// Fails if a file or folder at `path` would be in git's own folder. What a link at `path`
/// itself leads to doesn't matter, as for renaming or deleting that.
pub fn refuse_gits_own(path: &Path) -> Result<(), String> {
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty());
    let name = path.file_name().unwrap_or_default();
    if folder.is_some_and(|folder| is_gits_own(&folder.join(".posto-probe")))
        || name.eq_ignore_ascii_case(".git")
    {
        return Err(format!("{} belongs to git", path.display()));
    }
    Ok(())
}

/// The file that `path` stands for, if it's a link: also when that is gone. Fails for one
/// of git's own.
pub(crate) fn link_target(path: &Path) -> std::io::Result<PathBuf> {
    let target = followed(path)?;
    if is_gits_own(&target) {
        return Err(std::io::Error::other("it belongs to git"));
    }
    Ok(target)
}

fn followed(path: &Path) -> std::io::Result<PathBuf> {
    // As many as Linux follows.
    const MOST: usize = 40;
    let mut path = path.to_path_buf();
    for _ in 0..MOST {
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_symlink() => {
                let target = std::fs::read_link(&path)?;
                path = path.parent().unwrap_or(Path::new("")).join(target);
            }
            _ => return Ok(path),
        }
    }
    Err(std::io::Error::other("its links lead in a circle"))
}

/// Writes a file in one step. A link stays one, and its file is written. A
/// file that may not be written to is left alone, and others keep their
/// permissions.
pub fn write_text_file(path: String, content: String) -> Result<(), String> {
    use std::io::Write as _;
    // Write to a sibling temp file and rename it over the target so file
    // watchers (e.g. the site's dev server) see one atomic change instead of
    // a truncate followed by a write — a truncate-then-write can trigger two
    // hot reloads in a row.
    let target =
        &link_target(Path::new(&path)).map_err(|e| format!("Failed to write {path}: {e}"))?;
    let permissions = writable_permissions(target).map_err(|error| match error.kind() {
        std::io::ErrorKind::PermissionDenied => format!("{path} is read-only, so it wasn't saved."),
        _ => format!("Failed to write {path}: {error}"),
    })?;
    // Settings writes target files in directories that may not exist yet
    // (`.posto/collections/…`); create them rather than failing.
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Failed to write {path}: {e}"))?;
    }
    let file_name = target
        .file_name()
        .ok_or_else(|| format!("Invalid path: {path}"))?
        .to_string_lossy();
    let (tmp, file) =
        temporary(target, &file_name).map_err(|e| format!("Failed to write {path}: {e}"))?;
    let written = { file }
        .write_all(content.as_bytes())
        .and_then(|()| match permissions {
            Some(permissions) => std::fs::set_permissions(&tmp, permissions),
            None => Ok(()),
        })
        .and_then(|()| std::fs::rename(&tmp, target));
    written.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Failed to write {path}: {e}")
    })
}

/// A new file next to `target`. A site can come with a link in its place, which would have
/// anything else written, so it's never one that's there.
fn temporary(target: &Path, name: &str) -> std::io::Result<(PathBuf, std::fs::File)> {
    use std::hash::{BuildHasher as _, RandomState};
    const TRIES: usize = 20;
    let mut result = Err(std::io::ErrorKind::AlreadyExists.into());
    for _ in 0..TRIES {
        // Each of these starts with other keys.
        let random = RandomState::new().hash_one(name);
        // Without the name, which can be as long as names can get.
        let path = target.with_file_name(format!(".{random:x}.posto-tmp"));
        let mut options = std::fs::OpenOptions::new();
        result = options
            .write(true)
            .create_new(true)
            .open(&path)
            .map(|file| (path, file));
        match &result {
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            _ => break,
        }
    }
    result
}

/// The permissions of a file that's to be replaced, if it's there. Replacing
/// it takes none, so this asks whether writing to it would do.
fn writable_permissions(path: &Path) -> std::io::Result<Option<std::fs::Permissions>> {
    let permissions = match std::fs::metadata(path) {
        Ok(metadata) => metadata.permissions(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if permissions.readonly() {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    std::fs::OpenOptions::new().write(true).open(path)?;
    Ok(Some(permissions))
}

/// The sidebar hides dotfiles, so creating one (e.g. a filename template
/// expanding to a bare ".mdx") would leave an invisible orphan.
fn reject_hidden(path: &str) -> Result<(), String> {
    let name = Path::new(path).file_name().map(|n| n.to_string_lossy());
    match name {
        Some(name) if !name.starts_with('.') => Ok(()),
        _ => Err(format!("Refusing to create a hidden file: {path}")),
    }
}

/// Creates a new file, failing if one already exists at `path` — the "new
/// file" flow must never silently overwrite existing content.
pub fn create_text_file(path: String, content: String) -> Result<(), String> {
    use std::io::Write;
    reject_hidden(&path)?;
    link_target(Path::new(&path)).map_err(|e| format!("Failed to create {path}: {e}"))?;
    // A collection's first entry may need its folder.
    if let Some(dir) = Path::new(&path).parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Failed to create {path}: {e}"))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                format!("File already exists: {path}")
            } else {
                format!("Failed to create {path}: {e}")
            }
        })?;
    file.write_all(content.as_bytes())
        .map_err(|e| format!("Failed to create {path}: {e}"))
}

/// Copies a file to a place where there is none yet.
pub fn copy_new_file(from: &str, to: &str) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("Failed to copy {from}: {error}");
    reject_hidden(to)?;
    refuse_gits_own(Path::new(to))?;
    if let Some(dir) = Path::new(to).parent() {
        std::fs::create_dir_all(dir).map_err(failed)?;
    }
    let mut source = std::fs::File::open(from).map_err(failed)?;
    let created = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to);
    let mut copy = created.map_err(|error| match error.kind() {
        std::io::ErrorKind::AlreadyExists => format!("File already exists: {to}"),
        _ => failed(error),
    })?;
    std::io::copy(&mut source, &mut copy).map_err(|error| {
        let _ = std::fs::remove_file(to);
        failed(error)
    })?;
    Ok(())
}

/// Where the user's version of a file can go beside another one:
/// `post (yours).md` for `post.md`, then `post (yours 2).md`.
pub(crate) fn paths_for_yours(path: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let (stem, extension) = match name.rfind('.').filter(|dot| *dot > 0) {
        Some(dot) => name.split_at(dot),
        None => (&*name, ""),
    };
    let (stem, extension) = (stem.to_string(), extension.to_string());
    (1..).map(move |number| {
        path.with_file_name(match number {
            1 => format!("{stem} (yours){extension}"),
            _ => format!("{stem} (yours {number}){extension}"),
        })
    })
}

/// The first of [`paths_for_yours`] that isn't taken.
pub(crate) fn path_for_yours(path: &Path) -> PathBuf {
    let mut paths = paths_for_yours(path);
    let free = paths.find(|path| std::fs::symlink_metadata(path).is_err());
    free.unwrap_or_else(|| path.to_path_buf())
}

/// The names of what's directly in a folder: files and folders. Empty when
/// there's no such folder.
pub fn names_in(dir: &str) -> Vec<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

/// Every file in a folder at any depth, hidden ones too, by its path in it.
/// Links aren't followed, and a folder that can't be read counts as a file.
/// Finder's own files are nobody's.
pub fn everything_in(dir: &str) -> Vec<String> {
    fn collect(dir: &Path, inside: &str, found: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            found.push(inside.to_string());
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                collect(&entry.path(), &format!("{inside}{name}/"), found);
            } else if name != ".DS_Store" {
                found.push(format!("{inside}{name}"));
            }
        }
    }
    let mut found = Vec::new();
    collect(Path::new(dir), "", &mut found);
    found.sort();
    found
}

/// Whether something other than `from` has the name `to`. A disk that ignores
/// case or how accents are written finds `from` by both.
fn is_taken(from: &Path, to: &Path) -> bool {
    if std::fs::symlink_metadata(to).is_err() {
        return false;
    }
    let same_file = || Some(from.canonical().ok()? == to.canonical().ok()?);
    let (Some(folder), Some(name)) = (to.parent(), to.file_name()) else {
        return true;
    };
    let has_exactly = std::fs::read_dir(folder)
        .is_ok_and(|entries| entries.flatten().any(|entry| entry.file_name() == name));
    has_exactly || same_file() != Some(true)
}

/// Deletes the folder that is all of an entry, given the entry's file in it.
pub fn delete_entry_folder(folder: &str, file: &str) -> Result<(), String> {
    if Path::new(file).parent() != Some(Path::new(folder)) || !Path::new(file).is_file() {
        return Err(format!("{folder} isn't the folder of {file}"));
    }
    refuse_gits_own(Path::new(folder))?;
    std::fs::remove_dir_all(folder).map_err(|error| format!("Failed to delete {folder}: {error}"))
}

/// Moves a file or folder, failing when the target already exists — the auto-rename
/// flow (filenames derived from frontmatter) must never clobber another
/// entry.
pub fn rename_file(from: String, to: String) -> Result<(), String> {
    reject_hidden(&to)?;
    let target = Path::new(&to);
    refuse_gits_own(Path::new(&from))?;
    refuse_gits_own(target)?;
    if is_taken(Path::new(&from), target) {
        return Err(format!("File already exists: {to}"));
    }
    std::fs::rename(&from, target).map_err(|e| format!("Failed to rename {from}: {e}"))
}

pub fn delete_file(path: String) -> Result<(), String> {
    refuse_gits_own(Path::new(&path))?;
    std::fs::remove_file(&path).map_err(|e| format!("Failed to delete {path}: {e}"))
}

/// Creates one visible directory inside a media library. Both the library root
/// and the requested parent must already exist, which keeps this command
/// narrowly scoped to the folder currently shown by the media browser.
pub fn create_image_library_directory(
    library_root: String,
    directory_path: String,
) -> Result<(), String> {
    canonical_root(&library_root)?;
    reject_hidden(&directory_path)?;
    let target = managed_target(Path::new(&library_root), &directory_path, false)?;
    std::fs::create_dir(&target).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            format!("Folder already exists: {}", target.display())
        } else {
            format!("Failed to create folder {}: {error}", target.display())
        }
    })
}

/// Fails for a place that the site's build writes, where the next build would
/// delete what's put there.
fn reject_output(repository_root: &str, target: &Path) -> Result<(), String> {
    let repository = canonical_root(repository_root)?;
    let output = output_paths(&repository.to_text());
    match output.iter().find(|folder| target.starts_with(folder)) {
        Some(folder) => Err(format!(
            "{} is written by the site's build, which would delete files put there",
            folder.display()
        )),
        None => Ok(()),
    }
}

fn file_media_root(repository_root: &str, media_root: &str) -> Result<PathBuf, String> {
    let repository = canonical_root(repository_root)?;
    let requested = Path::new(media_root);
    if !requested.is_absolute() {
        return Err("A file media root must be absolute".to_string());
    }
    let relative = requested
        .strip_prefix(Path::new(repository_root))
        .or_else(|_| requested.strip_prefix(&repository))
        .map_err(|_| "The file media root is outside the repository".to_string())?;
    if relative.components().any(|part| match part {
        Component::Normal(name) => name.to_string_lossy().starts_with('.'),
        _ => true,
    }) {
        return Err("Invalid file media root".to_string());
    }
    if relative.as_os_str().is_empty() {
        return Ok(repository);
    }
    let requested = repository.join(relative);
    let target = managed_target(&repository, &requested.to_string_lossy(), true)?;
    std::fs::create_dir_all(&target)
        .map_err(|error| format!("Failed to create file media root: {error}"))?;
    canonical_root(&target.to_string_lossy())
}

pub fn create_file_media_directory(
    repository_root: String,
    media_root: String,
    directory: String,
) -> Result<(), String> {
    let media_root = file_media_root(&repository_root, &media_root)?;
    if directory.is_empty()
        || Path::new(&directory).is_absolute()
        || Path::new(&directory).components().any(|part| match part {
            Component::Normal(name) => name.to_string_lossy().starts_with('.'),
            _ => true,
        })
    {
        return Err("Invalid file media directory".to_string());
    }
    let target = media_root.join(directory);
    let target = managed_target(&media_root, &target.to_string_lossy(), false)?;
    reject_output(&repository_root, &target)?;
    std::fs::create_dir(&target).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            format!("Folder already exists: {}", target.display())
        } else {
            format!("Failed to create folder {}: {error}", target.display())
        }
    })
}

/// Deletes an image-library entry and its image together after verifying that
/// both paths are files contained by the declared library root.
pub fn delete_image_library_asset(
    library_root: String,
    image_path: String,
    metadata_path: String,
) -> Result<(), String> {
    canonical_root(&library_root)?;
    let root = Path::new(&library_root);
    let image = managed_target(root, &image_path, false)?;
    let metadata = managed_target(root, &metadata_path, false)?;
    if !image.is_file() || !metadata.is_file() {
        return Err("The image-library entry is incomplete or no longer exists".to_string());
    }

    // Move both files aside first so a failure cannot leave a half-deleted
    // entry. Once both renames succeed, removing the temporary files commits.
    let image_tmp = transaction_temp(&image, "delete")?;
    let metadata_tmp = transaction_temp(&metadata, "delete")?;
    if image_tmp.exists() || metadata_tmp.exists() {
        return Err("A previous image deletion is still pending".to_string());
    }
    std::fs::rename(&image, &image_tmp)
        .map_err(|error| format!("Failed to stage image deletion: {error}"))?;
    if let Err(error) = std::fs::rename(&metadata, &metadata_tmp) {
        let _ = std::fs::rename(&image_tmp, &image);
        return Err(format!("Failed to stage metadata deletion: {error}"));
    }
    if let Err(error) = std::fs::remove_file(&image_tmp) {
        let _ = std::fs::rename(&image_tmp, &image);
        let _ = std::fs::rename(&metadata_tmp, &metadata);
        return Err(format!("Failed to delete image: {error}"));
    }
    std::fs::remove_file(&metadata_tmp)
        .map_err(|error| format!("Failed to delete metadata: {error}"))
}

/// Moves an image-library entry and its image into an existing directory in
/// the same library. The pair is rolled back if the second rename fails.
pub fn move_image_library_asset(
    library_root: String,
    image_path: String,
    metadata_path: String,
    destination_directory: String,
) -> Result<(), String> {
    canonical_root(&library_root)?;
    let root = Path::new(&library_root);
    let image = managed_target(root, &image_path, false)?;
    let metadata = managed_target(root, &metadata_path, false)?;
    let destination_probe = Path::new(&destination_directory).join(".posto-destination");
    let destination_probe = managed_target(root, &destination_probe.to_string_lossy(), false)?;
    let destination = destination_probe
        .parent()
        .ok_or_else(|| "Invalid destination folder".to_string())?;
    if !destination.is_dir() {
        return Err(format!(
            "Not a destination folder: {}",
            destination.display()
        ));
    }
    if !image.is_file() || !metadata.is_file() {
        return Err("The image-library entry is incomplete or no longer exists".to_string());
    }
    let target_image = destination.join(
        image
            .file_name()
            .ok_or_else(|| "Invalid image filename".to_string())?,
    );
    let target_metadata = destination.join(
        metadata
            .file_name()
            .ok_or_else(|| "Invalid metadata filename".to_string())?,
    );
    if target_image == image && target_metadata == metadata {
        return Err("The image is already in that folder".to_string());
    }
    if target_image.exists() || target_metadata.exists() {
        return Err(format!(
            "A file with that name already exists in {}",
            destination.display()
        ));
    }
    std::fs::rename(&image, &target_image)
        .map_err(|error| format!("Failed to move image: {error}"))?;
    if let Err(error) = std::fs::rename(&metadata, &target_metadata) {
        let _ = std::fs::rename(&target_image, &image);
        return Err(format!("Failed to move metadata: {error}"));
    }
    Ok(())
}

/// Renames an image and its metadata sidecar together while replacing the
/// metadata contents (whose relative image field must follow the new name).
pub fn rename_image_library_asset(
    library_root: String,
    image_path: String,
    metadata_path: String,
    target_image_path: String,
    target_metadata_path: String,
    serialized_metadata: String,
) -> Result<(), String> {
    canonical_root(&library_root)?;
    let root = Path::new(&library_root);
    let image = managed_target(root, &image_path, false)?;
    let metadata = managed_target(root, &metadata_path, false)?;
    let target_image = managed_target(root, &target_image_path, false)?;
    let target_metadata = managed_target(root, &target_metadata_path, false)?;
    if !image.is_file() || !metadata.is_file() {
        return Err("The image-library entry is incomplete or no longer exists".to_string());
    }
    if image == target_image || metadata == target_metadata {
        return Err("Choose a different filename".to_string());
    }
    if is_taken(&image, &target_image) || is_taken(&metadata, &target_metadata) {
        return Err("An image-library destination already exists".to_string());
    }

    let staged_metadata = transaction_temp(&target_metadata, "rename")?;
    let metadata_backup = transaction_temp(&metadata, "rename-backup")?;
    if staged_metadata.exists() || metadata_backup.exists() {
        return Err("A previous image rename is still pending".to_string());
    }
    write_new(&staged_metadata, serialized_metadata.as_bytes())?;
    if let Err(error) = std::fs::rename(&metadata, &metadata_backup) {
        let _ = std::fs::remove_file(&staged_metadata);
        return Err(format!("Failed to stage metadata rename: {error}"));
    }
    if let Err(error) = std::fs::rename(&image, &target_image) {
        let _ = std::fs::rename(&metadata_backup, &metadata);
        let _ = std::fs::remove_file(&staged_metadata);
        return Err(format!("Failed to rename image: {error}"));
    }
    if let Err(error) = std::fs::rename(&staged_metadata, &target_metadata) {
        let _ = std::fs::rename(&target_image, &image);
        let _ = std::fs::rename(&metadata_backup, &metadata);
        let _ = std::fs::remove_file(&staged_metadata);
        return Err(format!("Failed to rename metadata: {error}"));
    }
    let _ = std::fs::remove_file(&metadata_backup);
    Ok(())
}

/// Deletes one file below an arbitrary file-based media root.
pub fn delete_media_file(media_root: String, file_path: String) -> Result<(), String> {
    let canonical_root = canonical_root(&media_root)?;
    let file = managed_target(Path::new(&media_root), &file_path, false)?;
    let canonical_file = file
        .canonical()
        .map_err(|error| format!("Invalid media file: {error}"))?;
    if !canonical_file.starts_with(&canonical_root) || !canonical_file.is_file() {
        return Err("Invalid media file".to_string());
    }
    std::fs::remove_file(&canonical_file)
        .map_err(|error| format!("Failed to delete media file {}: {error}", file.display()))
}

/// Renames one file below an arbitrary file-based media root without allowing
/// it to cross that root or overwrite another item.
pub fn rename_media_file(
    media_root: String,
    file_path: String,
    target_file_path: String,
) -> Result<(), String> {
    let canonical_root = canonical_root(&media_root)?;
    let file = managed_target(Path::new(&media_root), &file_path, false)?;
    let canonical_file = file
        .canonical()
        .map_err(|error| format!("Invalid media file: {error}"))?;
    let target = managed_target(Path::new(&media_root), &target_file_path, false)?;
    reject_hidden(&target.to_string_lossy())?;
    if !canonical_file.starts_with(&canonical_root) || !canonical_file.is_file() {
        return Err("Invalid media file".to_string());
    }
    if is_taken(&canonical_file, &target) {
        return Err(format!("File already exists: {}", target.display()));
    }
    std::fs::rename(&canonical_file, &target)
        .map_err(|error| format!("Failed to rename media file: {error}"))
}

/// Moves one file into an existing directory below the same file-based media root.
pub fn move_media_file(
    media_root: String,
    file_path: String,
    destination_directory: String,
) -> Result<(), String> {
    let canonical_root = canonical_root(&media_root)?;
    let file = managed_target(Path::new(&media_root), &file_path, false)?;
    let canonical_file = file
        .canonical()
        .map_err(|error| format!("Invalid media file: {error}"))?;
    let destination_probe = Path::new(&destination_directory).join(".posto-destination");
    let destination_probe = managed_target(
        Path::new(&media_root),
        &destination_probe.to_string_lossy(),
        false,
    )?;
    let destination = destination_probe
        .parent()
        .ok_or_else(|| "Invalid destination folder".to_string())?;
    let canonical_destination = destination
        .canonical()
        .map_err(|error| format!("Invalid destination folder: {error}"))?;
    if !canonical_file.starts_with(&canonical_root)
        || !canonical_file.is_file()
        || !canonical_destination.starts_with(&canonical_root)
    {
        return Err("Invalid media move".to_string());
    }
    let name = canonical_file
        .file_name()
        .ok_or_else(|| "Invalid media file name".to_string())?;
    let target = canonical_destination.join(name);
    if target.exists() {
        return Err(format!("File already exists: {}", target.display()));
    }
    std::fs::rename(&canonical_file, &target)
        .map_err(|error| format!("Failed to move media file: {error}"))
}

/// Deletes a directory and everything below it, constrained to an arbitrary
/// file-based media root.
pub fn delete_media_directory(media_root: String, directory_path: String) -> Result<(), String> {
    canonical_root(&media_root)?;
    let root = Path::new(&media_root);
    let probe = Path::new(&directory_path).join(".posto-directory");
    let probe = managed_target(root, &probe.to_string_lossy(), false)?;
    let directory = probe
        .parent()
        .ok_or_else(|| "Invalid media directory".to_string())?;
    let canonical_root = canonical_root(&media_root)?;
    let canonical_directory = directory
        .canonical()
        .map_err(|error| format!("Invalid media directory: {error}"))?;
    if canonical_directory == canonical_root || !canonical_directory.starts_with(&canonical_root) {
        return Err("The media root cannot be deleted".to_string());
    }
    std::fs::remove_dir_all(&canonical_directory)
        .map_err(|error| format!("Failed to delete folder {}: {error}", directory.display()))
}

/// Moves a whole directory into an existing directory below the same
/// file-based media root.
pub fn move_media_directory(
    media_root: String,
    directory_path: String,
    destination_directory: String,
) -> Result<(), String> {
    canonical_root(&media_root)?;
    let root = Path::new(&media_root);
    let source_probe = Path::new(&directory_path).join(".posto-source");
    let source_probe = managed_target(root, &source_probe.to_string_lossy(), false)?;
    let source = source_probe
        .parent()
        .ok_or_else(|| "Invalid source folder".to_string())?;
    let destination_probe = Path::new(&destination_directory).join(".posto-destination");
    let destination_probe = managed_target(root, &destination_probe.to_string_lossy(), false)?;
    let destination = destination_probe
        .parent()
        .ok_or_else(|| "Invalid destination folder".to_string())?;
    let canonical_root = canonical_root(&media_root)?;
    let canonical_source = source
        .canonical()
        .map_err(|error| format!("Invalid source folder: {error}"))?;
    let canonical_destination = destination
        .canonical()
        .map_err(|error| format!("Invalid destination folder: {error}"))?;
    if canonical_source == canonical_root {
        return Err("The media library root cannot be moved".to_string());
    }
    if canonical_destination == canonical_source
        || canonical_destination.starts_with(&canonical_source)
    {
        return Err("A folder cannot be moved into itself".to_string());
    }
    let name = canonical_source
        .file_name()
        .ok_or_else(|| "Invalid source folder name".to_string())?;
    let target = canonical_destination.join(name);
    if target.exists() {
        return Err(format!("Folder already exists: {}", target.display()));
    }
    std::fs::rename(&canonical_source, &target)
        .map_err(|error| format!("Failed to move folder: {error}"))
}

/// Compatibility commands for metadata-backed image libraries. New
/// file-based media roots use the generic media operations above.
pub fn delete_image_library_directory(
    library_root: String,
    directory_path: String,
) -> Result<(), String> {
    delete_media_directory(library_root, directory_path)
}

pub fn move_image_library_directory(
    library_root: String,
    directory_path: String,
    destination_directory: String,
) -> Result<(), String> {
    move_media_directory(library_root, directory_path, destination_directory)
}

/// A paired image-library import: the image and its metadata file land
/// together or not at all.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageLibraryImportPlan {
    pub library_root: String,
    pub source_image_path: String,
    pub destination_image_path: String,
    pub destination_metadata_path: String,
    pub serialized_metadata: String,
    pub entry_id: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageLibraryImportResult {
    pub entry_id: String,
    pub image_path: String,
    pub metadata_path: String,
}

/// Copies a file into `<media_root>/<directory>`, never over an existing one.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMediaImportRequest {
    pub repository_root: String,
    pub media_root: String,
    pub source_file_path: String,
    pub directory: String,
}

fn canonical_root(path: &str) -> Result<PathBuf, String> {
    let root = Path::new(path)
        .canonical()
        .map_err(|e| format!("Invalid managed root {path}: {e}"))?;
    if !root.is_dir() {
        return Err(format!("Managed root is not a directory: {path}"));
    }
    Ok(root)
}

/// Resolve a managed target without allowing `..` or an existing symlink to
/// escape its root. Missing parent directories may be created one component
/// at a time after each existing ancestor is canonicalized.
fn managed_target(root: &Path, requested: &str, create_parents: bool) -> Result<PathBuf, String> {
    let requested = Path::new(requested);
    if !requested.is_absolute()
        || requested
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(format!(
            "Managed path must be absolute and cannot contain traversal: {}",
            requested.display()
        ));
    }
    let canonical_root = root
        .canonical()
        .map_err(|e| format!("Invalid managed root: {e}"))?;
    let relative = requested
        .strip_prefix(root)
        .or_else(|_| requested.strip_prefix(&canonical_root))
        .map_err(|_| format!("Path is outside managed root: {}", requested.display()))?;
    let parent = relative
        .parent()
        .ok_or_else(|| format!("Invalid managed path: {}", requested.display()))?;
    let mut current = canonical_root.clone();
    for component in parent.components() {
        let Component::Normal(name) = component else {
            return Err(format!("Invalid managed path: {}", requested.display()));
        };
        current.push(name);
        if is_gits_own(&current) {
            return Err(format!("{} belongs to git", requested.display()));
        }
        if current.exists() {
            current = current
                .canonical()
                .map_err(|e| format!("Invalid managed path: {e}"))?;
            if !current.starts_with(&canonical_root) || !current.is_dir() {
                return Err(format!(
                    "Managed path escapes its root: {}",
                    requested.display()
                ));
            }
        } else if create_parents {
            std::fs::create_dir(&current)
                .map_err(|e| format!("Failed to create {}: {e}", current.display()))?;
        } else {
            return Err(format!(
                "Managed parent does not exist: {}",
                current.display()
            ));
        }
    }
    let name = relative
        .file_name()
        .ok_or_else(|| format!("Invalid managed path: {}", requested.display()))?;
    let target = current.join(name);
    if is_gits_own(&target) {
        return Err(format!("{} belongs to git", requested.display()));
    }
    Ok(target)
}

fn transaction_temp(target: &Path, label: &str) -> Result<PathBuf, String> {
    let name = target
        .file_name()
        .ok_or_else(|| format!("Invalid path: {}", target.display()))?
        .to_string_lossy();
    let sequence = TRANSACTION_TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    Ok(target.with_file_name(format!(
        ".{name}.posto-{label}-{}-{sequence}",
        std::process::id()
    )))
}

struct TransactionReservation {
    _files: Vec<std::fs::File>,
}

impl TransactionReservation {
    fn acquire(lock_directory: &Path, targets: &[&Path]) -> Result<Self, String> {
        if targets.is_empty() {
            return Err("Cannot reserve an empty transaction".to_string());
        }
        // Reserve canonical parent directories rather than individual names.
        // Case-insensitive and Unicode-normalizing filesystems can resolve
        // distinct Path values to the same destination before the file exists.
        let mut canonical_directories = Vec::with_capacity(targets.len());
        for target in targets {
            let parent = target
                .parent()
                .ok_or_else(|| format!("Invalid import destination: {}", target.display()))?;
            let canonical_parent = parent
                .canonical()
                .map_err(|error| format!("Invalid import destination: {error}"))?;
            canonical_directories.push(canonical_parent);
        }
        canonical_directories.sort();
        canonical_directories.dedup();

        std::fs::create_dir_all(lock_directory)
            .map_err(|error| format!("Failed to create import lock directory: {error}"))?;
        let mut files = Vec::with_capacity(canonical_directories.len());
        for directory in canonical_directories {
            let mut hasher = DefaultHasher::new();
            directory.hash(&mut hasher);
            let path = lock_directory.join(format!("{:016x}.lock", hasher.finish()));
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)
                .map_err(|error| format!("Failed to open import destination lock: {error}"))?;
            file.try_lock_exclusive().map_err(|error| {
                if error.kind() == std::io::ErrorKind::WouldBlock {
                    format!(
                        "Import destination directory is already being written: {}",
                        directory.display()
                    )
                } else {
                    format!("Failed to lock import destination: {error}")
                }
            })?;
            files.push(file);
        }
        Ok(Self { _files: files })
    }
}

fn import_lock_directory(backend: &Backend) -> Result<PathBuf, String> {
    backend
        .dirs()
        .cache_dir()
        .map(|directory| directory.join("import-locks"))
        .map_err(|error| format!("Could not locate app cache: {error}"))
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("Failed to stage {}: {e}", path.display()))?;
    file.write_all(bytes)
        .map_err(|e| format!("Failed to stage {}: {e}", path.display()))
}

fn execute_image_library_import(
    plan: ImageLibraryImportPlan,
    lock_directory: &Path,
    fail_at: Option<&str>,
) -> Result<ImageLibraryImportResult, String> {
    canonical_root(&plan.library_root)?;
    let root = Path::new(&plan.library_root);
    let image = managed_target(root, &plan.destination_image_path, true)?;
    let metadata = managed_target(root, &plan.destination_metadata_path, true)?;
    if image.exists() || metadata.exists() {
        return Err("An image-library destination already exists".to_string());
    }
    let source = Path::new(&plan.source_image_path)
        .canonical()
        .map_err(|e| format!("Invalid source image {}: {e}", plan.source_image_path))?;
    if !source.is_file() {
        return Err("Source image is not a file".to_string());
    }
    let image_tmp = transaction_temp(&image, "import")?;
    let metadata_tmp = transaction_temp(&metadata, "import")?;
    let _ = std::fs::remove_file(&image_tmp);
    let _ = std::fs::remove_file(&metadata_tmp);
    let cleanup = || {
        let _ = std::fs::remove_file(&image_tmp);
        let _ = std::fs::remove_file(&metadata_tmp);
    };
    if let Err(error) =
        std::fs::copy(&source, &image_tmp).map_err(|e| format!("Failed to stage image: {e}"))
    {
        cleanup();
        return Err(error);
    }
    if fail_at == Some("after-image-stage") {
        cleanup();
        return Err("simulated import failure".into());
    }
    if let Err(error) = write_new(&metadata_tmp, plan.serialized_metadata.as_bytes()) {
        cleanup();
        return Err(error);
    }
    if fail_at == Some("after-metadata-stage") {
        cleanup();
        return Err("simulated import failure".into());
    }
    let _reservation = match TransactionReservation::acquire(lock_directory, &[&image, &metadata]) {
        Ok(reservation) => reservation,
        Err(error) => {
            cleanup();
            return Err(error);
        }
    };
    if image.exists() || metadata.exists() {
        cleanup();
        return Err("An image-library destination appeared during import".into());
    }
    if let Err(error) =
        std::fs::rename(&image_tmp, &image).map_err(|e| format!("Failed to finalize image: {e}"))
    {
        cleanup();
        return Err(error);
    }
    if fail_at == Some("after-image-finalize") {
        let _ = std::fs::remove_file(&image);
        cleanup();
        return Err("simulated import failure".into());
    }
    if let Err(error) = std::fs::rename(&metadata_tmp, &metadata)
        .map_err(|e| format!("Failed to finalize metadata: {e}"))
    {
        let _ = std::fs::remove_file(&image);
        cleanup();
        return Err(error);
    }
    Ok(ImageLibraryImportResult {
        entry_id: plan.entry_id,
        image_path: image.to_text(),
        metadata_path: metadata.to_text(),
    })
}

pub fn import_image_library_asset(
    backend: &Backend,
    plan: ImageLibraryImportPlan,
) -> Result<ImageLibraryImportResult, String> {
    execute_image_library_import(plan, &import_lock_directory(backend)?, None)
}

fn execute_file_media_import(
    request: FileMediaImportRequest,
    lock_directory: &Path,
) -> Result<String, String> {
    let media_root = file_media_root(&request.repository_root, &request.media_root)?;
    if !request.directory.is_empty()
        && (Path::new(&request.directory).is_absolute()
            || Path::new(&request.directory)
                .components()
                .any(|part| match part {
                    Component::Normal(name) => name.to_string_lossy().starts_with('.'),
                    _ => true,
                }))
    {
        return Err("Invalid file media directory".to_string());
    }
    let source = Path::new(&request.source_file_path)
        .canonical()
        .map_err(|error| format!("Invalid source file {}: {error}", request.source_file_path))?;
    if !source.is_file() {
        return Err("The selected media source is not a file".to_string());
    }
    let name = source
        .file_name()
        .ok_or_else(|| "Invalid source filename".to_string())?;
    let target = media_root.join(&request.directory).join(name);
    reject_hidden(&target.to_string_lossy())?;
    reject_output(&request.repository_root, &target)?;
    let target = managed_target(&media_root, &target.to_string_lossy(), true)?;
    if target.exists() {
        return Err(format!("File already exists: {}", target.display()));
    }
    let staged = transaction_temp(&target, "file-media-import")?;
    let _ = std::fs::remove_file(&staged);
    if let Err(error) = std::fs::copy(&source, &staged) {
        let _ = std::fs::remove_file(&staged);
        return Err(format!("Failed to stage file media: {error}"));
    }
    let _reservation =
        TransactionReservation::acquire(lock_directory, &[&target]).inspect_err(|_| {
            let _ = std::fs::remove_file(&staged);
        })?;
    if target.exists() {
        let _ = std::fs::remove_file(&staged);
        return Err(format!("File already exists: {}", target.display()));
    }
    std::fs::rename(&staged, &target).map_err(|error| {
        let _ = std::fs::remove_file(&staged);
        format!("Failed to import file media: {error}")
    })?;
    Ok(target.to_text())
}

pub fn import_file_media_item(
    backend: &Backend,
    request: FileMediaImportRequest,
) -> Result<String, String> {
    execute_file_media_import(request, &import_lock_directory(backend)?)
}

/// Reads a picked image's raw bytes so the webview can decode it same-origin
/// (e.g. to transcode a HEIC the site can't render). Mirrors the filesystem
/// read the importer already performs when copying a chosen source.
pub fn read_image_bytes(path: String) -> Result<Vec<u8>, String> {
    std::fs::read(&path).map_err(|error| format!("Could not read image: {error}"))
}

/// ISO-BMFF `ftyp` brands that identify a HEIF/HEIC image.
const HEIF_BRANDS: [&[u8]; 11] = [
    b"heic", b"heix", b"hevc", b"hevx", b"heim", b"heis", b"hevm", b"hevs", b"mif1", b"msf1",
    b"heif",
];

/// Sniffs a picked file's leading ISO-BMFF box to decide whether it needs
/// HEIC→JPEG transcoding. Reading only the header avoids trusting the (on iOS,
/// frequently wrong) filename extension and avoids shuttling the whole file
/// when no conversion is required.
pub fn probe_image_is_heif(path: String) -> Result<bool, String> {
    use std::io::Read;
    let mut file =
        std::fs::File::open(&path).map_err(|error| format!("Could not open {path}: {error}"))?;
    let mut header = [0u8; 12];
    let read = file
        .read(&mut header)
        .map_err(|error| format!("Could not read {path}: {error}"))?;
    if read < 12 || &header[4..8] != b"ftyp" {
        return Ok(false);
    }
    let brand = header[8..12].to_ascii_lowercase();
    Ok(HEIF_BRANDS.contains(&brand.as_slice()))
}

/// Persists bytes produced in the webview (e.g. a HEIC transcoded to JPEG) to a
/// uniquely named file, giving the importer a real source path to copy from and
/// the webview an asset-protocol path to preview. Writes into the app cache
/// dir (like thumbnails) rather than `std::env::temp_dir()`, which resolves to
/// an inaccessible `/tmp` inside the iOS sandbox. The name is content- and
/// time-derived so concurrent picks never clash.
pub fn write_temp_image(
    backend: &Backend,
    bytes: Vec<u8>,
    extension: String,
) -> Result<String, String> {
    let ext: String = extension
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    if ext.is_empty() {
        return Err("A file extension is required".to_string());
    }
    let directory = backend
        .dirs()
        .cache_dir()
        .map_err(|error| format!("Could not locate app cache: {error}"))?
        .join("image-imports");
    std::fs::create_dir_all(&directory)
        .map_err(|error| format!("Could not create import cache: {error}"))?;
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default()
        .hash(&mut hasher);
    let path = directory.join(format!("{:x}.{ext}", hasher.finish()));
    std::fs::write(&path, &bytes)
        .map_err(|error| format!("Could not write temp image: {error}"))?;
    Ok(path.to_text())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_reads_only_suppress_not_found() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("config.yml");
        std::fs::write(&file, "title: hello").unwrap();

        assert_eq!(
            read_text_file_optional(file.to_text()).unwrap(),
            Some("title: hello".to_string())
        );
        assert_eq!(
            read_text_file_optional(temp.path().join("missing.yml").to_text()).unwrap(),
            None
        );
        assert!(read_text_file_optional(temp.path().to_text()).is_err());
    }

    #[test]
    fn a_fetched_theme_is_not_part_of_the_site() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let write = |path: &str, text: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        git2::Repository::init(root).unwrap();
        write("hugo.toml", "theme = 'mine'");
        write("content/a.md", "A");
        write(".gitignore", "themes/downloaded/\n");
        for theme in ["mine", "submodule", "downloaded"] {
            write(&format!("themes/{theme}/README.md"), "Theme");
            write(&format!("themes/{theme}/assets/{theme}.css"), "");
        }
        write("themes/submodule/.git", "gitdir: ../../.git/modules/x");
        let groups = list_files(root.to_text()).unwrap();
        let labels: Vec<_> = groups.iter().map(|group| group.label.as_str()).collect();
        assert_eq!(labels, ["content", "themes/mine", "Styles"]);
        let styles: Vec<_> = groups[2].files.iter().map(|file| &*file.name).collect();
        assert_eq!(styles, ["mine.css"]);
    }

    #[test]
    fn frontmatter_scalar_scan_matches_typescript_fixture() {
        let temp = tempfile::tempdir().unwrap();
        let fixture = temp.path().join("frontmatter-scalars.md");
        std::fs::write(
            &fixture,
            include_str!("../../../packages/core/test/fixtures/frontmatter-scalars.md"),
        )
        .unwrap();

        let actual = frontmatter_scalars(&fixture.to_text()).unwrap();
        let expected = std::collections::BTreeMap::from([
            ("decimal".to_string(), "1.5".to_string()),
            ("disabled".to_string(), "false".to_string()),
            ("enabled".to_string(), "true".to_string()),
            ("hexadecimal".to_string(), "31".to_string()),
            ("hexadecimal_uppercase".to_string(), "0X1F".to_string()),
            ("inline_map.child".to_string(), "value".to_string()),
            ("integer".to_string(), "12".to_string()),
            ("nested.child".to_string(), "value".to_string()),
            ("leading_zero".to_string(), "01".to_string()),
            ("legacy_boolean".to_string(), "yes".to_string()),
            ("octal".to_string(), "15".to_string()),
            ("octal_uppercase".to_string(), "0O17".to_string()),
            ("plain_with_comment".to_string(), "visible".to_string()),
            ("slug".to_string(), "hello:world".to_string()),
            ("title".to_string(), "A: colon".to_string()),
        ]);
        assert_eq!(actual, expected);
    }

    #[test]
    fn titles_come_from_every_frontmatter_format() {
        let temp = tempfile::tempdir().unwrap();
        for (name, content) in [
            (
                "toml.md",
                "+++\ntitle = 'Toml' # c\n[seo]\ntitle = 'x'\n+++\n",
            ),
            ("json.md", "{\n  \"title\": \"Json\"\n}\n\nBody\n"),
            ("mark.md", "\u{feff}---\r\ntitle: Mark\r\n---\r\n"),
            ("page.njk", "---\nname: Page\n---\n<p></p>\n"),
            ("plain.html", "<title>No</title>\n"),
            ("fold.md", "---\ntitle: >-\n  Two\n  lines\n---\n"),
        ] {
            std::fs::write(temp.path().join(name), content).unwrap();
        }
        let groups = list_files(temp.path().to_text()).unwrap();
        let titles: Vec<_> = groups[0]
            .files
            .iter()
            .map(|file| file.title.as_deref())
            .collect();
        assert_eq!(
            titles,
            [
                Some("Json"),
                Some("Mark"),
                Some("Page"),
                None,
                Some("Toml"),
                Some("Two lines")
            ]
        );
    }

    #[test]
    fn image_thumbnails_are_bounded_cached_and_revisioned() {
        let source_dir = tempfile::tempdir().unwrap();
        let cache_dir = tempfile::tempdir().unwrap();
        let source = source_dir.path().join("large.png");
        image::RgbaImage::from_pixel(800, 600, image::Rgba([25, 100, 200, 255]))
            .save(&source)
            .unwrap();

        let first = cached_image_thumbnail(cache_dir.path(), &source, 320, 240).unwrap();
        let cached = cached_image_thumbnail(cache_dir.path(), &source, 320, 240).unwrap();
        assert_eq!(first, cached);
        assert_eq!(image::image_dimensions(&first).unwrap(), (320, 240));

        image::RgbaImage::from_pixel(400, 800, image::Rgba([200, 50, 25, 255]))
            .save(&source)
            .unwrap();
        let revised = cached_image_thumbnail(cache_dir.path(), &source, 320, 240).unwrap();
        assert_ne!(first, revised);
        assert_eq!(image::image_dimensions(&revised).unwrap(), (120, 240));
        assert!(!first.exists(), "superseded revisions should be removed");

        image::RgbaImage::from_pixel(40, 30, image::Rgba([0, 0, 0, 255]))
            .save(&source)
            .unwrap();
        let small = cached_image_thumbnail(cache_dir.path(), &source, 320, 240).unwrap();
        assert_eq!(image::image_dimensions(&small).unwrap(), (40, 30));
    }

    #[test]
    fn image_thumbnails_apply_exif_orientation_for_import_previews() {
        let source_dir = tempfile::tempdir().unwrap();
        let cache_dir = tempfile::tempdir().unwrap();
        let source = source_dir.path().join("portrait.jpg");
        image::RgbImage::from_pixel(2, 3, image::Rgb([25, 100, 200]))
            .save(&source)
            .unwrap();

        // EXIF orientation 6 means the stored pixels should display 90° clockwise.
        let exif_orientation_6: [u8; 36] = [
            0xff, 0xe1, 0x00, 0x22, b'E', b'x', b'i', b'f', 0x00, 0x00, b'I', b'I', 0x2a, 0x00,
            0x08, 0x00, 0x00, 0x00, 0x01, 0x00, 0x12, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00,
            0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];
        let encoded = std::fs::read(&source).unwrap();
        let mut oriented = Vec::with_capacity(encoded.len() + exif_orientation_6.len());
        oriented.extend_from_slice(&encoded[..2]);
        oriented.extend_from_slice(&exif_orientation_6);
        oriented.extend_from_slice(&encoded[2..]);
        std::fs::write(&source, oriented).unwrap();

        let preview = cached_image_thumbnail(cache_dir.path(), &source, 3, 3).unwrap();
        assert_eq!(image::image_dimensions(preview).unwrap(), (3, 2));
    }

    #[test]
    fn a_frameworks_build_output_is_not_listed() {
        let dir = tempfile::tempdir().unwrap();
        let write = |path: &str| {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        };
        for path in [
            "public/index.html",
            "public/main.css",
            "content/public/post.md",
        ] {
            write(path);
        }
        let labels = || -> Vec<String> {
            let groups = list_files(dir.path().to_text()).unwrap();
            groups.into_iter().map(|group| group.label).collect()
        };
        // Astro's and others' static files.
        assert_eq!(labels(), ["content/public", "public", "Styles"]);
        write("hugo.toml");
        assert_eq!(labels(), ["content/public"]);
    }

    /// `build` is where a site is built, but also what a page can be about.
    #[test]
    fn build_folders_are_only_left_out_where_something_is_built() {
        let dir = tempfile::tempdir().unwrap();
        let write = |path: &str| {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "---\ntitle: A\n---\n").unwrap();
        };
        for path in [
            "astro.config.mjs",
            "build/index.html",
            "node_modules/a/readme.md",
            "packages/ui/package.json",
            "packages/ui/dist/index.html",
            "src/content/docs/build/first.md",
            "src/content/docs/out/target/deep.md",
            "src/node_modules/a/readme.md",
        ] {
            write(path);
        }
        let root = dir.path().to_text();
        let groups = list_files(root.clone()).unwrap();
        let labels: Vec<_> = groups.into_iter().map(|group| group.label).collect();
        assert_eq!(
            labels,
            ["src/content/docs/build", "src/content/docs/out/target"]
        );
        let inside = |dir: String| -> Vec<String> {
            let files = list_dir_files(dir.clone(), vec!["md".into(), "html".into()]).unwrap();
            let inside = files.iter().map(|file| file.path.strip_prefix(&dir));
            inside.map(|path| path.unwrap().to_string()).collect()
        };
        assert_eq!(
            inside(root.clone()),
            [
                "/src/content/docs/build/first.md",
                "/src/content/docs/out/target/deep.md"
            ]
        );
        assert_eq!(
            inside(format!("{root}/src/content/docs")),
            ["/build/first.md", "/out/target/deep.md"]
        );
        let text: Vec<_> = site_files(&root)
            .into_iter()
            .map(|file| file.path)
            .collect();
        assert!(text.iter().any(|path| path.ends_with("build/first.md")));
        assert!(!text.iter().any(|path| path.ends_with(".html")));
        let folders = list_directories(format!("{root}/src/content")).unwrap();
        assert_eq!(folders.len(), 4);
    }

    /// Eleventy and Jekyll have pages in any folder but their output.
    #[test]
    fn a_build_folder_is_listed_where_the_framework_has_pages_in_it() {
        let labels = |config: &str, source: &str, ignored: &str| -> Vec<String> {
            let dir = tempfile::tempdir().unwrap();
            for (path, text) in [
                (config, source),
                (".eleventyignore", ignored),
                ("package.json", "{}"),
                ("build/a.md", "---\ntitle: A\n---\n"),
                ("dist/a.md", "---\ntitle: A\n---\n"),
            ] {
                std::fs::create_dir_all(dir.path().join(path).parent().unwrap()).unwrap();
                std::fs::write(dir.path().join(path), text).unwrap();
            }
            let root = dir.path().to_text();
            let groups = list_files(root.clone()).unwrap();
            let labels: Vec<_> = groups.into_iter().map(|group| group.label).collect();
            let files = list_dir_files(root, vec!["md".into()]).unwrap();
            assert_eq!(files.len(), labels.len(), "{config}: {source}");
            labels
        };
        let eleventy = "eleventy.config.js";
        assert_eq!(labels(eleventy, "", ""), ["build", "dist"]);
        assert_eq!(labels(eleventy, "", "dist"), ["build"]);
        let output = "export default () => ({ dir: { output: 'dist' } });";
        assert_eq!(labels(eleventy, output, ""), ["build"]);
        let input = "export default () => ({ dir: { input: 'src' } });";
        assert_eq!(labels(eleventy, input, ""), [""; 0]);
        assert_eq!(labels("_config.yml", "exclude: [dist]", ""), ["build"]);
        assert_eq!(labels("astro.config.mjs", "", ""), [""; 0]);
    }

    /// The same in every language, so nothing but the path tells them apart.
    #[test]
    fn files_of_the_same_title_have_one_order() {
        let temp = tempfile::tempdir().unwrap();
        let names = ["a.md", "a.de.md", "a.fr.md", "b.md", "b.mdx", "c.md"];
        for name in names.iter().rev() {
            std::fs::write(temp.path().join(name), "---\ntitle: Same\n---\n").unwrap();
        }
        let groups = list_files(temp.path().to_text()).unwrap();
        let listed = groups.iter().flat_map(|group| &group.files);
        let listed: Vec<_> = listed
            .map(|file| file.path.rsplit('/').next().unwrap())
            .collect();
        assert_eq!(listed, names);
    }

    #[test]
    fn directories_flatten_to_top_level_groups() {
        let dir = std::env::temp_dir().join(format!("posto-test-{}", std::process::id()));
        let blogs = dir.join("src/content/blogs");
        std::fs::create_dir_all(&blogs).unwrap();
        std::fs::write(blogs.join("post.md"), "# hi").unwrap();
        std::fs::write(dir.join("index.md"), "# home").unwrap();
        // Dotfiles stay hidden.
        std::fs::write(dir.join(".settings.yml"), "a: 1").unwrap();
        std::fs::write(dir.join(".env"), "SECRET=1").unwrap();
        let docs = dir.join("docs/guides");
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::write(dir.join("docs/readme.md"), "x").unwrap();
        std::fs::write(docs.join("a.md"), "x").unwrap();
        // Non-text files should be ignored, and dirs with none (src, src/content) skipped.
        std::fs::write(dir.join("src/code.ts"), "x").unwrap();

        let mut groups = Vec::new();
        collect_groups(&dir, &dir, &[], &|_| false, &mut groups);
        groups.sort_by(|a, b| a.label.cmp(&b.label));
        let labels: Vec<&str> = groups.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(labels, vec!["", "docs", "docs/guides", "src/content/blogs"]);
        let root_names: Vec<&str> = groups[0].files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(root_names, vec!["index.md"]);
        let blog_names: Vec<&str> = groups[3].files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(blog_names, vec!["post.md"]);
        assert!(groups[3].path.ends_with("src/content/blogs"));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn child_directories_are_bounded_to_one_visible_level() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("apps/site/content")).unwrap();
        std::fs::create_dir_all(dir.path().join("packages/docs")).unwrap();
        std::fs::create_dir_all(dir.path().join("node_modules/pkg")).unwrap();
        std::fs::create_dir_all(dir.path().join(".hidden/project")).unwrap();

        let listed = list_child_directories(dir.path().to_text()).unwrap();
        assert_eq!(
            listed,
            vec![
                dir.path().join("apps").to_text(),
                dir.path().join("packages").to_text(),
            ]
        );
    }

    fn import_plan(dir: &Path) -> ImageLibraryImportPlan {
        let library = dir.join("src/data/images");
        std::fs::create_dir_all(&library).unwrap();
        let source = dir.join("source.jpg");
        std::fs::write(&source, b"image").unwrap();
        ImageLibraryImportPlan {
            library_root: library.to_text(),
            source_image_path: source.to_text(),
            destination_image_path: library.join("nested/photo.jpg").to_text(),
            destination_metadata_path: library.join("nested/photo.yml").to_text(),
            serialized_metadata: "image: ./photo.jpg\nalt: Photo\n".into(),
            entry_id: "nested/photo".into(),
        }
    }

    fn test_lock_directory(dir: &Path) -> PathBuf {
        dir.join(".cache/import-locks")
    }

    #[test]
    fn paired_import_is_atomic_and_collision_safe() {
        let temp = tempfile::tempdir().unwrap();
        let plan = import_plan(temp.path());
        let image = plan.destination_image_path.clone();
        let metadata = plan.destination_metadata_path.clone();
        let locks = test_lock_directory(temp.path());
        let result = execute_image_library_import(plan, &locks, None).unwrap();
        assert_eq!(result.entry_id, "nested/photo");
        assert!(Path::new(&image).exists() && Path::new(&metadata).exists());

        let collision = import_plan(temp.path());
        assert!(execute_image_library_import(collision, &locks, None).is_err());
        assert_eq!(std::fs::read(&image).unwrap(), b"image");
    }

    #[test]
    fn concurrent_paired_import_keeps_image_and_metadata_from_one_source() {
        let temp = tempfile::tempdir().unwrap();
        let first = import_plan(temp.path());
        let image = first.destination_image_path.clone();
        let metadata = first.destination_metadata_path.clone();
        let second_source = temp.path().join("second-source.jpg");
        std::fs::write(&second_source, b"second-image").unwrap();
        let second = ImageLibraryImportPlan {
            library_root: first.library_root.clone(),
            source_image_path: second_source.to_text(),
            destination_image_path: image.clone(),
            destination_metadata_path: metadata.clone(),
            serialized_metadata: "image: ./photo.jpg\nalt: Second\n".into(),
            entry_id: first.entry_id.clone(),
        };

        let barrier = std::sync::Arc::new(std::sync::Barrier::new(3));
        let locks = test_lock_directory(temp.path());
        let first_barrier = barrier.clone();
        let first_locks = locks.clone();
        let first_import = std::thread::spawn(move || {
            first_barrier.wait();
            execute_image_library_import(first, &first_locks, None)
        });
        let second_barrier = barrier.clone();
        let second_locks = locks.clone();
        let second_import = std::thread::spawn(move || {
            second_barrier.wait();
            execute_image_library_import(second, &second_locks, None)
        });
        barrier.wait();
        let results = [first_import.join().unwrap(), second_import.join().unwrap()];

        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(results.iter().filter(|result| result.is_err()).count(), 1);
        let image_content = std::fs::read(&image).unwrap();
        let metadata_content = std::fs::read_to_string(&metadata).unwrap();
        if image_content == b"image" {
            assert!(metadata_content.contains("alt: Photo"));
        } else {
            assert_eq!(image_content, b"second-image");
            assert!(metadata_content.contains("alt: Second"));
        }
        assert_eq!(
            std::fs::read_dir(Path::new(&image).parent().unwrap())
                .unwrap()
                .count(),
            2
        );
    }

    #[test]
    fn destination_reservation_reuses_an_unlocked_lock_file() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("photo.jpg");
        let locks = test_lock_directory(temp.path());
        {
            let _reservation = TransactionReservation::acquire(&locks, &[&target]).unwrap();
        }
        let _reservation = TransactionReservation::acquire(&locks, &[&target]).unwrap();
    }

    #[test]
    fn destination_reservations_conflict_in_the_same_directory() {
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("photo.jpg");
        let metadata = temp.path().join("photo.yml");
        let other_metadata = temp.path().join("other.yml");
        let locks = test_lock_directory(temp.path());
        let paired = TransactionReservation::acquire(&locks, &[&metadata, &image]).unwrap();

        assert!(TransactionReservation::acquire(&locks, &[&image]).is_err());
        assert!(TransactionReservation::acquire(&locks, &[&other_metadata, &image]).is_err());

        drop(paired);
        // Programs that other tests start have it for a moment, until they run.
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while let Err(error) = TransactionReservation::acquire(&locks, &[&image, &metadata]) {
            assert!(std::time::Instant::now() < end, "{error}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn concurrent_destination_reservations_conflict_across_filename_casing() {
        let temp = tempfile::tempdir().unwrap();
        let locks = test_lock_directory(temp.path());
        let uppercase = temp.path().join("Photo.jpg");
        let lowercase = temp.path().join("photo.jpg");
        let first = TransactionReservation::acquire(&locks, &[&uppercase]).unwrap();

        let competing_locks = locks.clone();
        let competing_target = lowercase.clone();
        let competing = std::thread::spawn(move || {
            TransactionReservation::acquire(&competing_locks, &[&competing_target])
        })
        .join()
        .unwrap();

        assert!(competing.is_err());
        drop(first);
        assert!(TransactionReservation::acquire(&locks, &[&lowercase]).is_ok());
    }

    #[test]
    fn media_import_copies_only_the_file_inside_its_folder() {
        let temp = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        let source_file = source.path().join("guide.pdf");
        std::fs::write(&source_file, b"pdf").unwrap();
        let request = || FileMediaImportRequest {
            repository_root: temp.path().to_text(),
            media_root: temp.path().join("public").to_text(),
            source_file_path: source_file.to_text(),
            directory: "downloads/guides".into(),
        };

        std::fs::create_dir(temp.path().join("public")).unwrap();
        let create = |directory: &str| {
            let media_root = temp.path().join("public").to_text();
            create_file_media_directory(temp.path().to_text(), media_root, directory.into())
        };
        create("downloads").unwrap();
        assert!(temp.path().join("public/downloads").is_dir());
        assert!(create("../outside").is_err());

        let locks = test_lock_directory(temp.path());
        let imported = execute_file_media_import(request(), &locks).unwrap();
        assert_eq!(
            Path::new(&imported),
            temp.path()
                .canonical()
                .unwrap()
                .join("public/downloads/guides/guide.pdf")
        );
        assert_eq!(std::fs::read(&imported).unwrap(), b"pdf");
        assert_eq!(
            std::fs::read_dir(temp.path().join("public/downloads/guides"))
                .unwrap()
                .count(),
            1
        );
        assert!(execute_file_media_import(request(), &locks).is_err());

        let traversal = FileMediaImportRequest {
            directory: "../outside".into(),
            ..request()
        };
        assert!(execute_file_media_import(traversal, &locks).is_err());
    }

    #[test]
    fn concurrent_media_import_never_overwrites_the_winner() {
        let temp = tempfile::tempdir().unwrap();
        let first_source = tempfile::tempdir().unwrap();
        let second_source = tempfile::tempdir().unwrap();
        let first_file = first_source.path().join("shared.pdf");
        let second_file = second_source.path().join("shared.pdf");
        std::fs::write(&first_file, b"first").unwrap();
        std::fs::write(&second_file, b"second").unwrap();
        std::fs::create_dir_all(temp.path().join("public/downloads")).unwrap();

        let barrier = std::sync::Arc::new(std::sync::Barrier::new(3));
        let request = |source_file: &Path| FileMediaImportRequest {
            repository_root: temp.path().to_text(),
            media_root: temp.path().join("public").to_text(),
            source_file_path: source_file.to_text(),
            directory: "downloads".into(),
        };
        let first_request = request(&first_file);
        let second_request = request(&second_file);
        let locks = test_lock_directory(temp.path());
        let first_barrier = barrier.clone();
        let first_locks = locks.clone();
        let first = std::thread::spawn(move || {
            first_barrier.wait();
            execute_file_media_import(first_request, &first_locks)
        });
        let second_barrier = barrier.clone();
        let second_locks = locks.clone();
        let second = std::thread::spawn(move || {
            second_barrier.wait();
            execute_file_media_import(second_request, &second_locks)
        });
        barrier.wait();
        let results = [first.join().unwrap(), second.join().unwrap()];

        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(results.iter().filter(|result| result.is_err()).count(), 1);
        let imported = temp.path().join("public/downloads/shared.pdf");
        let content = std::fs::read(&imported).unwrap();
        assert!(content == b"first" || content == b"second");
        assert_eq!(
            std::fs::read_dir(imported.parent().unwrap())
                .unwrap()
                .count(),
            1
        );
    }

    #[test]
    fn media_management_creates_folders_and_deletes_pairs_inside_the_library() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("src/data/images");
        std::fs::create_dir_all(&library).unwrap();
        let folder = library.join("portraits");
        create_image_library_directory(library.to_text(), folder.to_text()).unwrap();
        assert!(folder.is_dir());
        assert!(create_image_library_directory(
            library.to_text(),
            temp.path().join("outside").to_text(),
        )
        .is_err());

        let image = folder.join("photo.jpg");
        let metadata = folder.join("photo.yml");
        std::fs::write(&image, b"image").unwrap();
        std::fs::write(&metadata, "image: ./photo.jpg\n").unwrap();
        delete_image_library_asset(library.to_text(), image.to_text(), metadata.to_text()).unwrap();
        assert!(!image.exists() && !metadata.exists());

        let source = library.join("source");
        let destination = library.join("destination");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&destination).unwrap();
        let image = source.join("moved.jpg");
        let metadata = source.join("moved.yml");
        std::fs::write(&image, b"image").unwrap();
        std::fs::write(&metadata, "image: ./moved.jpg\n").unwrap();
        move_image_library_asset(
            library.to_text(),
            image.to_text(),
            metadata.to_text(),
            destination.to_text(),
        )
        .unwrap();
        assert!(!image.exists() && !metadata.exists());
        assert!(destination.join("moved.jpg").is_file());
        assert!(destination.join("moved.yml").is_file());
        rename_image_library_asset(
            library.to_text(),
            destination.join("moved.jpg").to_text(),
            destination.join("moved.yml").to_text(),
            destination.join("renamed.jpg").to_text(),
            destination.join("renamed.yml").to_text(),
            "image: ./renamed.jpg\n".to_string(),
        )
        .unwrap();
        assert!(!destination.join("moved.jpg").exists());
        assert!(!destination.join("moved.yml").exists());
        assert_eq!(
            std::fs::read_to_string(destination.join("renamed.yml")).unwrap(),
            "image: ./renamed.jpg\n"
        );
        assert!(move_image_library_asset(
            library.to_text(),
            destination.join("renamed.jpg").to_text(),
            destination.join("renamed.yml").to_text(),
            temp.path().to_text(),
        )
        .is_err());

        let album = library.join("album");
        let archive = library.join("archive");
        std::fs::create_dir_all(album.join("nested")).unwrap();
        std::fs::create_dir_all(&archive).unwrap();
        std::fs::write(album.join("nested/photo.jpg"), b"image").unwrap();
        move_image_library_directory(library.to_text(), album.to_text(), archive.to_text())
            .unwrap();
        let moved_album = archive.join("album");
        assert!(moved_album.join("nested/photo.jpg").is_file());
        assert!(move_image_library_directory(
            library.to_text(),
            moved_album.to_text(),
            moved_album.join("nested").to_text(),
        )
        .is_err());
        delete_image_library_directory(library.to_text(), moved_album.to_text()).unwrap();
        assert!(!moved_album.exists());
        assert!(delete_image_library_directory(library.to_text(), library.to_text(),).is_err());
    }

    #[test]
    fn file_media_management_is_root_scoped_and_metadata_agnostic() {
        let temp = tempfile::tempdir().unwrap();
        let media_root = temp.path().join("media");
        let destination = media_root.join("destination");
        for directory in ["source", "destination"] {
            create_file_media_directory(
                temp.path().to_text(),
                media_root.to_text(),
                directory.to_string(),
            )
            .unwrap();
        }
        let picked = temp.path().join("clip.mp4");
        std::fs::write(&picked, b"video").unwrap();
        let imported = execute_file_media_import(
            FileMediaImportRequest {
                repository_root: temp.path().to_text(),
                media_root: media_root.to_text(),
                source_file_path: picked.to_text(),
                directory: "source".to_string(),
            },
            &test_lock_directory(temp.path()),
        )
        .unwrap();
        let file = PathBuf::from(imported);

        move_media_file(media_root.to_text(), file.to_text(), destination.to_text()).unwrap();
        let moved = destination.join("clip.mp4");
        assert!(moved.is_file());
        assert!(
            move_media_file(media_root.to_text(), moved.to_text(), temp.path().to_text(),).is_err()
        );
        let renamed = destination.join("renamed.mp4");
        rename_media_file(media_root.to_text(), moved.to_text(), renamed.to_text()).unwrap();
        assert!(renamed.is_file());
        delete_media_file(media_root.to_text(), renamed.to_text()).unwrap();
        assert!(!renamed.exists());

        let album = media_root.join("album");
        std::fs::create_dir_all(album.join("nested")).unwrap();
        std::fs::write(album.join("nested/cover.webp"), b"image").unwrap();
        move_media_directory(media_root.to_text(), album.to_text(), destination.to_text()).unwrap();
        let moved_album = destination.join("album");
        assert!(moved_album.join("nested/cover.webp").is_file());
        delete_media_directory(media_root.to_text(), moved_album.to_text()).unwrap();
        assert!(!moved_album.exists());
    }

    #[test]
    fn paired_import_rolls_back_each_finalize_stage() {
        for stage in [
            "after-image-stage",
            "after-metadata-stage",
            "after-image-finalize",
        ] {
            let temp = tempfile::tempdir().unwrap();
            let plan = import_plan(temp.path());
            let image = plan.destination_image_path.clone();
            let metadata = plan.destination_metadata_path.clone();
            let locks = test_lock_directory(temp.path());
            assert!(execute_image_library_import(plan, &locks, Some(stage)).is_err());
            assert!(
                !Path::new(&image).exists() && !Path::new(&metadata).exists(),
                "left files after {stage}"
            );
            execute_image_library_import(import_plan(temp.path()), &locks, None)
                .unwrap_or_else(|error| panic!("reservation remained after {stage}: {error}"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn managed_paths_reject_symlink_escape() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let library = temp.path().join("library");
        std::fs::create_dir(&library).unwrap();
        symlink(outside.path(), library.join("escape")).unwrap();
        let target = library.join("escape/photo.jpg");
        assert!(managed_target(&library, target.to_str().unwrap(), true).is_err());
    }
}
