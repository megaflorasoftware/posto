//! Posto's design system: its colors, which a theme sets, and its sizes, which
//! are always the same. `docs/design-system.md` says when to use which.
//!
//! Every color drawn is a [`Token`], from [`ActiveColors::color`]. gpui-kit has
//! its own names for colors, which its components use; [`kit`] gives those the
//! same colors.

mod kit;
#[cfg(test)]
mod usage;

use crate::backend::{backend, run};
use crate::preview::WebPreview;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{px, Anchor, App, Global, Hsla, Pixels, Rgba, Task, Window, WindowAppearance};
use posto_backend::settings::{self, Appearance, ThemeChoice};
use posto_backend::themes;
use posto_engine::theme::{bundled, Color, ThemeColors, ThemeFile, DEFAULT_THEME};
use std::sync::OnceLock;

pub use posto_engine::theme::Token;

/// Height of every pane's header row. The leftmost one holds the traffic lights.
pub const HEADER_HEIGHT: Pixels = px(44.);
/// The space between a window's panes, which the panes themselves don't add to:
/// what's around them has padding only at the window's edges.
pub const GUTTER: Pixels = px(12.);
/// Height of the window's header, down to the bottom of what's in it.
pub const WINDOW_HEADER_HEIGHT: Pixels = px(34.);
/// Room the macOS window controls need in the leftmost header.
pub const TRAFFIC_LIGHT_INSET: Pixels = if cfg!(target_os = "macos") {
    px(80.)
} else {
    px(8.)
};

/// Corners of what's inside a control or a row: badges, small buttons, pictures.
pub const RADIUS_SMALL: Pixels = px(4.);
/// Corners of controls and rows.
pub const RADIUS: Pixels = px(6.);
/// Corners of what holds those: panes, cards, menus and dialogs.
pub const RADIUS_LARGE: Pixels = px(10.);

/// The themes there are, and the colors of the two in use. gpui-kit knows which
/// of light and dark it is now.
struct Themes {
    list: Vec<ThemeFile>,
    choice: ThemeChoice,
    system_dark: bool,
    light: Palette,
    dark: Palette,
}

impl Global for Themes {}

/// Colors as GPUI takes them, in the order of [`Token::ALL`].
struct Palette {
    colors: ThemeColors,
    ready: Vec<Hsla>,
}

impl Palette {
    fn new(colors: ThemeColors) -> Self {
        let ready = Token::ALL.iter().map(|token| hsla(colors.get(*token)));
        Self {
            ready: ready.collect(),
            colors,
        }
    }
}

pub fn hsla(color: Color) -> Hsla {
    let part = |part: u8| f32::from(part) / 255.;
    Rgba {
        r: part(color.red),
        g: part(color.green),
        b: part(color.blue),
        a: part(color.alpha),
    }
    .into()
}

pub trait ActiveColors {
    fn palette(&self) -> &ThemeColors;

    /// A color of the theme in use.
    fn color(&self, token: Token) -> Hsla;

    /// For text and icons on a strong color, such as a red button's.
    fn color_on(&self, token: Token) -> Hsla {
        hsla(self.palette().on(token))
    }
}

impl ActiveColors for App {
    fn palette(&self) -> &ThemeColors {
        &active(self).colors
    }

    fn color(&self, token: Token) -> Hsla {
        active(self).ready[token as usize]
    }
}

/// Tests may draw something without any of the app around it.
fn active(cx: &App) -> &Palette {
    static PLAIN: OnceLock<Palette> = OnceLock::new();
    cx.try_global::<Themes>().map_or_else(
        || PLAIN.get_or_init(|| Palette::new(ThemeColors::resolve(false, |_| None))),
        |themes| match Theme::global(cx).is_dark() {
            true => &themes.dark,
            false => &themes.light,
        },
    )
}

