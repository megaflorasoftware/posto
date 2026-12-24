# Releasing the desktop app

The desktop app (`crates/posto`) ships for macOS (Apple silicon and Intel),
Windows x64 and Linux x64. Installed copies update themselves from one feed:

```
https://github.com/megaflorasoftware/posto/releases/latest/download/latest.json
```

The Tauri builds (0.10.2 and older) poll the same feed with
tauri-plugin-updater 2.10.1, so the first GPUI release reaches them as an
ordinary update. Everything below exists to keep that working.

## Cutting a release

```sh
scripts/release.sh 0.11.0
```

From a clean `main`, the script sets the version in:

- `Cargo.toml` (`[workspace.package]`, which every desktop crate inherits), and
  refreshes `Cargo.lock` and `packaging/bundler/Cargo.lock`;
- `package.json`, `apps/ios/package.json` and `packages/*/package.json`;
- `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` and its lockfile
  (Android still builds from src-tauri);
- `apps/ios/project.yml` and `apps/ios/native/Cargo.toml` and its lockfile.

It then commits, tags `v0.11.0` and pushes both. The tag starts
`.github/workflows/release.yml`:

1. **verify-release** checks the tag is on `main`, has the form `v1.2.3`, and
   matches every version above, including the `posto` entry in `Cargo.lock`.
2. **build** (four runners, `production-signing` environment, read-only
   token) builds `posto` and `posto-bundler` with `--locked`, checks the
   Linux package dependencies, imports the Apple certificate into a
   throwaway keychain, bundles, signs and notarizes, verifies the macOS app
   with `codesign`, `spctl` and `stapler`, deletes the signing material, and
   uploads the packages as workflow artifacts.
3. **publish** (the only job that can write) builds `latest.json` from the
   four builds, adds the version-less download names, and publishes.

Publishing is all or nothing. The release is created as a draft with every
file attached, `latest.json` included, and only then made the latest
release. Until that moment `releases/latest/download/latest.json` still
serves the previous release, so no client ever reads a feed that names a
missing file. If the job fails, a draft may be left behind; rerunning the
workflow replaces it. A published release is never overwritten.

`posto-bundler manifest --complete` refuses to write the feed unless it has
all eleven keys the 0.10.2 feed had and every file verifies against the
public key installs trust (`posto_updater::PUBKEY`) for exactly this version.

## Secrets

All in the `production-signing` environment, with the same names the Tauri
workflow used:

