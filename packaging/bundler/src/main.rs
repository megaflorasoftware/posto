//! posto-bundler: packages the Posto desktop app for release.
//!
//! ```text
//! posto-bundler bundle --target <triple> --out <dir> [--formats app,dmg,...] [--require-signing]
//! posto-bundler manifest --dir <dir> --version <x.y.z> --base-url <url> --out <latest.json>
//!                        [--notes <text>] [--pubkey <base64 or file>] [--complete]
//! posto-bundler keygen <path>
//! ```
//!
//! Run from the repository root after `cargo build --release -p posto
//! --target <triple>`. See docs/releasing.md.

mod config;
mod manifest;
mod release;
mod sign;

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{anyhow, bail, Context, Result};
use tauri_bundler::PackageType;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    if let Err(err) = run(std::env::args().skip(1).collect()) {
        eprintln!("error: {err:#}");
        std::process::exit(1);
    }
}

fn run(args: Vec<String>) -> Result<()> {
    let (command, rest) = args.split_first().ok_or_else(|| anyhow!(USAGE))?;
    let mut args = Args::parse(rest)?;
    match command.as_str() {
        "bundle" => bundle(&mut args),
        "manifest" => write_manifest(&mut args),
        "keygen" => {
            let path = args.positional.first().ok_or_else(|| anyhow!(USAGE))?;
            sign::generate(Path::new(path))?;
            println!("wrote {path} and its .pub");
            Ok(())
        }
        _ => bail!(USAGE),
    }
}

const USAGE: &str =
    "usage: posto-bundler bundle|manifest|keygen ... (see packaging/bundler/src/main.rs)";

/// `--name value` pairs, `--flag`s and positional arguments.
struct Args {
    values: BTreeMap<String, String>,
    flags: Vec<String>,
    positional: Vec<String>,
}

impl Args {
    const FLAGS: &'static [&'static str] = &["require-signing", "complete"];

    fn parse(args: &[String]) -> Result<Args> {
        let mut parsed = Args {
            values: BTreeMap::new(),
            flags: Vec::new(),
            positional: Vec::new(),
        };
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            match arg.strip_prefix("--") {
                Some(flag) if Self::FLAGS.contains(&flag) => parsed.flags.push(flag.into()),
                Some(name) => {
                    let value = iter
                        .next()
                        .ok_or_else(|| anyhow!("--{name} needs a value"))?;
                    parsed.values.insert(name.into(), value.clone());
                }
                None => parsed.positional.push(arg.clone()),
            }
        }
        Ok(parsed)
    }

    fn take(&mut self, name: &str) -> Option<String> {
        self.values.remove(name)
    }

    fn require(&mut self, name: &str) -> Result<String> {
        self.take(name)
            .ok_or_else(|| anyhow!("--{name} is required"))
    }

    fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f == name)
    }

    fn done(&self) -> Result<()> {
        match self.values.keys().next() {
            Some(extra) => bail!("unknown option --{extra}"),
            None => Ok(()),
        }
    }
}

/// tauri-bundler writes the package type over this text, and only warns when
/// it can't. The installed app could then never update itself.
fn check_package_marker(binary: &Path) -> Result<()> {
    const MARKER: &[u8] = b"__TAURI_BUNDLE_TYPE_VAR_UNK";
    let bytes = fs::read(binary).with_context(|| format!("reading {}", binary.display()))?;
    let count = bytes
        .windows(MARKER.len())
        .filter(|window| *window == MARKER)
        .count();
    if count != 1 {
        bail!(
            "{} holds the package marker {count} times instead of once",
            binary.display()
        );
    }
    Ok(())
}

