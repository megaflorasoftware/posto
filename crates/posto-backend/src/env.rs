//! The environment a site's tools run in.
//!
//! When node (or the project's package manager) is missing from the system,
//! posto provisions its own copies rather than touching the system: the
//! official Node binaries go into the app data dir, and corepack shims for
//! pnpm/yarn go next to them. Every process posto spawns gets these
//! directories prepended to PATH, so system installs still win when present.
//! Every function blocks, most of them on a child process.

use serde::Serialize;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::Backend;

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

/// `<tool> --version` under posto's PATH, or None if it can't run. Corepack
/// networking is disabled so probing a pnpm/yarn shim reports "missing"
/// instead of silently downloading — installs belong to the install step.
fn tool_version(backend: &Backend, tool: &str, cwd: Option<&Path>) -> Option<String> {
    let mut cmd = tool_command(tool);
    cmd.arg("--version")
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

/// Which tools a site's dev server needs are present.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvCheck {
    pub node_version: Option<String>,
    /// "npm", "pnpm" or "yarn", from the lockfile.
    pub package_manager: String,
    pub package_manager_version: Option<String>,
    pub needs_node_modules: bool,
}

pub fn check_environment(backend: &Backend, root: String) -> EnvCheck {
    let path = Path::new(&root);
    let pm = package_manager(path);
    // cwd matters for corepack shims: a `packageManager` pin in package.json
    // decides which pnpm/yarn version the shim resolves.
    EnvCheck {
        node_version: tool_version(backend, "node", None),
        package_manager: pm.to_string(),
        package_manager_version: tool_version(backend, pm, Some(path)),
        needs_node_modules: path.join("package.json").exists()
            && !path.join("node_modules").exists(),
    }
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
    let path = Path::new(&root);
    let pm = package_manager(path);
    if let Some(v) = tool_version(backend, pm, Some(path)) {
        return Ok(v);
    }
    if pm == "npm" {
        // npm ships inside every Node distribution, so a missing npm means a
        // broken Node install — corepack can't help.
        return Err("npm should come with Node.js but wasn't found — reinstall Node.js".into());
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

fn package_manager(root: &Path) -> &'static str {
    if root.join("pnpm-lock.yaml").exists() {
        "pnpm"
    } else if root.join("yarn.lock").exists() {
        "yarn"
    } else {
        "npm"
    }
}

fn has_workspace_manifest(path: &Path) -> bool {
    if path.join("pnpm-workspace.yaml").is_file()
        || path.join("lerna.json").is_file()
        || path.join("turbo.json").is_file()
    {
        return true;
    }
    std::fs::read_to_string(path.join("package.json"))
        .ok()
        .and_then(|source| serde_json::from_str::<serde_json::Value>(&source).ok())
        .is_some_and(|package| package.get("workspaces").is_some())
}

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

/// Whether the site (or the workspace it belongs to) has a `package.json`
/// but no `node_modules`.
pub fn needs_install(root: String) -> bool {
    let selected = Path::new(&root);
    let path = dependency_root(selected);
    path.join("package.json").exists() && !path.join("node_modules").exists()
}

/// Runs the package manager's install in the site's dependency root (its
/// workspace root, when it's part of one).
pub fn install_dependencies(backend: &Backend, root: String) -> Result<(), String> {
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
