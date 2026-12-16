mod support;

use std::{fs, path::Path};

#[cfg(unix)]
use posto_updater::Installed;
use posto_updater::{Error, Installation, Updater};
use support::{app_archive, feed, info_plist, Key, Route, Server};

const ARCHIVE: &str = "/Posto_0.11.0_aarch64.app.tar.gz";

/// An installed `Posto.app` (version 0.10.2) in a temp "Applications".
struct InstalledApp {
    _root: tempfile::TempDir,
    bundle: std::path::PathBuf,
}

impl InstalledApp {
    fn new() -> InstalledApp {
        let root = tempfile::tempdir().unwrap();
        let bundle = root.path().join("Applications/Posto.app");
        fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();
        fs::write(bundle.join("Contents/Info.plist"), info_plist("0.10.2")).unwrap();
        fs::write(bundle.join("Contents/MacOS/posto"), b"old binary").unwrap();
        InstalledApp {
            _root: root,
            bundle,
        }
    }

    fn installation(&self) -> Installation {
        Installation::MacApp {
            bundle: self.bundle.clone(),
        }
    }

    fn version(&self) -> String {
        fs::read_to_string(self.bundle.join("Contents/Info.plist")).unwrap()
    }

    fn assert_untouched(&self) {
        assert_eq!(self.version(), info_plist("0.10.2"));
        assert_eq!(
            fs::read(self.bundle.join("Contents/MacOS/posto")).unwrap(),
            b"old binary"
        );
        assert_eq!(siblings(&self.bundle), vec!["Posto.app".to_string()]);
    }
}

fn siblings(path: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Serves a feed for `version` whose download is `body`, signed with
/// `signature`.
fn serve(
    app: &InstalledApp,
    version: &str,
    body: Route,
    signature: &str,
) -> (Server, Updater, Key) {
    let key = Key::generate();
    let server = Server::start();
    let keys = app.installation().platform_keys();
    server.route(
        "/latest.json",
        Route::Ok(feed(version, &keys, &server.url(ARCHIVE), signature)),
    );
    server.route(ARCHIVE, body);
    let updater = Updater::with_feed(server.url("/latest.json"), key.public.clone())
        .installation(app.installation())
        .allow_http(true);
    (server, updater, key)
}

/// The usual case: a signed feed whose archive is signed by the same key.
fn signed_feed(app: &InstalledApp, archive: Vec<u8>) -> (Server, Updater) {
    let (server, updater, key) = serve(app, "0.11.0", Route::Ok(Vec::new()), "");
    let signature = key.sign(&archive, "Posto_0.11.0_aarch64.app.tar.gz", "0.11.0");
    let keys = app.installation().platform_keys();
    server.route(
        "/latest.json",
        Route::Ok(feed("0.11.0", &keys, &server.url(ARCHIVE), &signature)),
    );
    server.route(ARCHIVE, Route::Ok(archive));
    (server, updater)
}

#[cfg(unix)]
#[test]
fn installs_a_good_update() {
    let app = InstalledApp::new();
    let archive = app_archive("0.11.0");
    let size = archive.len() as u64;
    let (_server, updater) = signed_feed(&app, archive);

    let update = updater.check("0.10.2").unwrap().expect("an update");
    assert_eq!(update.version, "0.11.0");
    assert_eq!(update.current_version, "0.10.2");
    assert_eq!(update.notes.as_deref(), Some("What changed"));
    assert_eq!(update.platform_key, app.installation().platform_keys()[0]);

    let mut last = (0, None);
    let download = updater
        .download(&update, &mut |done, total| last = (done, total))
        .unwrap();
    assert_eq!(last, (size, Some(size)));
    assert_eq!(download.version(), "0.11.0");

    assert_eq!(updater.install(download).unwrap(), Installed::Ready);
    assert_eq!(app.version(), info_plist("0.11.0"));
    assert_eq!(
        fs::read(app.bundle.join("Contents/MacOS/posto")).unwrap(),
        b"new binary"
    );
    // The staging folder and the old bundle are gone.
    assert_eq!(siblings(&app.bundle), vec!["Posto.app".to_string()]);
}

#[cfg(unix)]
#[test]
fn replaces_an_appimage() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("Posto.AppImage");
    fs::write(&target, b"\x7fELF old").unwrap();
    let installation = Installation::AppImage {
        path: target.clone(),
    };

    let key = Key::generate();
    let server = Server::start();
    let image = b"\x7fELF new".to_vec();
    let signature = key.sign(&image, "Posto_0.11.0_amd64.AppImage", "0.11.0");
    let keys = installation.platform_keys();
    assert!(keys[0].ends_with("-appimage"));
    server.route(
        "/latest.json",
        Route::Ok(feed("0.11.0", &keys, &server.url("/a"), &signature)),
    );
    server.route("/a", Route::Ok(image));
    let updater = Updater::with_feed(server.url("/latest.json"), key.public)
        .installation(installation)
        .allow_http(true);

    let update = updater.check("0.10.2").unwrap().unwrap();
    let download = updater.download(&update, &mut |_, _| {}).unwrap();
    assert_eq!(updater.install(download).unwrap(), Installed::Ready);
    assert_eq!(fs::read(&target).unwrap(), b"\x7fELF new");
    use std::os::unix::fs::PermissionsExt;
    assert_ne!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o111,
        0
    );
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn refuses_a_tampered_archive() {
    let app = InstalledApp::new();
    let archive = app_archive("0.11.0");
    let (server, updater) = signed_feed(&app, archive.clone());
    let mut tampered = archive;
    let last = tampered.len() - 1;
    tampered[last] ^= 0xff;
    server.route(ARCHIVE, Route::Ok(tampered));

    let update = updater.check("0.10.2").unwrap().unwrap();
    let result = updater.download(&update, &mut |_, _| {});
    assert!(matches!(result, Err(Error::Signature(_))), "{result:?}");
    app.assert_untouched();
}

