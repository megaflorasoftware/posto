//! Posto's look: the Tauri app's layout and blue accent at native macOS
//! density, in light and dark.

use crate::preview::WebPreview;
use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::{Theme, ThemeConfig};
use gpui_kit::{px, rgb, Anchor, App, Pixels, Window};
use std::rc::Rc;

/// Height of every pane's header row. The leftmost one holds the traffic lights.
pub const HEADER_HEIGHT: Pixels = px(44.);
/// The space between a window's panes, which the panes themselves don't add to:
/// what's around them has padding only at the window's edges.
pub const GUTTER: Pixels = px(12.);
/// Height of the window's header, down to the bottom of the macOS window
/// controls in it.
pub const WINDOW_HEADER_HEIGHT: Pixels = px(30.);
/// Room the macOS window controls need in the leftmost header.
pub const TRAFFIC_LIGHT_INSET: Pixels = if cfg!(target_os = "macos") {
    px(80.)
} else {
    px(8.)
};

const LIGHT: &str = r##"{
  "name": "Posto Light", "mode": "light",
  "font.size": 15, "mono_font.size": 12.5, "radius": 6, "radius.lg": 10, "shadow": true,
  "colors": {
    "background": "#ffffff", "foreground": "#1d1d1f",
    "border": "#e2e2e6", "input.border": "#d3d3d8",
    "muted.background": "#f3f3f5", "muted.foreground": "#77777d",
    "accent.background": "#eeeef1", "accent.foreground": "#1d1d1f",
    "primary.background": "#1c7ed6", "primary.hover.background": "#1971c2",
    "primary.active.background": "#1864ab", "primary.foreground": "#ffffff",
    "secondary.background": "#f3f3f5", "secondary.hover.background": "#e9e9ec",
    "secondary.active.background": "#dedee2", "secondary.foreground": "#1d1d1f",
    "danger.background": "#e03131", "danger.hover.background": "#c92a2a",
    "danger.active.background": "#b02525", "danger.foreground": "#ffffff",
    "success.background": "#0ca678", "success.hover.background": "#099268",
    "success.active.background": "#087f5b", "success.foreground": "#ffffff",
    "warning.background": "#f08c00", "warning.foreground": "#ffffff",
    "link": "#1c7ed6", "link.hover": "#1971c2", "link.active": "#1864ab",
    "ring": "#74c0fc", "caret": "#1c7ed6", "selection.background": "#b9dcff",
    "popover.background": "#ffffff", "popover.foreground": "#1d1d1f",
    "sidebar.background": "#f6f6f8", "sidebar.foreground": "#1d1d1f",
    "sidebar.border": "#e2e2e6", "sidebar.accent.background": "#dcebfa",
    "sidebar.accent.foreground": "#1d1d1f",
    "list.active.background": "#dcebfa", "list.hover.background": "#ececef",
    "title_bar.background": "#ffffff", "title_bar.border": "#e2e2e6",
    "drag.border": "#1c7ed6", "switch.background": "#d3d3d8",
    "tab_bar.segmented.background": "#e9e9ec"
  }
}"##;

const DARK: &str = r##"{
  "name": "Posto Dark", "mode": "dark",
  "font.size": 15, "mono_font.size": 12.5, "radius": 6, "radius.lg": 10, "shadow": true,
  "colors": {
    "background": "#1e1e20", "foreground": "#e8e8ea",
    "border": "#37373b", "input.border": "#47474d",
    "muted.background": "#29292c", "muted.foreground": "#98989f",
    "accent.background": "#313135", "accent.foreground": "#e8e8ea",
    "primary.background": "#1971c2", "primary.hover.background": "#1c7ed6",
    "primary.active.background": "#1864ab", "primary.foreground": "#ffffff",
    "secondary.background": "#313135", "secondary.hover.background": "#3a3a3f",
    "secondary.active.background": "#434349", "secondary.foreground": "#e8e8ea",
    "danger.background": "#e03131", "danger.hover.background": "#f03e3e",
    "danger.active.background": "#c92a2a", "danger.foreground": "#ffffff",
    "success.background": "#099268", "success.hover.background": "#0ca678",
    "success.active.background": "#087f5b", "success.foreground": "#ffffff",
    "warning.background": "#f08c00", "warning.foreground": "#ffffff",
    "link": "#4dabf7", "link.hover": "#74c0fc", "link.active": "#339af0",
    "ring": "#1971c2", "caret": "#4dabf7", "selection.background": "#264f78",
    "popover.background": "#28282b", "popover.foreground": "#e8e8ea",
    "sidebar.background": "#242427", "sidebar.foreground": "#e8e8ea",
    "sidebar.border": "#37373b", "sidebar.accent.background": "#23415e",
    "sidebar.accent.foreground": "#ffffff",
    "list.active.background": "#23415e", "list.hover.background": "#2f2f33",
    "title_bar.background": "#1e1e20", "title_bar.border": "#37373b",
    "drag.border": "#339af0", "switch.background": "#47474d",
    "tab_bar.segmented.background": "#111113"
  }
}"##;

/// Installs both themes and applies the one matching the system.
pub fn init(cx: &mut App) {
    let mut light: ThemeConfig = serde_json::from_str(LIGHT).expect("the light theme is valid");
    let mut dark: ThemeConfig = serde_json::from_str(DARK).expect("the dark theme is valid");
    highlight(
        &mut light,
        &HighlightTheme::default_light(),
        0xffffff,
        0xf3f3f5,
    );
    highlight(
        &mut dark,
        &HighlightTheme::default_dark(),
        0x1e1e20,
        0x29292c,
    );
    let theme = Theme::global_mut(cx);
    theme.light_theme = Rc::new(light);
    theme.dark_theme = Rc::new(dark);
    Theme::sync_system_appearance(None, cx);
    Theme::sync_scrollbar_appearance(cx);
    Theme::global_mut(cx).notification.placement = if WebPreview::ALWAYS_ON_TOP {
        // On the right the preview would cover them.
        Anchor::BottomLeft
    } else {
        Anchor::BottomRight
    };
}

/// Colors code in the raw editor like `code`, on Posto's own background.
fn highlight(theme: &mut ThemeConfig, code: &HighlightTheme, background: u32, active_line: u32) {
    let mut style = code.style.clone();
    style.editor_background = Some(rgb(background).into());
    style.editor_active_line = Some(rgb(active_line).into());
    theme.highlight = Some(style);
}

/// Follows the system's light or dark setting while the window is open.
pub fn follow_system(window: &mut Window, cx: &mut App) {
    Theme::sync_system_appearance(Some(window), cx);
    window
        .observe_window_appearance(|window, cx| Theme::sync_system_appearance(Some(window), cx))
        .detach();
}
