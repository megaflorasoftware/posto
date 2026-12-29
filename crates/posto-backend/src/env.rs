//! The environment a site's tools run in.
//!
//! When node (or the project's package manager) is missing from the system,
//! posto provisions its own copies rather than touching the system: the
//! official Node binaries go into the app data dir, and corepack shims for
//! pnpm/yarn go next to them. Every process posto spawns gets these
//! directories prepended to PATH, so system installs still win when present.
//! Every function blocks, most of them on a child process.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::devserver::serving;
use crate::{trust, Backend};
use posto_core::project::detect::WORKSPACE_MANIFESTS;
use posto_core::project::package_json::PackageJson;

/// Adopts the login shell's environment (PATH above all). Apps launched
/// from Finder or a desktop launcher get a minimal PATH, so the preview's
/// dev server couldn't find node or npx. Call it once at startup, before
/// any other thread starts, since it sets environment variables.
pub fn fix_path_env() -> Result<(), String> {
    fix_path_env::fix().map_err(|error| error.to_string())
}

/// Node version posto provisions when the system has none. Pinned so the
/// download URL and the extracted directory name are deterministic.
const MANAGED_NODE_VERSION: &str = "22.14.0";

/// Platform half of nodejs.org's release file names, e.g. "darwin-arm64".
fn node_dist_slug() -> Result<String, String> {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        "linux" => "linux",
        "windows" => "win",
        other => return Err(format!("No Node.js binaries published for OS: {other}")),
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        other => return Err(format!("No Node.js binaries published for CPU: {other}")),
    };
    Ok(format!("{os}-{arch}"))
}

fn managed_node_root(backend: &Backend) -> Option<std::path::PathBuf> {
    backend.dirs().data_dir().ok().map(|d| d.join("node"))
}

/// Directory holding the managed runtime's executables, if the platform is
/// supported (whether or not the runtime is actually installed yet).
fn managed_node_bin(backend: &Backend) -> Option<std::path::PathBuf> {
    let slug = node_dist_slug().ok()?;
    let dir = managed_node_root(backend)?.join(format!("node-v{MANAGED_NODE_VERSION}-{slug}"));
    // Windows zips put node.exe at the archive root; unix tarballs use bin/.
    Some(if cfg!(windows) { dir } else { dir.join("bin") })
}

fn corepack_shim_dir(backend: &Backend) -> Option<std::path::PathBuf> {
    backend
        .dirs()
        .data_dir()
        .ok()
        .map(|d| d.join("corepack-shims"))
}

/// PATH for spawned tools: corepack shims and the managed Node runtime first,
/// then the system PATH, so posto's copies fill gaps without shadowing
/// intentional system installs of *other* tools.
pub(crate) fn setup_path(backend: &Backend) -> String {
    let sep = if cfg!(windows) { ";" } else { ":" };
    let mut parts = Vec::new();
    if let Some(d) = corepack_shim_dir(backend) {
        parts.push(d.display().to_string());
    }
    if let Some(d) = managed_node_bin(backend) {
        parts.push(d.display().to_string());
    }
    parts.push(std::env::var("PATH").unwrap_or_default());
    parts.join(sep)
}

/// Runs a command-line tool by name. On Windows most of Node's are `.cmd`
/// files, which only the command prompt finds; its window stays hidden.
fn tool_command(tool: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut cmd = Command::new("cmd");
        cmd.arg("/C").arg(tool).creation_flags(CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(not(windows))]
    Command::new(tool)
}

/// What `<tool> --version` prints under posto's PATH, or None if it can't run. Corepack
/// networking is disabled so probing a pnpm/yarn shim reports "missing"
/// instead of silently downloading — installs belong to the install step.
fn tool_version(backend: &Backend, tool: &str, cwd: Option<&Path>) -> Option<String> {
    tool_output(backend, tool, "--version", cwd)
}

fn tool_output(
    backend: &Backend,
    tool: &str,
    argument: &str,
    cwd: Option<&Path>,
) -> Option<String> {
    let mut cmd = tool_command(tool);
    cmd.arg(argument)
        .env("PATH", setup_path(backend))
        .env("COREPACK_ENABLE_NETWORK", "0")
        .env("COREPACK_ENABLE_DOWNLOAD_PROMPT", "0")
        .stdin(Stdio::null());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!v.is_empty()).then_some(v)
}