/// Finds the themes and applies the chosen one.
pub fn init(cx: &mut App) {
    let backend = backend(cx);
    let mut list = bundled();
    let saved = themes::load(&backend);
    let mut saved: Vec<ThemeFile> = saved
        .iter()
        .filter_map(|text| serde_json::from_str(text).ok())
        .collect();
    sort(&mut saved);
    list.extend(saved);
    let own = |dark| Palette::new(list[0].colors(dark).expect("Posto's own theme has both"));
    cx.set_global(Themes {
        choice: settings::get_theme(&backend),
        system_dark: is_dark(cx.window_appearance()),
        light: own(false),
        dark: own(true),
        list,
    });
    apply(cx);
    Theme::sync_scrollbar_appearance(cx);
    Theme::global_mut(cx).notification.placement = if WebPreview::ALWAYS_ON_TOP {
        // On the right the preview would cover them.
        Anchor::BottomLeft
    } else {
        Anchor::BottomRight
    };
}

fn sort(themes: &mut [ThemeFile]) {
    themes.sort_by_key(|theme| theme.name.to_lowercase());
}

fn is_dark(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

/// Follows the system's light or dark setting while the window is open.
pub fn follow_system(window: &mut Window, cx: &mut App) {
    let follow = |window: &mut Window, cx: &mut App| {
        let dark = is_dark(window.appearance());
        if cx.global::<Themes>().system_dark != dark {
            cx.global_mut::<Themes>().system_dark = dark;
            apply(cx);
        }
    };
    follow(window, cx);
    window.observe_window_appearance(follow).detach();
}

/// Draws every window in the theme that's to be used now.
fn apply(cx: &mut App) {
    for dark in [false, true] {
        let theme = chosen(dark, cx);
        let colors = theme.colors(dark).expect("a chosen theme has the side");
        let config = kit::config(&theme.name, dark, &colors).into();
        let (themes, palette) = (cx.global_mut::<Themes>(), Palette::new(colors));
        match dark {
            true => themes.dark = palette,
            false => themes.light = palette,
        }
        let theme = Theme::global_mut(cx);
        match dark {
            true => theme.dark_theme = config,
            false => theme.light_theme = config,
        }
    }
    // This also draws the windows again.
    let mode = match uses_dark(cx) {
        true => ThemeMode::Dark,
        false => ThemeMode::Light,
    };
    Theme::change(mode, None, cx);
}

pub fn uses_dark(cx: &App) -> bool {
    let themes = cx.global::<Themes>();
    match themes.choice.appearance {
        Appearance::System => themes.system_dark,
        Appearance::Light => false,
        Appearance::Dark => true,
    }
}

/// All themes that can be chosen for light, or for dark.
pub fn available(dark: bool, cx: &App) -> impl Iterator<Item = &ThemeFile> {
    let list = &cx.global::<Themes>().list;
    list.iter().filter(move |theme| theme.has(dark))
}

/// The theme for light or for dark. Posto's own, if the chosen one is gone.
pub fn chosen(dark: bool, cx: &App) -> &ThemeFile {
    let themes = cx.global::<Themes>();
    let id = match dark {
        true => themes.choice.dark.as_deref(),
        false => themes.choice.light.as_deref(),
    };
    let find = |id: &str| {
        let mut list = themes.list.iter();
        list.find(|theme| theme.id == id && theme.has(dark))
    };
    id.and_then(find)
        .or_else(|| find(DEFAULT_THEME))
        .expect("Posto's own theme comes with it")
}

pub fn appearance(cx: &App) -> Appearance {
    cx.global::<Themes>().choice.appearance
}

/// Whether it was imported, rather than coming with Posto.
pub fn is_imported(id: &str) -> bool {
    id.contains('/')
}

/// The theme there is from a repository.
pub fn from_repository<'a>(repo: &str, cx: &'a App) -> Option<&'a ThemeFile> {
    let mut list = cx.global::<Themes>().list.iter();
    list.find(|theme| theme.is_from(repo))
}

/// Changes what's chosen in every window at once, then saves it.
fn change(cx: &mut App, change: impl FnOnce(&mut ThemeChoice)) -> Task<Result<(), String>> {
    change(&mut cx.global_mut::<Themes>().choice);
    apply(cx);
    let choice = cx.global::<Themes>().choice.clone();
    run(cx, move |backend| settings::set_theme(&backend, &choice))
}