| Secret                                                            | Used for                                 |
| ----------------------------------------------------------------- | ---------------------------------------- |
| `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`                 | Developer ID certificate (.p12, base64)  |
| `APPLE_SIGNING_IDENTITY`                                          | `codesign` identity                      |
| `APPLE_API_KEY`, `APPLE_API_KEY_BASE64`, `APPLE_API_ISSUER`       | notarization (App Store Connect API key) |
| `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | the minisign key updates are signed with |

The minisign key must stay the one whose public half is in
`crates/posto-updater/src/lib.rs` (it was `plugins.updater.pubkey` in
`src-tauri/tauri.conf.json`). Every installed copy, Tauri or GPUI, refuses
updates signed by anything else. Rotating it needs a release signed with the
old key that ships the new public key first.

## What gets published

| File                                         | Feed keys                               |
| -------------------------------------------- | --------------------------------------- |
| `Posto_<v>_aarch64.app.tar.gz`               | `darwin-aarch64-app`, `darwin-aarch64`  |
| `Posto_<v>_x64.app.tar.gz`                   | `darwin-x86_64-app`, `darwin-x86_64`    |
| `Posto_<v>_aarch64.dmg`, `Posto_<v>_x64.dmg` | (download page only)                    |
| `Posto_<v>_x64-setup.exe` (NSIS)             | `windows-x86_64-nsis`, `windows-x86_64` |
| `Posto_<v>_x64_en-US.msi`                    | `windows-x86_64-msi`                    |
| `Posto_<v>_amd64.AppImage`                   | `linux-x86_64-appimage`, `linux-x86_64` |
| `Posto_<v>_amd64.deb`                        | `linux-x86_64-deb`                      |
| `Posto-<v>-1.x86_64.rpm`                     | `linux-x86_64-rpm`                      |

Each updater package has a `.sig` next to it. The docs site links to the
version-less copies (`Posto_aarch64.dmg`, `Posto_x64.dmg`,
`Posto_x64-setup.exe`, `Posto_x64_en-US.msi`, `Posto_amd64.deb`,
`Posto_amd64.AppImage`, `Posto-1.x86_64.rpm`); the publish job fails if one
is missing. In 0.10.2 the plain `windows-x86_64` key pointed at the MSI.
Nothing reads it (both installers' builds read their own key first), and it
now points at the setup program, the download most people use.

## How the packages are made

`packaging/bundler` (`posto-bundler`) calls tauri-bundler 2.10.6 as a
library: the bundler tauri-cli 2.12.6 used for 0.10.x. It was chosen over
cargo-packager and hand-written scripts because an in-place upgrade depends
on details only the same templates reproduce:

- **NSIS**: per-user install in `%LOCALAPPDATA%\Posto`, the uninstall key
  `HKCU\...\Uninstall\Posto`, `HKCU\Software\megaflora\Posto`, and the
  `/P /R /UPDATE /ARGS` flags the old updater passes (passive mode, close the
  app, skip the reinstall page, restart afterwards). cargo-packager's
  template is an older fork without `/UPDATE` handling.
- **MSI**: the upgrade code is derived from the product name
  (`Posto.exe.app.x64`); cargo-packager derives it from the binary name, so
  its MSI would install a second copy. `AUTOLAUNCHAPP` restarts Posto after
  an update.
- **deb and rpm**: package name `posto`, binary `/usr/bin/posto`, so
  `dpkg -i` and `rpm -U` upgrade rather than conflict.
- **macOS**: `Posto.app/` at the root of the `.app.tar.gz`, executable
  `Contents/MacOS/posto` (the old app relaunches by that name), signing and
  notarization from the `APPLE_*` variables.
- **Signatures**: minisign 0.10.0 with tauri-cli's trusted comment
  (`timestamp`, `file`, `version`), base64 encoded.

The values that identify the app (identifier, product name, binary name) are
constants in `packaging/bundler/src/config.rs`, marked frozen. Changing one
makes the next installer treat Posto as a different program.

Platform details:

- **macOS**: `LSMinimumSystemVersion` 10.15.7 (GPUI's floor; the Tauri app
  said 10.13). Hardened runtime with no entitlements
  (`packaging/macos/entitlements.plist` says why); extra Info.plist keys in
  `packaging/macos/Info.plist`. The Tauri app registered no document types or
  URL schemes. Intel Macs older than that will download the update and
  then find it won't open; the old updater has no way to skip them.
- **Windows**: `crates/posto/build.rs` embeds the icon (resource 1, which
  GPUI loads for its windows) and version details, and links the VC++
  runtime statically, as tauri-build did. GPUI embeds the manifest. WebView2
  is installed by the installers if missing (tauri-bundler's default
  bootstrapper), as before.
- **Linux**: built on Ubuntu 22.04 for its older glibc.
  `packaging/linux/install-build-deps.sh` installs what the build needs.
  The deb and rpm dependency lists are in `config.rs`;
  `packaging/linux/check-deps.sh` fails the build if the binary links a
  library those packages don't bring in. The AppImage bundles WebKitGTK as
  the Tauri one did. GPUI's Vulkan loader is opened at run time, so
  `libvulkan1` is only recommended.

The Linux desktop file says `StartupWMClass=posto`; the app's windows need
that app id for docks to group them with the launcher.

## The updater

`crates/posto-updater` reads the feed, downloads, verifies and installs. It
has no UI and every call blocks; the app runs it on a background thread:

```rust
// Once per launch, after the first window is up. Errors stay in the log.
let update = posto_updater::check(env!("CARGO_PKG_VERSION"))?; // Option<Update>
// If the user agrees ("Posto 0.11.0 is available (you have 0.10.2)."):
let download = posto_updater::download(&update, |done, total| { /* progress */ })?;
match posto_updater::install(download)? {
    // Ask "Restart now?"; on yes, relaunch() and quit.
    Installed::Ready => posto_updater::relaunch()?,
    // Windows: the installer is running and restarts Posto; quit now.
    Installed::HandedOff => { /* cx.quit() */ }
}
```

This is what the Tauri app did (its `updater.ts`, in 0.10.2):
check once per launch, skip development builds (`check` returns
`Error::NotInstalled` when not run from an installed package), stay silent
on check failures, show a dialog when an accepted update fails.

On macOS it finds the `.app` around the executable. On Windows and Linux
tauri-bundler writes the package type into the binary (`PACKAGE_MARKER` in
`installation.rs`), as it did for the Tauri app; posto-bundler refuses a
binary without the marker. It downloads
`{os}-{arch}-{installer}`, falling back to `{os}-{arch}`.

A download is only usable after its signature checks out: `install` takes
the `Download` that `download` returns after verifying, so nothing can
install an unverified file. The signature's key must match before the
download starts, and the version in its trusted comment must match the
feed's, so an older signed release can't be replayed as a newer one. Feeds
and downloads must be HTTPS.

Installing:

- **macOS** unpacks next to the app and swaps it in with two renames,
  restoring the old one if the second fails. If the folder isn't writable it
  asks for an administrator password, as the old updater did.
- **Windows** runs the setup program or `msiexec` with the old updater's
  arguments, through the shell so UAC can prompt.
- **AppImage** writes the new image beside the old one and renames it over.
- **deb, rpm** run `pkexec dpkg -i` or `pkexec rpm -U`. The Tauri updater
  fell back to a password box piped into `sudo`; this one doesn't handle
  passwords and reports the error instead. The `.deb` needs a few X11
  libraries the Tauri one didn't (`libxkbcommon-x11-0` is the one a small
  desktop may lack). `dpkg -i` doesn't fetch them, so on such a system the
  first update leaves Posto unable to start until `sudo apt --fix-broken
