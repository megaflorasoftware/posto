//! The update check: once per launch, in the background, for the whole app.
//! Ported from the Tauri app's `updater.ts`, with its wording. The Tauri
//! app asked with native dialogs; these are the app's own, like its other
//! confirmations, and the download shows its progress.
//!
//! Every failure before the user agrees stays in the log: the feed being
//! unreachable (offline, deleted release) is normal. Once they agree,
//! failures get a dialog.

use crate::about::{NAME, VERSION};
use crate::theme::{ActiveColors as _, Token};
use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{v_flex, WindowExt as _};
use gpui_kit::{prelude::*, *};
use posto_updater::{Installed, Update, Updater};

/// Where updates come from, and how the app restarts into one.
#[derive(Clone)]
struct Feed {
    updater: Updater,
    /// A feed for trying the updater, whose "restart" only quits: a second
    /// copy of a development build has nothing new to run.
    trial: bool,
}

/// Starts the one check of this launch.
pub fn init(cx: &mut App) {
    let Some(feed) = feed() else { return };
    cx.spawn(async move |cx| {
        if let Err(error) = check(feed, cx).await {
            log::warn!("update check failed: {error}");
        }
    })
    .detach();
}

/// Development builds never check, since they would offer to "update" to
/// the latest release. They can try a local feed instead (see
/// [`trial_feed`]).
fn feed() -> Option<Feed> {
    #[cfg(any(debug_assertions, feature = "driver"))]
    if let Some(feed) = trial_feed() {
        return Some(feed);
    }
    should_check(cfg!(debug_assertions)).then(|| Feed {
        updater: Updater::new(),
        trial: false,
    })
}

fn should_check(development: bool) -> bool {
    !development
}

/// A feed set by `POSTO_UPDATE_FEED` (its URL, `http://` allowed) and
/// `POSTO_UPDATE_PUBKEY` (the key its files are signed with, base64 as in
/// `tauri.conf.json`), updating the copy of Posto at `POSTO_UPDATE_TARGET`:
/// a `Posto.app` on a Mac, an AppImage on Linux. See posto-updater's tests
/// for how to serve one.
#[cfg(any(debug_assertions, feature = "driver"))]
fn trial_feed() -> Option<Feed> {
    let endpoint = std::env::var("POSTO_UPDATE_FEED").ok()?;
    let pubkey = std::env::var("POSTO_UPDATE_PUBKEY").ok()?;
    let target = std::path::PathBuf::from(std::env::var_os("POSTO_UPDATE_TARGET")?);
    #[cfg(target_os = "macos")]
    let installation = posto_updater::Installation::MacApp { bundle: target };
    #[cfg(target_os = "linux")]
    let installation = posto_updater::Installation::AppImage { path: target };
    // A Windows "installation" would run whatever the feed serves as a setup
    // program, so there is no trial there.
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    return {
        let _ = (endpoint, pubkey, target);
        None
    };
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    Some(Feed {
        updater: Updater::with_feed(endpoint, pubkey)
            .installation(installation)
            .allow_http(true),
        trial: true,
    })
}

async fn check(feed: Feed, cx: &mut AsyncApp) -> Result<(), String> {
    let checked = cx.background_spawn({
        let updater = feed.updater.clone();
        async move { updater.check(VERSION) }
    });
    let Some(update) = checked.await.map_err(|error| error.to_string())? else {
        return Ok(());
    };
    let install = ask(
        "Update available",
        &available_message(&update.version, &update.current_version),
        "Install",
        Some("Later"),
        cx,
    )
    .await;
    if install != Some(true) {
        return Ok(());
    }

    let installed = download_and_install(&feed, &update, cx).await;
    let installed = match installed {
        Ok(installed) => installed,
        Err(error) => {
            ask("Update failed", &failed_message(&error), "OK", None, cx).await;
            return Ok(());
        }
    };
    match installed {
        // The installer closes Posto and starts the new version.
        Installed::HandedOff => cx.update(|cx| cx.quit()),
        Installed::Ready => {
            let restart = ask("Update ready", READY_MESSAGE, "Restart", Some("Later"), cx).await;
            if restart == Some(true) {
                cx.update(|cx| restart_into_update(feed.trial, cx));
            }
        }
    }
    Ok(())
}

