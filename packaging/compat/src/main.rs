//! Checks a release folder (latest.json, the packages and their .sig files)
//! against tauri-plugin-updater 2.10.1, the updater inside every installed
//! Tauri build of Posto. It serves the folder from 127.0.0.1 and, for each
//! feed key this OS's installs read, runs the plugin's own code:
//!
//! - `check`: parses the feed and picks the key's download;
//! - `download`: fetches it and verifies the minisign signature;
//! - on macOS, `install`: unpacks the `.app.tar.gz` over a stand-in
//!   `Posto.app` in a temp folder, exactly as an installed 0.10.2 would;
//! - on Linux, `install` of the AppImage over a stand-in file;
//! - Windows installers and deb/rpm packages are only identified the way
//!   the plugin does before it runs them (running them would install Posto).
//!
//! It also checks that a feed signed by another key is refused.
//!
//! ```text
//! posto-updater-compat <release dir> <public key: base64 text or a file>
//! ```

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::Arc,
    thread,
};

use anyhow::{anyhow, bail, ensure, Context, Result};
use tauri::{test::MockRuntime, App};
use tauri_plugin_updater::UpdaterExt;

/// The version the stand-in app reports. Installs run 0.10.2 or older; 0.0.0
/// keeps the check meaningful for packaging builds that still carry 0.10.2.
const INSTALLED: &str = "0.0.0";