pub fn set_appearance(appearance: Appearance, cx: &mut App) -> Task<Result<(), String>> {
    change(cx, |choice| choice.appearance = appearance)
}

pub fn choose(dark: bool, id: String, cx: &mut App) -> Task<Result<(), String>> {
    change(cx, |choice| match dark {
        true => choice.dark = Some(id),
        false => choice.light = Some(id),
    })
}

/// Keeps an imported theme and uses it for all it has: light, dark or both.
pub fn import(theme: ThemeFile, cx: &mut App) -> Task<Result<(), String>> {
    let list = &mut cx.global_mut::<Themes>().list;
    list.retain(|known| !known.id.eq_ignore_ascii_case(&theme.id));
    let (light, dark, id) = (theme.has(false), theme.has(true), theme.id.clone());
    list.push(theme.clone());
    let comes_with_posto = list.iter().filter(|theme| !is_imported(&theme.id)).count();
    // Those that come with Posto are first.
    sort(&mut list[comes_with_posto..]);
    let chosen = change(cx, |choice| {
        if light {
            choice.light = Some(id.clone());
        }
        if dark {
            choice.dark = Some(id);
        }
    });
    let saved = run(cx, move |backend| {
        let text = serde_json::to_string_pretty(&theme).map_err(|error| error.to_string())?;
        themes::save(&backend, &theme.id, &text)
    });
    cx.background_executor().spawn(async move {
        saved.await?;
        chosen.await
    })
}

/// Forgets an imported theme. Where it was in use, Posto's own takes over.
pub fn remove(id: String, cx: &mut App) -> Task<Result<(), String>> {
    let list = &mut cx.global_mut::<Themes>().list;
    list.retain(|theme| theme.id != id);
    let chosen = change(cx, |choice| {
        for side in [&mut choice.light, &mut choice.dark] {
            if side.as_ref() == Some(&id) {
                *side = None;
            }
        }
    });
    let removed = run(cx, move |backend| themes::remove(&backend, &id));
    cx.background_executor().spawn(async move {
        removed.await?;
        chosen.await
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;

    fn dark_only(id: &str) -> ThemeFile {
        let mut theme = bundled().remove(1);
        theme.id = id.to_string();
        theme.light = None;
        theme
    }

    #[gpui_kit::test]
    async fn imports_chooses_and_forgets_themes(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::backend::init_in(root.path(), cx);
            init(cx);
            assert_eq!(chosen(false, cx).id, DEFAULT_THEME);
        });
        let page = |cx: &mut TestAppContext| {
            cx.update(|cx| cx.palette().get(Token::BackgroundPrimary).to_string())
        };
        assert_eq!(page(cx), "#ffffff");

        cx.executor().allow_parking();
        let imported = cx.update(|cx| import(dark_only("someone/night"), cx));
        imported.await.unwrap();
        cx.update(|cx| {
            assert_eq!(chosen(true, cx).id, "someone/night");
            // It has nothing for light, so that stays.
            assert_eq!(chosen(false, cx).id, DEFAULT_THEME);
            assert!(available(false, cx).all(|theme| theme.id != "someone/night"));
        });
        let dark = cx.update(|cx| set_appearance(Appearance::Dark, cx));
        dark.await.unwrap();
        assert_eq!(page(cx), "#1e1e2e");
        cx.update(|cx| {
            assert_eq!(cx.color(Token::BackgroundPrimary), {
                hsla(Color::parse("#1e1e2e").unwrap())
            });
            assert!(Theme::global(cx).is_dark());
        });

        // As after a restart.
        cx.update(|cx| {
            init(cx);
            assert_eq!(chosen(true, cx).id, "someone/night");
        });
        let removed = cx.update(|cx| remove("someone/night".to_string(), cx));
        removed.await.unwrap();
        cx.update(|cx| {
            assert_eq!(chosen(true, cx).id, DEFAULT_THEME);
            init(cx);
            assert_eq!(chosen(true, cx).id, DEFAULT_THEME);
            assert!(from_repository("someone/night", cx).is_none());
            assert!(from_repository("insanum/Obsidian_nord", cx).is_some());
        });
    }
}