/// Downloads with its progress shown in the window, then installs.
async fn download_and_install(
    feed: &Feed,
    update: &Update,
    cx: &mut AsyncApp,
) -> Result<Installed, String> {
    let progress = cx.new(|_| DownloadProgress {
        version: update.version.clone(),
        received: 0,
        total: None,
    });
    let window = prompt_window(cx);
    if let Some(window) = window {
        let view = progress.clone();
        window
            .update(cx, |_, window, cx| {
                let note = Notification::new()
                    .id::<DownloadProgress>()
                    .title("Downloading update")
                    .autohide(false)
                    .content(move |_, _, _| view.clone().into_any_element());
                window.push_notification(note, cx);
                // Nothing else redraws the window while the download starts.
                window.refresh();
            })
            .ok();
    }

    let (sender, received) = async_channel::unbounded();
    let work = cx.background_spawn({
        let (updater, update) = (feed.updater.clone(), update.clone());
        async move {
            let mut report = |done: u64, total: Option<u64>| {
                sender.try_send((done, total)).ok();
            };
            let download = updater.download(&update, &mut report)?;
            // Ends the progress, which closes before the install.
            drop(sender);
            updater.install(download)
        }
    });
    let follow = cx.spawn({
        let progress = progress.downgrade();
        async move |cx| {
            while let Ok((received_now, total)) = received.recv().await {
                let shown = progress.update(cx, |progress, cx| {
                    progress.received = received_now;
                    progress.total = total;
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
        }
    });
    let installed = work.await.map_err(|error| error.to_string());
    follow.await;
    if let Some(window) = window {
        window
            .update(cx, |_, window, cx| {
                window.remove_notification::<DownloadProgress>(cx);
                window.refresh();
            })
            .ok();
    }
    installed
}

/// Saves every open file, starts the new version and quits.
fn restart_into_update(trial: bool, cx: &mut App) {
    crate::workspace::quit_with(cx, move |cx| {
        // Each window's file session saves in its own quit handler. This one
        // starts the new copy from its future, which runs after all of them.
        cx.on_app_quit(move |_| async move {
            if trial {
                log::info!("the trial update is installed; quitting instead of relaunching");
                return;
            }
            if let Err(error) = posto_updater::relaunch() {
                log::warn!("could not restart Posto: {error}");
            }
        })
        .detach();
        cx.quit();
    });
}

/// The window to ask in: the one in front, or any.
fn prompt_window(cx: &mut AsyncApp) -> Option<AnyWindowHandle> {
    cx.update(|cx| {
        cx.active_window()
            .or_else(|| cx.windows().into_iter().next())
    })
}

/// Asks in a dialog. `None` when there was no window to ask in.
async fn ask(
    title: &'static str,
    message: &str,
    ok: &'static str,
    cancel: Option<&'static str>,
    cx: &mut AsyncApp,
) -> Option<bool> {
    let window = prompt_window(cx)?;
    let (sender, answer) = async_channel::bounded(1);
    let message = SharedString::from(message.to_string());
    window
        .update(cx, |_, window, cx| {
            window.open_alert_dialog(cx, move |dialog, _, _| {
                let (yes, no, closed) = (sender.clone(), sender.clone(), sender.clone());
                let buttons = DialogButtonProps::default().ok_text(ok);
                let buttons = match cancel {
                    Some(cancel) => buttons.show_cancel(true).cancel_text(cancel),
                    None => buttons,
                };
                dialog
                    .title(title)
                    .description(message.clone())
                    .button_props(buttons)
                    .on_ok(move |_, _, _| {
                        yes.try_send(true).ok();
                        true
                    })
                    .on_cancel(move |_, _, _| {
                        no.try_send(false).ok();
                        true
                    })
                    .on_close(move |_, _, _| {
                        closed.try_send(false).ok();
                    })
            });
        })
        .ok()?;
    // A window that closes with the dialog open answers "Later".
    Some(answer.recv().await.unwrap_or(false))
}

fn available_message(version: &str, current_version: &str) -> String {
    format!("{NAME} {version} is available (you have {current_version}).\n\nDownload and install it now?")
}

const READY_MESSAGE: &str =
    "The update is installed and will be used the next time Posto starts.\n\nRestart now?";

fn failed_message(error: &str) -> String {
    format!("The update could not be installed: {error}")
}

/// The download, as the notification shows it.
struct DownloadProgress {
    version: String,
    received: u64,
    total: Option<u64>,
}

impl Render for DownloadProgress {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let percent = percent(self.received, self.total);
        v_flex()
            .gap_2()
            .w_full()
            .child(div().text_sm().child(format!("{NAME} {}", self.version)))
            .child(
                Progress::new("update-progress")
                    .accessibility_label("Download progress")
                    .loading(percent.is_none())
                    .value(percent.unwrap_or_default()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.color(Token::TextMuted))
                    .child(progress_label(self.received, self.total)),
            )
    }
}

/// How much is done, when the server said how much there is.
fn percent(received: u64, total: Option<u64>) -> Option<f32> {
    let total = total.filter(|total| *total > 0)?;
    Some((received as f64 / total as f64 * 100.).min(100.) as f32)
}

fn progress_label(received: u64, total: Option<u64>) -> String {
    match total.filter(|total| *total > 0) {
        Some(total) => format!("{} of {}", megabytes(received), megabytes(total)),
        None => megabytes(received),
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.)
}

#[cfg(test)]
mod tests {
    use super::{
        available_message, failed_message, percent, progress_label, should_check, READY_MESSAGE,
    };

    #[test]
    fn development_builds_never_check() {
        assert!(!should_check(true));
        assert!(should_check(false));
    }

    #[test]
    fn keeps_the_old_wording() {
        assert_eq!(
            available_message("0.11.0", "0.10.2"),
            "Posto 0.11.0 is available (you have 0.10.2).\n\nDownload and install it now?"
        );
        assert_eq!(
            READY_MESSAGE,
            "The update is installed and will be used the next time Posto starts.\n\nRestart now?"
        );
        assert_eq!(
            failed_message("the download stopped"),
            "The update could not be installed: the download stopped"
        );
    }

    #[test]
    fn reports_progress_when_the_size_is_known() {
        assert_eq!(percent(0, Some(200)), Some(0.));
        assert_eq!(percent(50, Some(200)), Some(25.));
        assert_eq!(percent(300, Some(200)), Some(100.));
        assert_eq!(percent(50, None), None);
        assert_eq!(percent(50, Some(0)), None);
        assert_eq!(
            progress_label(4_200_000, Some(12_000_000)),
            "4.2 MB of 12.0 MB"
        );
        assert_eq!(progress_label(4_200_000, None), "4.2 MB");
    }
}