install` is run.

## Checking packages without releasing

`.github/workflows/packaging.yml` runs on pushes to `gpui-rewrite` and on
demand. It needs no secrets: the macOS app is ad-hoc signed and the updater
packages are signed with a key made for the run. It builds every package,
runs posto-updater's tests, installs the packages with posto-updater, and
feeds them to tauri-plugin-updater 2.10.1 (`packaging/compat`, built from the
0.10.2 lockfile), which checks, downloads, verifies and, on macOS and for the
AppImage, installs them exactly as an installed Tauri build would. The
packages are kept as workflow artifacts for five days.

Locally, on a Mac:

```sh
export MACOSX_DEPLOYMENT_TARGET=10.15.7
cargo build --release -p posto --target aarch64-apple-darwin
cargo build --release --manifest-path packaging/bundler/Cargo.toml
target/release/posto-bundler keygen /tmp/posto-key
# CI=true keeps the disk image step from scripting Finder; --formats app
# skips the disk image entirely.
APPLE_SIGNING_IDENTITY=- TAURI_SIGNING_PRIVATE_KEY=/tmp/posto-key CI=true \
  target/release/posto-bundler bundle --target aarch64-apple-darwin --out dist --formats app
target/release/posto-bundler manifest --dir dist --version 0.10.2 \
  --base-url https://example.invalid --pubkey /tmp/posto-key.pub --out dist/latest.json
cargo run --manifest-path packaging/compat/Cargo.toml -- dist /tmp/posto-key.pub
```
