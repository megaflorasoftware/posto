//! "About Posto": the app's name and version, as the Tauri app's About item
//! showed them (its default menu passed the package name and version).

use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, Window};

pub const NAME: &str = "Posto";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Shows the system's About panel on a Mac, and a dialog in the focused
/// window elsewhere.
pub fn show(cx: &mut App) {
    #[cfg(target_os = "macos")]
    if !use_dialog() {
        mac::show_panel();
        return;
    }
    let Some(window) = cx
        .active_window()
        .or_else(|| cx.windows().into_iter().next())
    else {
        return;
    };
    // Menu actions arrive while their window is busy dispatching them.
    cx.defer(move |cx| {
        window
            .update(cx, |_, window, cx| show_dialog(window, cx))
            .ok();
    });
}

/// The driver can neither see nor close a panel GPUI doesn't draw, so while
/// it runs the Mac gets the dialog too.
#[cfg(target_os = "macos")]
fn use_dialog() -> bool {
    cfg!(feature = "driver") && std::env::var_os("GPUI_KIT_DRIVER").is_some()
}

fn show_dialog(window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, |dialog, _, _| {
        dialog
            .title(format!("About {NAME}"))
            .description(format!("{NAME}\nVersion {VERSION}"))
            .button_props(DialogButtonProps::default().ok_text("OK"))
    });
}

#[cfg(target_os = "macos")]
mod mac {
    use super::{NAME, VERSION};
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{
        NSAboutPanelOptionApplicationName, NSAboutPanelOptionApplicationVersion, NSApplication,
    };
    use objc2_foundation::{NSDictionary, NSString};

    pub fn show_panel() {
        // Menu actions run on the main thread, which AppKit requires here.
        let Some(main_thread) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(main_thread);
        // SAFETY: the keys are AppKit's own constants, and the dictionary
        // holds the strings AppKit documents for them.
        unsafe {
            let keys = [
                NSAboutPanelOptionApplicationName,
                NSAboutPanelOptionApplicationVersion,
            ];
            let values: [Retained<AnyObject>; 2] = [
                Retained::into_super(Retained::into_super(NSString::from_str(NAME))),
                Retained::into_super(Retained::into_super(NSString::from_str(VERSION))),
            ];
            let options = NSDictionary::from_retained_objects(&keys, &values);
            app.orderFrontStandardAboutPanelWithOptions(&options);
        }
    }
}