#[test]
fn refuses_a_signature_from_another_key() {
    let app = InstalledApp::new();
    let archive = app_archive("0.11.0");
    let stranger = Key::generate();
    let signature = stranger.sign(&archive, "x", "0.11.0");
    let (server, updater, _key) = serve(&app, "0.11.0", Route::Ok(archive), &signature);

    let update = updater.check("0.10.2").unwrap().unwrap();
    let result = updater.download(&update, &mut |_, _| {});
    assert!(matches!(result, Err(Error::Signature(_))), "{result:?}");
    // The key mismatch shows before the download starts.
    assert_eq!(server.hits(ARCHIVE), 0);
    app.assert_untouched();
}

#[test]
fn refuses_a_file_signed_for_another_version() {
    let app = InstalledApp::new();
    let (server, updater, key) = serve(&app, "0.11.0", Route::Ok(Vec::new()), "");
    // A genuine, older release replayed under a newer version number.
    let old = app_archive("0.9.0");
    let signature = key.sign(&old, "Posto_0.9.0_aarch64.app.tar.gz", "0.9.0");
    let keys = app.installation().platform_keys();
    server.route(
        "/latest.json",
        Route::Ok(feed("0.11.0", &keys, &server.url(ARCHIVE), &signature)),
    );
    server.route(ARCHIVE, Route::Ok(old));

    let update = updater.check("0.10.2").unwrap().unwrap();
    let result = updater.download(&update, &mut |_, _| {});
    assert!(matches!(result, Err(Error::Signature(_))), "{result:?}");
    app.assert_untouched();
}

#[test]
fn offers_nothing_for_the_same_or_an_older_version() {
    let app = InstalledApp::new();
    let (_server, updater) = signed_feed(&app, app_archive("0.11.0"));
    assert!(updater.check("0.11.0").unwrap().is_none());
    assert!(updater.check("0.12.0").unwrap().is_none());
    assert!(updater.check("v0.10.2").unwrap().is_some());
}

#[test]
fn offers_nothing_on_no_content() {
    let app = InstalledApp::new();
    let (server, updater) = signed_feed(&app, app_archive("0.11.0"));
    server.route("/latest.json", Route::NoContent);
    assert!(updater.check("0.10.2").unwrap().is_none());
}

#[test]
fn refuses_an_interrupted_download() {
    let app = InstalledApp::new();
    let archive = app_archive("0.11.0");
    let (server, updater) = signed_feed(&app, archive.clone());
    let sent = archive.len() / 2;
    server.route(
        ARCHIVE,
        Route::Truncated {
            body: archive,
            sent,
        },
    );

    let update = updater.check("0.10.2").unwrap().unwrap();
    let result = updater.download(&update, &mut |_, _| {});
    assert!(
        matches!(result, Err(Error::Network(_) | Error::Incomplete { .. })),
        "{result:?}"
    );
    app.assert_untouched();
}