fn bundle(args: &mut Args) -> Result<()> {
    let target = args.require("target")?;
    let out = PathBuf::from(args.require("out")?);
    let formats = args
        .take("formats")
        .map(|f| parse_formats(&f))
        .transpose()?;
    let require_signing = args.flag("require-signing");
    args.done()?;

    let repo = std::env::current_dir()?;
    if !repo.join("crates/posto/Cargo.toml").is_file() {
        bail!("run posto-bundler from the repository root");
    }
    let (package, target_dir) = cargo_metadata(&repo)?;
    let binary = |dir: &Path| {
        dir.join(if target.contains("windows") {
            "posto.exe"
        } else {
            "posto"
        })
    };
    let bin_dir = [target_dir.join(&target).join("release"), target_dir.join("release")]
        .into_iter()
        .find(|dir| binary(dir).is_file())
        .ok_or_else(|| {
            anyhow!("no release build of posto for {target}; run `cargo build --release -p posto --target {target}` first")
        })?;

    // Checked before bundling, so a missing secret fails in seconds rather
    // than after a notarized build.
    let key = sign::key_from_env()?;
    if key.is_none() && require_signing {
        bail!("TAURI_SIGNING_PRIVATE_KEY is not set");
    }
    // Bundling runs downloaded tools, which have no business with the key.
    std::env::remove_var("TAURI_SIGNING_PRIVATE_KEY");
    std::env::remove_var("TAURI_SIGNING_PRIVATE_KEY_PASSWORD");

    if !target.contains("apple") {
        check_package_marker(&binary(&bin_dir))?;
    }
    let settings = config::settings(&repo, &bin_dir, &target, &package, formats)?;
    let bundles = tauri_bundler::bundle_project(&settings).context("bundling failed")?;

    fs::create_dir_all(&out)?;
    let mut platforms = BTreeMap::new();
    for bundle in &bundles {
        for path in &bundle.bundle_paths {
            let Some(artifact) =
                release::artifact(&bundle.package_type, path, &target, &package.version)?
            else {
                continue;
            };
            let dest = out.join(&artifact.file);
            fs::copy(path, &dest).with_context(|| format!("copying {}", path.display()))?;
            log::info!("{}", dest.display());
            if artifact.keys.is_empty() {
                continue;
            }
            match &key {
                Some(key) => {
                    let sig = sign::sign_file(key, &dest, &package.version)?;
                    log::info!("{}", sig.display());
                }
                None => log::warn!(
                    "not signing {} (no TAURI_SIGNING_PRIVATE_KEY)",
                    artifact.file
                ),
            }
            for feed_key in artifact.keys {
                if platforms
                    .insert(feed_key.clone(), artifact.file.clone())
                    .is_some()
                {
                    bail!("two files for {feed_key}");
                }
            }
        }
    }

    let fragment = manifest::Fragment {
        target: target.clone(),
        version: package.version.clone(),
        platforms,
    };
    let path = out.join(format!("platforms-{target}.json"));
    fs::write(&path, serde_json::to_string_pretty(&fragment)? + "\n")?;
    log::info!("{}", path.display());
    Ok(())
}

fn write_manifest(args: &mut Args) -> Result<()> {
    let dir = PathBuf::from(args.require("dir")?);
    let version = args.require("version")?;
    let base_url = args.require("base-url")?;
    let out = PathBuf::from(args.require("out")?);
    let notes = args.take("notes");
    let pub_date = args.take("pub-date");
    let pubkey = match args.take("pubkey") {
        Some(key) if Path::new(&key).is_file() => fs::read_to_string(&key)?.trim().to_string(),
        Some(key) => key,
        None => posto_updater::PUBKEY.to_string(),
    };
    let complete = args.flag("complete");
    args.done()?;

    let options = manifest::Options {
        dir: &dir,
        version: &version,
        base_url: &base_url,
        notes,
        pub_date,
        pubkey: &pubkey,
        complete,
    };
    manifest::write(&options, &out)?;
    println!("wrote {}", out.display());
    Ok(())
}

fn parse_formats(list: &str) -> Result<Vec<PackageType>> {
    list.split(',')
        .map(|name| {
            Ok(match name.trim() {
                "app" => PackageType::MacOsBundle,
                "dmg" => PackageType::Dmg,
                "nsis" => PackageType::Nsis,
                "msi" => PackageType::WindowsMsi,
                "deb" => PackageType::Deb,
                "rpm" => PackageType::Rpm,
                "appimage" => PackageType::AppImage,
                other => bail!("unknown format {other}"),
            })
        })
        .collect()
}

/// The app's version and description, and cargo's target folder (which
/// honors CARGO_TARGET_DIR).
fn cargo_metadata(repo: &Path) -> Result<(config::Package, PathBuf)> {
    let output = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--manifest-path",
        ])
        .arg(repo.join("Cargo.toml"))
        .output()
        .context("running cargo metadata")?;
    if !output.status.success() {
        bail!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let posto = metadata["packages"]
        .as_array()
        .and_then(|packages| packages.iter().find(|p| p["name"] == config::BINARY))
        .context("no posto package in the workspace")?;
    let text = |key: &str| posto[key].as_str().map(str::to_string);
    let package = config::Package {
        version: text("version").context("posto has no version")?,
        description: text("description").unwrap_or_default(),
        homepage: text("homepage"),
        license: text("license"),
    };
    let target_dir = metadata["target_directory"]
        .as_str()
        .map(PathBuf::from)
        .context("cargo metadata has no target_directory")?;
    Ok((package, target_dir))
}
