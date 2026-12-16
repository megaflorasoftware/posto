//! Actions, menus, shortcuts and windows.

use crate::workspace::{Open, Workspace};
use crate::{rich_text, theme};
use gpui_kit::{prelude::*, *};

actions!(
    posto,
    [
        About,
        OpenSettings,
        Hide,
        HideOthers,
        ShowAll,
        Quit,
        NewWindow,
        OpenRepository,
        OpenRecent,
        OpenSiblingProject,
        OpenFile,
        CloseWindow,
        ToggleSidebar,
        ToggleFullscreenEditor,
        Find,
        FindNext,
        FindPrevious,
        Minimize,
        Zoom,
    ]
);

/// A shortcut on the platform's main modifier: Command on a Mac, Control elsewhere.
macro_rules! shortcut {
    ($keys:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $keys)
        } else {
            concat!("ctrl-", $keys)
        }
    };
}

pub(crate) use shortcut;

/// Which menu items apply to the focused window's state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MenuState {
    pub has_site: bool,
    pub has_recent: bool,
    pub has_sibling_projects: bool,
}

pub fn init(cx: &mut App) {
    theme::init(cx);
    rich_text::init(cx);

    cx.bind_keys([
        KeyBinding::new(shortcut!(","), OpenSettings, None),
        KeyBinding::new(shortcut!("q"), Quit, None),
        KeyBinding::new(shortcut!("shift-n"), NewWindow, None),
        KeyBinding::new(shortcut!("o"), OpenFile, None),
        KeyBinding::new(shortcut!("shift-o"), OpenRecent, None),
        KeyBinding::new(shortcut!("w"), CloseWindow, None),
        KeyBinding::new(shortcut!("\\"), ToggleSidebar, None),
        KeyBinding::new(shortcut!("shift-f"), ToggleFullscreenEditor, None),
        // Text fields would take it for replacing.
        KeyBinding::new(shortcut!("shift-f"), ToggleFullscreenEditor, Some("Input")),
        KeyBinding::new(shortcut!("f"), Find, None),
        KeyBinding::new(shortcut!("g"), FindNext, None),
        KeyBinding::new(shortcut!("shift-g"), FindPrevious, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-h", Hide, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-alt-h", HideOthers, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-m", Minimize, None),
        // The driver can't open the app menu, where these are.
        #[cfg(feature = "driver")]
        KeyBinding::new(shortcut!("alt-i"), About, None),
        #[cfg(feature = "driver")]
        KeyBinding::new(shortcut!("alt-p"), OpenSiblingProject, None),
    ]);

    cx.on_action(|_: &About, cx| crate::about::show(cx));
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    // Deferred, because the window the shortcut came from is busy until then.
    cx.on_action(|_: &NewWindow, cx| cx.defer(|cx| open_window(Open::Nothing, cx)));

    // A Mac app stays open without windows; elsewhere the last one closing quits.
    if cfg!(not(target_os = "macos")) {
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
    }

    set_menus(MenuState::default(), cx);
}

/// The Dock icon was clicked, which brings back a window when none is open.
pub fn reopen(cx: &mut App) {
    if cx.windows().is_empty() {
        open_window(Open::LastSite, cx);
    }
}

/// A little down and right of the window in front, or in the middle.
fn new_window_bounds(cx: &mut App) -> Bounds<Pixels> {
    let front = cx.active_window().and_then(|window| {
        window
            .update(cx, |_, window, _| window.window_bounds())
            .ok()
    });
    match front {
        Some(WindowBounds::Windowed(bounds)) => bounds + point(px(24.), px(24.)),
        _ => Bounds::centered(None, size(px(1440.), px(900.)), cx),
    }
}

pub fn open_window(open: Open, cx: &mut App) {
    let bounds = new_window_bounds(cx);
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Posto".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.), px(15.))),
        }),
        app_owns_titlebar_drag: true,
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(720.), px(480.))),
        // Linux desktop files and icons are named after the package.
        app_id: Some(
            if cfg!(target_os = "linux") {
                "posto"
            } else {
                "net.megaflora.posto"
            }
            .into(),
        ),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        theme::follow_system(window, cx);
        cx.new(|cx| {
            let mut workspace = Workspace::new(window, cx);
            workspace.open(open, window, cx);
            workspace
        })
    })
    .detach_and_log_err(cx);
}

pub fn set_menus(state: MenuState, cx: &mut App) {
    let mut menus = Vec::new();
    if cfg!(target_os = "macos") {
        menus.push(Menu::new("Posto").items([
            MenuItem::action("About Posto", About),
            MenuItem::separator(),
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Hide Posto", Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action("Quit Posto", Quit),
        ]));
    }

    let mut file = vec![
        MenuItem::action("New Window", NewWindow),
        MenuItem::separator(),
        MenuItem::action("Open Repository…", OpenRepository),
        MenuItem::action("Open Recent…", OpenRecent).disabled(!state.has_recent),
        MenuItem::action("Open Sibling Project…", OpenSiblingProject)
            .disabled(!state.has_sibling_projects),
        MenuItem::separator(),
        MenuItem::action("Open File…", OpenFile).disabled(!state.has_site),
        MenuItem::separator(),
    ];
    if cfg!(not(target_os = "macos")) {
        file.extend([
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::separator(),
        ]);
    }
    file.push(MenuItem::action("Close Window", CloseWindow));
    if cfg!(not(target_os = "macos")) {
        file.push(MenuItem::action("Quit", Quit));
    }
    menus.push(Menu::new("File").items(file));

    menus.push(Menu::new("Edit").items([
        MenuItem::os_action("Undo", gpui_kit::base::input::Undo, OsAction::Undo),
        MenuItem::os_action("Redo", gpui_kit::base::input::Redo, OsAction::Redo),
        MenuItem::separator(),
        MenuItem::os_action("Cut", gpui_kit::base::input::Cut, OsAction::Cut),
        MenuItem::os_action("Copy", gpui_kit::base::input::Copy, OsAction::Copy),
        MenuItem::os_action("Paste", gpui_kit::base::input::Paste, OsAction::Paste),
        MenuItem::os_action(
            "Select All",
            gpui_kit::base::input::SelectAll,
            OsAction::SelectAll,
        ),
        MenuItem::separator(),
        MenuItem::action("Find…", Find).disabled(!state.has_site),
        MenuItem::action("Find Next", FindNext).disabled(!state.has_site),
        MenuItem::action("Find Previous", FindPrevious).disabled(!state.has_site),
    ]));
    menus.push(
        Menu::new("View").items([
            MenuItem::action("Toggle Sidebar", ToggleSidebar).disabled(!state.has_site),
            MenuItem::action("Toggle Fullscreen Editor", ToggleFullscreenEditor)
                .disabled(!state.has_site),
        ]),
    );
    if cfg!(target_os = "macos") {
        menus.push(Menu::new("Window").items([
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", Zoom),
        ]));
    } else {
        // Where Tauri's default menu kept About off the Mac.
        menus.push(Menu::new("Help").items([MenuItem::action("About Posto", About)]));
    }
    cx.set_menus(menus);
}
