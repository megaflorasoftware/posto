//! Actions, menus, shortcuts and windows.

use crate::workspace::{Open, Workspace};
use crate::{rich_text, theme};
use gpui_kit::component::menu::AppMenuBar;
use gpui_kit::component::GlobalState;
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
        ShowEditor,
        ShowCombined,
        ShowPreview,
        ExpandPane,
        ToggleFullScreen,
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
    crate::ui::dialog::init(cx);
    crate::form::init(cx);

    cx.bind_keys([
        KeyBinding::new(shortcut!(","), OpenSettings, None),
        KeyBinding::new(shortcut!("q"), Quit, None),
        KeyBinding::new(shortcut!("shift-n"), NewWindow, None),
        KeyBinding::new(shortcut!("o"), OpenFile, None),
        KeyBinding::new(shortcut!("shift-o"), OpenRecent, None),
        KeyBinding::new(shortcut!("w"), CloseWindow, None),
        KeyBinding::new(shortcut!("\\"), ToggleSidebar, None),
        KeyBinding::new(shortcut!("1"), ShowEditor, None),
        KeyBinding::new(shortcut!("2"), ShowCombined, None),
        KeyBinding::new(shortcut!("3"), ShowPreview, None),
        KeyBinding::new(shortcut!("shift-f"), ExpandPane, None),
        // Text fields would take it for replacing.
        KeyBinding::new(shortcut!("shift-f"), ExpandPane, Some("Input")),
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("f11", ToggleFullScreen, None),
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
    // Deferred like a new window, so that it can ask in the one in front.
    cx.on_action(|_: &Quit, cx| cx.defer(crate::workspace::quit));
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    // Deferred, because the window the shortcut came from is busy until then.
    cx.on_action(|_: &NewWindow, cx| {
        cx.defer(|cx| open_window(Open::Nothing, cx).detach_and_log_err(cx))
    });

    with_a_window::<OpenRepository>(cx);
    with_a_window::<OpenRecent>(cx);
    with_a_window::<OpenSettings>(cx);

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
        open_window(Open::LastSite, cx).detach_and_log_err(cx);
    }
}

/// Workspaces handle these. A Mac app can have no window open, and then one
/// has to open first.
fn with_a_window<A: Action + Clone>(cx: &mut App) {
    cx.on_action(|action: &A, cx| {
        let action = action.clone();
        cx.defer(move |cx| {
            if !cx.windows().is_empty() {
                return;
            }
            let opened = open_window(Open::Nothing, cx);
            cx.spawn(async move |cx| {
                let window = opened.await?;
                window.update(cx, |_, window, cx| {
                    window.dispatch_action(Box::new(action), cx)
                })
            })
            .detach_and_log_err(cx);
        });
    });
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
        _ => {
            // As large as the screen allows, up to a generous size.
            let screen = cx
                .primary_display()
                .map_or(size(px(1440.), px(900.)), |display| {
                    display.visible_bounds().size
                });
            // The system's title bar is added around this.
            let frame = match OWN_TITLE_BAR {
                true => size(px(0.), px(0.)),
                false => size(px(16.), px(40.)),
            };
            let size = size(
                (screen.width - frame.width).min(px(2400.)),
                (screen.height - frame.height).min(px(1350.)),
            );
            let mut bounds = Bounds::centered(None, size, cx);
            bounds.origin.y += frame.height / 2.;
            bounds
        }
    }
}

/// Whether the pane headers are the window's title bar. Elsewhere the system
/// draws one, with the buttons people know.
pub const OWN_TITLE_BAR: bool = cfg!(target_os = "macos");

pub fn open_window(open: Open, cx: &mut App) -> Task<Result<AnyWindowHandle>> {
    let bounds = new_window_bounds(cx);
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Posto".into()),
            appears_transparent: OWN_TITLE_BAR,
            traffic_light_position: Some(point(px(14.), px(15.))),
        }),
        app_owns_titlebar_drag: OWN_TITLE_BAR,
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
    let opened = gpui_kit::open_window(options, cx, move |window, cx| {
        theme::follow_system(window, cx);
        cx.new(|cx| {
            let mut workspace = Workspace::new(window, cx);
            workspace.open(open, window, cx);
            workspace
        })
    });
    cx.spawn(async move |_| opened.await.map(|(window, _)| window))
}

/// Windows and Linux have no system menu bar, so each window draws one.
pub fn draws_menu_bar() -> bool {
    let wanted = cfg!(feature = "driver") && std::env::var_os("POSTO_MENU_BAR").is_some();
    cfg!(not(target_os = "macos")) || wanted
}

/// Changed whenever the menus are, so that windows draw the new ones.
struct MenusChanged;

impl Global for MenusChanged {}

/// A window's own menu bar.
pub fn menu_bar<T: 'static>(cx: &mut Context<T>) -> Entity<AppMenuBar> {
    let bar = AppMenuBar::new(cx);
    let weak = bar.downgrade();
    cx.observe_global::<MenusChanged>(move |_, cx| {
        weak.update(cx, |bar, cx| bar.reload(cx)).ok();
    })
    .detach();
    bar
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
    menus.push(Menu::new("View").items([
        MenuItem::action("Toggle Sidebar", ToggleSidebar).disabled(!state.has_site),
        MenuItem::separator(),
        MenuItem::action("Editor", ShowEditor).disabled(!state.has_site),
        MenuItem::action("Combined", ShowCombined).disabled(!state.has_site),
        MenuItem::action("Preview", ShowPreview).disabled(!state.has_site),
        MenuItem::action("Expand Pane", ExpandPane).disabled(!state.has_site),
        MenuItem::separator(),
        MenuItem::action("Toggle Full Screen", ToggleFullScreen),
    ]));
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
    if draws_menu_bar() {
        let menus = cx.get_menus().unwrap_or_default();
        GlobalState::global_mut(cx).set_app_menus(menus);
        cx.set_global(MenusChanged);
    }
}