#[test]
fn reports_a_feed_without_this_platform() {
    let app = InstalledApp::new();
    let (server, updater) = signed_feed(&app, app_archive("0.11.0"));
    let other = vec!["plan9-mips".to_string()];
    server.route(
        "/latest.json",
        Route::Ok(feed("0.11.0", &other, &server.url(ARCHIVE), "sig")),
    );
    match updater.check("0.10.2") {
        Err(Error::NoPlatform(keys)) => assert_eq!(keys, app.installation().platform_keys()),
        other => panic!("expected NoPlatform, got {other:?}"),
    }
}

#[test]
fn reports_an_unreachable_or_failing_feed() {
    let app = InstalledApp::new();
    let (server, updater) = signed_feed(&app, app_archive("0.11.0"));
    let missing = Updater::with_feed(server.url("/missing.json"), "key")
        .installation(app.installation())
        .allow_http(true);
    assert!(matches!(missing.check("0.10.2"), Err(Error::Status(404))));
    drop(updater);
}

#[test]
fn refuses_plain_http_unless_allowed() {
    let app = InstalledApp::new();
    let (server, _updater) = signed_feed(&app, app_archive("0.11.0"));
    let strict =
        Updater::with_feed(server.url("/latest.json"), "key").installation(app.installation());
    assert!(matches!(strict.check("0.10.2"), Err(Error::Insecure(_))));
}

#[cfg(unix)]
#[test]
fn refuses_an_archive_that_escapes_the_app_folder() {
    let app = InstalledApp::new();
    let (_server, updater) = signed_feed(&app, support::escaping_archive());
    let update = updater.check("0.10.2").unwrap().unwrap();
    // The signature is fine: the archive itself is the problem.
    let download = updater.download(&update, &mut |_, _| {}).unwrap();
    let result = updater.install(download);
    assert!(matches!(result, Err(Error::Install(_))), "{result:?}");
    app.assert_untouched();
    let root = app.bundle.parent().unwrap().parent().unwrap();
    assert!(!root.join("escaped").exists());
}

/// Installs real release packages, when the packaging workflow (or a person)
/// points `POSTO_RELEASE_DIR` at posto-bundler's output, with
/// `POSTO_RELEASE_PUBKEY` naming the key file it was signed with. Skipped
/// otherwise.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn installs_real_release_packages() {
    let (Some(dir), Some(pubkey)) = (
        std::env::var_os("POSTO_RELEASE_DIR"),
        std::env::var_os("POSTO_RELEASE_PUBKEY"),
    ) else {
        eprintln!("skipped: POSTO_RELEASE_DIR and POSTO_RELEASE_PUBKEY are not set");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let pubkey = fs::read_to_string(pubkey).unwrap().trim().to_string();
    let feed: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("latest.json")).unwrap()).unwrap();
    let version = feed["version"].as_str().unwrap().to_string();

    let root = tempfile::tempdir().unwrap();
    let installation = if cfg!(target_os = "macos") {
        let app = root.path().join("Posto.app");
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        Installation::MacApp { bundle: app }
    } else {
        let image = root.path().join("Posto.AppImage");
        fs::write(&image, b"\x7fELF old").unwrap();
        Installation::AppImage { path: image }
    };

    // The feed as built, with downloads pointed at a local server.
    let server = Server::start();
    let mut local = feed.clone();
    for entry in local["platforms"].as_object_mut().unwrap().values_mut() {
        let file = entry["url"]
            .as_str()
            .unwrap()
            .rsplit('/')
            .next()
            .unwrap()
            .to_string();
        server.route(
            &format!("/{file}"),
            Route::Ok(fs::read(dir.join(&file)).unwrap()),
        );
        entry["url"] = server.url(&format!("/{file}")).into();
    }
    server.route(
        "/latest.json",
        Route::Ok(serde_json::to_vec(&local).unwrap()),
    );
    let updater = Updater::with_feed(server.url("/latest.json"), pubkey)
        .installation(installation.clone())
        .allow_http(true);

    let update = updater.check("0.0.0").unwrap().expect("an update");
    assert_eq!(update.version, version);
    let download = updater.download(&update, &mut |_, _| {}).unwrap();
    assert_eq!(updater.install(download).unwrap(), Installed::Ready);

    match installation {
        Installation::MacApp { bundle } => {
            let status = std::process::Command::new("codesign")
                .args(["--verify", "--deep", "--strict"])
                .arg(&bundle)
                .status()
                .unwrap();
            assert!(
                status.success(),
                "the installed bundle fails codesign --verify"
            );
            assert!(bundle.join("Contents/MacOS/posto").is_file());
        }
        Installation::AppImage { path } => {
            assert_ne!(fs::read(path).unwrap(), b"\x7fELF old");
        }
        _ => unreachable!(),
    }
}