/// What a site's dev server needs, and which of it is there.
#[derive(Clone, Debug, PartialEq)]
pub struct EnvCheck {
    /// For a site that needs Node.
    pub node: Option<NodeCheck>,
    /// For a site that needs a program Posto can't install.
    pub tool: Option<ToolCheck>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NodeCheck {
    pub version: Option<String>,
    /// "npm", "pnpm", "yarn" or "bun".
    pub package_manager: String,
    pub package_manager_version: Option<String>,
    /// How to get the package manager, when Posto can't install it.
    pub package_manager_missing: Option<&'static str>,
    pub needs_install: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolCheck {
    pub label: &'static str,
    /// Its version, or how to get it.
    pub version: Result<String, &'static str>,
}

/// Fails for a site that Posto doesn't know how to serve.
pub fn check_environment(backend: &Backend, root: String) -> Result<EnvCheck, String> {
    trust::require(backend, &root)?;
    let serving = serving(&root)?;
    let path = Path::new(&root);
    // cwd matters for corepack shims: a `packageManager` pin in package.json
    // decides which pnpm/yarn version the shim resolves.
    let node = serving.needs_node.then(|| {
        let packages = dependency_root(path);
        let pm = package_manager(packages);
        let needs_install = needs_install(&root);
        // Yarn and pnpm start what a site's own files name, whatever they're asked, and
        // nobody has agreed to that yet.
        let own = backend.dirs().data_dir().ok();
        let own = own.filter(|own| std::fs::create_dir_all(own).is_ok());
        let folder = match needs_install {
            true => own.unwrap_or_else(std::env::temp_dir),
            false => packages.to_path_buf(),
        };
        NodeCheck {
            version: tool_version(backend, "node", None),
            package_manager: pm.to_string(),
            package_manager_version: tool_version(backend, pm, Some(&folder)),
            package_manager_missing: (pm == "bun").then_some(BUN_MISSING),
            needs_install,
        }
    });
    let tool = serving.tool.map(|tool| ToolCheck {
        label: tool.label,
        version: tool_output(backend, tool.program, tool.version_argument, Some(path))
            .map(|output| version_number(&output))
            .ok_or(tool.missing),
    });
    Ok(EnvCheck { node, tool })
}

/// `0.173.1` in `hugo v0.173.1-854946+extended darwin/arm64 …`.
fn version_number(output: &str) -> String {
    let is_number = |word: &&str| word.starts_with(|char: char| char.is_ascii_digit());
    output
        .split_whitespace()
        .map(|word| word.trim_start_matches('v'))
        .find(is_number)
        .and_then(|word| word.split(['-', '+']).next())
        .unwrap_or_default()
        .to_string()
}

/// Downloads Node.js into app data when the system has none, and returns
/// the version that runs.
pub fn install_node(backend: &Backend) -> Result<String, String> {
    if let Some(v) = tool_version(backend, "node", None) {
        return Ok(v); // present since the check (or a previous managed install)
    }
    let slug = node_dist_slug()?;
    let root = managed_node_root(backend).ok_or("No app data directory available")?;
    std::fs::create_dir_all(&root).map_err(|e| format!("Failed to create runtime dir: {e}"))?;
    let ext = if cfg!(windows) { "zip" } else { "tar.gz" };
    let archive_name = format!("node-v{MANAGED_NODE_VERSION}-{slug}.{ext}");
    let url = format!("https://nodejs.org/dist/v{MANAGED_NODE_VERSION}/{archive_name}");
    let archive = root.join(&archive_name);
    // curl and (bsd)tar ship with macOS, Windows 10+, and virtually all Linux
    // distros; bsdtar extracts both .tar.gz and .zip.
    let status = Command::new("curl")
        .args(["-fsSL", "--retry", "2", "-o"])
        .arg(&archive)
        .arg(&url)
        .status()
        .map_err(|e| format!("Failed to run curl: {e}"))?;
    if !status.success() {
        let _ = std::fs::remove_file(&archive);
        return Err(format!("Failed to download Node.js from {url}"));
    }
    let status = Command::new("tar")
        .arg("-xf")
        .arg(&archive)
        .arg("-C")
        .arg(&root)
        .status()
        .map_err(|e| format!("Failed to run tar: {e}"))?;
    let _ = std::fs::remove_file(&archive);
    if !status.success() {
        return Err("Failed to extract the Node.js runtime".to_string());
    }
    tool_version(backend, "node", None)
        .ok_or_else(|| "Node.js was downloaded but isn't runnable".to_string())
}

/// Provisions the site's package manager through corepack when it's
/// missing, and returns its version.
pub fn install_package_manager(backend: &Backend, root: String) -> Result<String, String> {
    trust::require(backend, &root)?;
    let path = dependency_root(Path::new(&root));
    let pm = package_manager(path);
    if let Some(v) = tool_version(backend, pm, Some(path)) {
        return Ok(v);
    }
    if pm == "npm" {
        // npm ships inside every Node distribution, so a missing npm means a
        // broken Node install — corepack can't help.
        return Err("npm should come with Node.js but wasn't found — reinstall Node.js".into());
    }
    if pm == "bun" {
        return Err(BUN_MISSING.into());
    }
    let shim_dir = corepack_shim_dir(backend).ok_or("No app data directory available")?;
    std::fs::create_dir_all(&shim_dir).map_err(|e| format!("Failed to create shim dir: {e}"))?;
    // Corepack ships with Node. Shims go into posto's own directory — never
    // into the Node bin dir, which isn't writable for system installs.
    let output = tool_command("corepack")
        .args(["enable", "--install-directory"])
        .arg(&shim_dir)
        .arg(pm)
        .env("PATH", setup_path(backend))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Failed to run corepack (is Node.js installed?): {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "corepack enable failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    // First run through the shim downloads the actual package manager
    // (version pinned by package.json's `packageManager` field, if any).
    let output = tool_command(pm)
        .arg("--version")
        .current_dir(path)
        .env("PATH", setup_path(backend))
        .env("COREPACK_ENABLE_DOWNLOAD_PROMPT", "0")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Failed to run {pm}: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        Err(format!(
            "Failed to provision {pm} via corepack: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// Corepack doesn't provide it.
const BUN_MISSING: &str = "Not found. Install it as described at bun.sh/docs/installation \
     (on a Mac: brew install oven-sh/bun/bun), then retry.";

/// The one `package.json` names, else the one whose lockfile is there.
fn package_manager(root: &Path) -> &'static str {
    const LOCKFILES: [(&str, &str); 5] = [
        ("pnpm", "pnpm-lock.yaml"),
        // Before Yarn's, which Bun can write too.
        ("bun", "bun.lock"),
        ("bun", "bun.lockb"),
        ("yarn", "yarn.lock"),
        ("npm", "package-lock.json"),
    ];
    let package = read_package(root);
    let named = package.as_ref().and_then(PackageJson::package_manager);
    LOCKFILES
        .iter()
        .find(|(name, _)| named == Some(name))
        .or_else(|| LOCKFILES.iter().find(|(_, file)| root.join(file).exists()))
        .map_or("npm", |(name, _)| name)
}

fn read_package(folder: &Path) -> Option<PackageJson> {
    let source = std::fs::read_to_string(folder.join("package.json")).ok()?;
    PackageJson::parse(&source).ok()
}

fn has_workspace_manifest(path: &Path) -> bool {
    WORKSPACE_MANIFESTS
        .iter()
        .any(|name| path.join(name).is_file())
        || read_package(path).is_some_and(|package| package.has_workspaces())
}

/// Where the site's packages are installed from: its workspace's root, when
/// it's part of one.
fn dependency_root(path: &Path) -> &Path {
    let mut current = Some(path);
    let mut workspace = None;
    while let Some(dir) = current {
        if has_workspace_manifest(dir) {
            workspace = Some(dir);
        }
        if dir.join(".git").exists() {
            break;
        }
        current = dir.parent();
    }
    workspace.unwrap_or(path)
}

/// The `node_modules` folders that programs for the site can be in, its own
/// first.
pub(crate) fn package_folders(site: &Path) -> Vec<PathBuf> {
    let top = dependency_root(site);
    site.ancestors()
        .take_while(|folder| folder.starts_with(top))
        .map(|folder| folder.join("node_modules"))
        .collect()
}

/// Whether the site has packages that aren't installed.
pub(crate) fn needs_install(root: &str) -> bool {
    let site = Path::new(root);
    let has_packages =
        read_package(site).is_some_and(|package| package.dependencies().next().is_some());
    let installed = if package_manager(dependency_root(site)) == "pnpm" {
        site.join("node_modules").exists()
    } else {
        // npm, Yarn and Bun put a workspace's packages at its top.
        package_folders(site).iter().any(|folder| folder.exists())
    };
    has_packages && !installed
}

/// Runs the package manager's install in the site's dependency root (its
/// workspace root, when it's part of one).
pub fn install_dependencies(backend: &Backend, root: String) -> Result<(), String> {
    trust::require(backend, &root)?;
    let selected = Path::new(&root);
    let path = dependency_root(selected);
    let pm = package_manager(path);
    let output = tool_command(pm)
        .arg("install")
        .current_dir(path)
        .env("PATH", setup_path(backend))
        // CI=true keeps pnpm from aborting on interactive prompts without a TTY.
        .env("CI", "true")
        .env("COREPACK_ENABLE_DOWNLOAD_PROMPT", "0")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Failed to run {pm} install: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: Vec<&str> = stderr.lines().rev().take(5).collect();
        Err(format!(
            "{pm} install failed: {}",
            tail.into_iter().rev().collect::<Vec<_>>().join("\n")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::PathExt as _;

    #[test]
    fn versions_are_found_in_what_tools_print() {
        for (output, version) in [
            (
                "hugo v0.173.1-854946429e+extended darwin/arm64 BuildDate=2026-12-24",
                "0.173.1",
            ),
            ("Bundler version 4.0.23", "4.0.23"),
            ("jekyll 4.4.1", "4.4.1"),
        ] {
            assert_eq!(version_number(output), version);
        }
    }

    #[test]
    fn the_package_manager_is_named_or_left_a_lockfile() {
        let manager = |package: &str, lockfiles: &[&str]| {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("package.json"), package).unwrap();
            for name in lockfiles {
                std::fs::write(dir.path().join(name), "").unwrap();
            }
            package_manager(dir.path())
        };
        assert_eq!(manager("{}", &[]), "npm");
        assert_eq!(manager("{}", &["bun.lock"]), "bun");
        assert_eq!(manager("{}", &["bun.lockb"]), "bun");
        assert_eq!(manager("{}", &["yarn.lock"]), "yarn");
        assert_eq!(manager("{}", &["yarn.lock", "bun.lockb"]), "bun");
        let named = |name: &str| format!(r#"{{"packageManager":"{name}"}}"#);
        assert_eq!(manager(&named("bun@1.3.14"), &[]), "bun");
        assert_eq!(manager(&named("pnpm@10.4.0+sha512.abc"), &[]), "pnpm");
        assert_eq!(manager(&named("npm@11.0.0"), &["yarn.lock"]), "npm");
        // Nothing Posto knows how to run.
        assert_eq!(manager(&named("vlt@1.0.0"), &["yarn.lock"]), "yarn");
    }

    #[cfg(unix)]
    #[test]
    fn package_managers_are_only_asked_in_a_site_that_is_installed() {
        use std::os::unix::fs::PermissionsExt as _;
        for (manager, lockfile) in [("yarn", "yarn.lock"), ("pnpm", "pnpm-lock.yaml")] {
            let dir = tempfile::tempdir().unwrap();
            let (site, app) = (dir.path().join("site"), dir.path().join("app"));
            let backend = Backend::new(crate::AppDirs::in_root(&app));
            let program = corepack_shim_dir(&backend).unwrap().join(manager);
            let asked = dir.path().join("asked");
            std::fs::create_dir_all(&site).unwrap();
            std::fs::create_dir_all(program.parent().unwrap()).unwrap();
            let script = format!("#!/bin/sh\npwd -P > '{}'\necho 4.9.1\n", asked.display());
            std::fs::write(&program, script).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            let package = r#"{"dependencies":{"astro":"7"}}"#;
            std::fs::write(site.join("package.json"), package).unwrap();
            std::fs::write(site.join(lockfile), "").unwrap();

            trust::trust(&backend, &site.to_text(), &site.to_text()).unwrap();
            let asked_in = || {
                let node = check_environment(&backend, site.to_text()).unwrap().node;
                let node = node.unwrap();
                assert_eq!(node.package_manager, manager);
                assert_eq!(node.package_manager_version.as_deref(), Some("4.9.1"));
                let folder = std::fs::read_to_string(&asked).unwrap();
                (node.needs_install, PathBuf::from(folder.trim_end()))
            };
            let data = app.join("data").canonicalize().unwrap();
            assert_eq!(asked_in(), (true, data));
            std::fs::create_dir(site.join("node_modules")).unwrap();
            assert_eq!(asked_in(), (false, site.canonicalize().unwrap()));
        }
    }

    #[test]
    fn a_workspaces_packages_are_installed_at_its_top_or_beside_each_site() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, site) = (dir.path().join("repo"), dir.path().join("repo/apps/site"));
        let write = |path: PathBuf, source: &str| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, source).unwrap();
        };
        let package = r#"{"dependencies":{"astro":"7"}}"#;
        write(repo.join("package.json"), r#"{"workspaces":["apps/*"]}"#);
        write(site.join("package.json"), package);
        assert!(needs_install(&site.to_text()));

        write(repo.join("node_modules/.package-lock.json"), "{}");
        assert!(!needs_install(&site.to_text()));
        assert_eq!(
            package_folders(&site),
            [&site, &repo.join("apps"), &repo].map(|folder| folder.join("node_modules"))
        );

        // A site that was just pulled has none of its links yet.
        write(repo.join("pnpm-lock.yaml"), "");
        assert!(needs_install(&site.to_text()));
        write(site.join("node_modules/.keep"), "");
        assert!(!needs_install(&site.to_text()));

        // There's nothing to install.
        let plain = dir.path().join("plain");
        write(plain.join("package.json"), r#"{"scripts":{"dev":"serve"}}"#);
        assert!(!needs_install(&plain.to_text()));
    }
}