fn main() {
    if let Err(err) = run() {
        eprintln!("error: {err:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, pubkey] = args.as_slice() else {
        bail!("usage: posto-updater-compat <release dir> <public key>");
    };
    let dir = PathBuf::from(dir);
    let pubkey = match Path::new(pubkey).is_file() {
        true => fs::read_to_string(pubkey)?.trim().to_string(),
        false => pubkey.clone(),
    };

    let feed: serde_json::Value = serde_json::from_slice(&fs::read(dir.join("latest.json"))?)
        .context("reading latest.json")?;
    let version = feed["version"].as_str().context("no version")?.to_string();
    let platforms = feed["platforms"].as_object().context("no platforms")?;

    let server = Server::start(&dir)?;
    // The same feed, with each download pointed at the local server. Only
    // the host changes; file names, signatures and the rest stay as built.
    let mut local = feed.clone();
    for entry in local["platforms"]
        .as_object_mut()
        .context("no platforms")?
        .values_mut()
    {
        let url = entry["url"].as_str().context("no url")?;
        let file = url.rsplit('/').next().unwrap_or_default();
        entry["url"] = server.url(file).into();
    }
    server.set_feed(serde_json::to_vec(&local)?);

    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let mut keys: Vec<&String> = platforms
        .keys()
        .filter(|k| k.starts_with(&format!("{os}-")))
        .collect();
    keys.sort();
    ensure!(!keys.is_empty(), "the feed has nothing for {os}");

    for key in keys {
        let url = platforms[key]["url"].as_str().unwrap_or_default();
        let file = url.rsplit('/').next().unwrap_or_default();
        check_key(&server, &pubkey, key, &version, &dir.join(file))
            .with_context(|| format!("{key} ({file})"))?;
    }

    // A feed whose files were signed by some other key must be refused.
    // The public half of a key generated once and thrown away.
    let stranger = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEM1Q0FEMzlDNkJGOUM3NkEKUldScXgvbHJuTlBLeFMvMXlkWElzM3puT2E5bjFmUGhhdWx0ZkRGR0EzMUY2MTUzM1JWOFpZZ3cK";
    let any_key = platforms
        .keys()
        .find(|k| k.starts_with(&format!("{os}-")))
        .context("no key")?;
    let app = mock_app(&server, stranger)?;
    let refused = tauri::async_runtime::block_on(async {
        let update = app
            .updater_builder()
            .target(any_key)
            .build()?
            .check()
            .await?;
        let update = update.ok_or_else(|| anyhow!("no update offered"))?;
        anyhow::Ok(update.download(|_, _| {}, || {}).await.is_err())
    })?;
    ensure!(refused, "a download signed by another key was accepted");
    println!("ok  a download checked against another key is refused");
    Ok(())
}

fn check_key(server: &Server, pubkey: &str, key: &str, version: &str, file: &Path) -> Result<()> {
    let expected = fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    let stage = tempfile::tempdir()?;
    // Where the plugin installs: the bundle around the executable on macOS,
    // the AppImage itself on Linux.
    let exe = if key.starts_with("darwin-") {
        let bundle = stage.path().join("Applications/Posto.app");
        fs::create_dir_all(bundle.join("Contents/MacOS"))?;
        fs::write(bundle.join("Contents/Info.plist"), "old")?;
        fs::write(bundle.join("Contents/MacOS/posto"), "old")?;
        bundle.join("Contents/MacOS/posto")
    } else {
        let image = stage.path().join("Posto.AppImage");
        fs::write(&image, "old")?;
        image
    };

    let app = mock_app(server, pubkey)?;
    let bytes = tauri::async_runtime::block_on(async {
        let updater = app
            .updater_builder()
            .target(key)
            .executable_path(&exe)
            .build()?;
        let update = updater
            .check()
            .await?
            .ok_or_else(|| anyhow!("no update offered"))?;
        ensure!(
            update.version == version,
            "offered {}, expected {version}",
            update.version
        );
        let bytes = update.download(|_, _| {}, || {}).await?;
        ensure!(bytes == expected, "downloaded bytes differ from the file");
        if key.starts_with("darwin-") || key.ends_with("-appimage") || key == "linux-x86_64" {
            update.install(&bytes)?;
        }
        anyhow::Ok(bytes)
    })?;

    let what = if key.starts_with("darwin-") {
        let bundle = exe
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .context("bundle")?;
        let info: plist::Dictionary = plist::from_file(bundle.join("Contents/Info.plist"))
            .context("the installed bundle has no readable Info.plist")?;
        let installed = info
            .get("CFBundleShortVersionString")
            .and_then(|v| v.as_string());
        ensure!(
            installed == Some(version),
            "installed bundle says {installed:?}"
        );
        let executable = info
            .get("CFBundleExecutable")
            .and_then(|v| v.as_string())
            .unwrap_or_default();
        ensure!(
            executable == "posto",
            "the executable is {executable:?}, relaunch expects posto"
        );
        ensure!(
            bundle.join("Contents/MacOS/posto").is_file(),
            "no Contents/MacOS/posto"
        );
        // The code signature must survive the plugin's unpacking (file
        // modes, no extra or missing files).
        if cfg!(target_os = "macos") {
            let status = std::process::Command::new("codesign")
                .args(["--verify", "--deep", "--strict"])
                .arg(bundle)
                .status()?;
            ensure!(
                status.success(),
                "the installed bundle fails codesign --verify"
            );
        }
        let leftovers = fs::read_dir(bundle.parent().context("parent")?)?.count();
        ensure!(
            leftovers == 1,
            "the install left {leftovers} entries next to Posto.app"
        );
        format!(
            "installed over Posto.app ({version}, {} bytes), signature intact",
            bytes.len()
        )
    } else if key.ends_with("-appimage") || key == "linux-x86_64" {
        ensure!(fs::read(&exe)? == expected, "the AppImage was not replaced");
        "installed over Posto.AppImage".to_string()
    } else if key.ends_with("-deb") {
        ensure!(
            infer::archive::is_deb(&bytes),
            "the plugin would not take this as a .deb"
        );
        "verified; the plugin identifies it as a .deb".to_string()
    } else if key.ends_with("-rpm") {
        ensure!(
            infer::archive::is_rpm(&bytes),
            "the plugin would not take this as an .rpm"
        );
        "verified; the plugin identifies it as an .rpm".to_string()
    } else if key.ends_with("-msi") {
        ensure!(
            infer::archive::is_msi(&bytes),
            "the plugin would not run this with msiexec"
        );
        "verified; the plugin runs it with msiexec".to_string()
    } else if key.starts_with("windows-") {
        ensure!(
            infer::app::is_exe(&bytes),
            "the plugin would not run this as a setup program"
        );
        ensure!(
            !infer::archive::is_zip(&bytes),
            "a zip would be unpacked, not run"
        );
        "verified; the plugin runs it as the NSIS setup program".to_string()
    } else {
        bail!("unknown key");
    };
    println!("ok  {key}: {what}");
    Ok(())
}

/// A Tauri app on the mock runtime, configured as tauri.conf.json had it,
/// but pointed at the local feed.
fn mock_app(server: &Server, pubkey: &str) -> Result<App<MockRuntime>> {
    let mut context = tauri::test::mock_context(tauri::test::noop_assets());
    context.config_mut().plugins.0.insert(
        "updater".into(),
        serde_json::json!({
            "pubkey": pubkey,
            "endpoints": [server.url("latest.json")],
            "dangerousInsecureTransportProtocol": true,
        }),
    );
    context.package_info_mut().version = INSTALLED.parse()?;
    Ok(tauri::test::mock_builder()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .build(context)?)
}

/// Serves the release folder, and the rewritten feed at /latest.json.
#[derive(Clone)]
struct Server {
    port: u16,
    dir: Arc<PathBuf>,
    feed: Arc<std::sync::Mutex<Vec<u8>>>,
}

impl Server {
    fn start(dir: &Path) -> Result<Server> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let server = Server {
            port: listener.local_addr()?.port(),
            dir: Arc::new(dir.to_path_buf()),
            feed: Arc::default(),
        };
        let handle = server.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let handle = handle.clone();
                thread::spawn(move || handle.serve(stream));
            }
        });
        Ok(server)
    }

    fn set_feed(&self, feed: Vec<u8>) {
        if let Ok(mut slot) = self.feed.lock() {
            *slot = feed;
        }
    }

    fn url(&self, file: &str) -> String {
        format!("http://127.0.0.1:{}/{file}", self.port)
    }

    fn serve(&self, mut stream: TcpStream) {
        let Ok(clone) = stream.try_clone() else {
            return;
        };
        let mut reader = BufReader::new(clone);
        let mut request = String::new();
        if reader.read_line(&mut request).is_err() {
            return;
        }
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) if line == "\r\n" => break,
                Ok(_) => {}
            }
        }
        let name = request
            .split(' ')
            .nth(1)
            .unwrap_or("/")
            .trim_start_matches('/');
        let body = if name == "latest.json" {
            self.feed.lock().map(|f| f.clone()).ok()
        } else if !name.is_empty() && !name.contains(['/', '\\']) && !name.starts_with('.') {
            fs::read(self.dir.join(name)).ok()
        } else {
            None
        };
        let response = match &body {
            Some(body) => format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            ),
            None => {
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
            }
        };
        let _ = stream.write_all(response.as_bytes());
        if let Some(body) = body {
            let _ = stream.write_all(&body);
        }
    }
}
