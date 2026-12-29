//! Posto's platform work, without any UI: files, git, GitHub, media storage,
//! settings and secrets, and on desktop the dev server, preview proxy, file
//! watching and tool setup. The desktop app calls it directly; the Android
//! wrapper (`src-tauri`) and the iOS bridge (`apps/ios/native`) expose it to
//! the TypeScript app under the command names in `packages/ipc`.
//!
//! # Overview
//!
//! - **[`Backend`]** is the process-wide context: the app's [`AppDirs`] and
//!   the GitHub sign-in in progress. Make one at startup
//!   ([`Backend::desktop`] finds the previous desktop app's folders) and
//!   clone it into each window. Functions that need app folders take
//!   `&Backend` first.
//! - **Blocking by default.** File system, git, credential store and child
//!   process work blocks; call it off the UI thread (GPUI's
//!   `background_spawn`). Only HTTP work is `async`: run it with
//!   [`block_on`] from a background thread, or `.await` it inside tokio.
//!   The crate has its own process-wide tokio [`runtime`].
//! - **Per-window state is a value the window owns** (desktop):
//!   `devserver::DevServerSession` and `watch::WatchSession`. Everything
//!   else (settings, secrets, the GitHub session, caches) is process-wide.
//! - **Owned data in and out.** Arguments are owned `String`s and serde
//!   structs, named as in the TypeScript (`root`, `media_root`, ...).
//!   Results are serde structs whose JSON is what the mobile apps read.
//!   Errors are user-readable `String`s.
//! - **Events are callbacks.** An operation that reports progress takes a
//!   callback: [`auth::sign_in`] (device code), [`media::media_publish`]
//!   (publish stages), `repos::clone_repo` (clone progress) and
//!   `watch::WatchSession::watch_root` (changed paths). The payload types
//!   implement [`WireEvent`] with the event name the mobile apps expect.
//!   Git operations that rewrite the work tree ([`git::pull_upstream`],
//!   [`git::checkout_branch`]) report nothing; the caller knows to refresh.
//!
//! # Modules
//!
//! - [`fs`]: the sidebar ([`fs::list_files`], returning posto-core's
//!   `FileGroup`/`FileEntry`, re-exported from `fs`), text files, media
//!   folders and image-library pairs, imports, thumbnails. [`NativeIo`] is
//!   posto-core's `ProjectIo` on the real file system.
//! - [`git`]: changed files, revert, fetch/pull, publish, branches. Desktop
//!   authenticates with the user's git setup; `mobile` with the GitHub
//!   session.
//! - [`auth`]: GitHub device-flow sign-in, the stored session, workflow
//!   runs and Pages URLs.
//! - [`media`]: CDN credentials, listings, image inspection, and the media
//!   publish transaction. `media::provider::MediaSource` and
//!   `media::publish::PublishSource` convert from posto-core's `CdnSource`.
//! - [`settings`]: last and recent sites, work directories, developer mode,
//!   the chosen themes. Shared by every window; writes are serialized.
//! - [`themes`]: themes from the web, and those that were installed.
//! - [`workspace`]: project markers for detection.
//! - [`secrets`]: the platform credential store.
//! - `desktop` feature: `devserver::DevServerSession` (one per window: the
//!   dev server, its log and the preview proxy; dropping it kills the
//!   server's process tree; `devserver::kill_stale_servers` at startup and
//!   `devserver::kill_all_servers` at quit), `pages::list_pages` (what a
//!   framework says its pages are), `watch::WatchSession` (one per
//!   window), `format` (formatting what's saved with the site's formatter),
//!   `env` (Node and package-manager checks and installs, and
//!   `env::fix_path_env` to call first thing at startup).
//! - `mobile` feature: `repos`, repositories cloned into app data.
//!
//! # Example
//!
//! ```ignore
//! // Once, at startup (desktop):
//! posto_backend::env::fix_path_env().ok();
//! let backend = posto_backend::Backend::desktop();
//! posto_backend::devserver::kill_stale_servers(&backend);
//!
//! // Per window, on a background thread:
//! let preview = posto_backend::devserver::DevServerSession::new(&backend);
//! let proxy_port = preview.start_dev_server(root.clone())?;
//! let groups = posto_backend::fs::list_files(root.clone())?;
//! let user = posto_backend::block_on(posto_backend::auth::sign_in(&backend, |code| {
//!     show_device_code(code.user_code, code.verification_uri);
//! }))?;
//! ```

mod app_dirs;
pub mod auth;
mod backend;
pub mod events;
pub mod front_matter;
pub mod fs;
pub mod git;
pub mod heif;
pub mod media;
mod merge;
mod native_io;
pub mod paths;
pub mod runtime;
pub mod save;
pub mod secrets;
pub mod settings;
pub mod trust;
pub mod workspace;

#[cfg(feature = "desktop")]
mod dev_toolbars;
#[cfg(feature = "desktop")]
pub mod devserver;
#[cfg(feature = "desktop")]
pub mod env;
#[cfg(feature = "format")]
pub mod format;
#[cfg(feature = "desktop")]
pub mod pages;
#[cfg(feature = "desktop")]
mod proxy;
#[cfg(feature = "desktop")]
mod static_files;
pub mod themes;
#[cfg(feature = "desktop")]
pub mod watch;

#[cfg(feature = "mobile")]
pub mod repos;

pub use app_dirs::{AppDirs, APP_IDENTIFIER};
pub use backend::Backend;
pub use events::{FsChanged, WireEvent};
pub use native_io::NativeIo;
pub use runtime::block_on;
