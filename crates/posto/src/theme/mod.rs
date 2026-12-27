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
use posto_backend::{themes, Backend};
use posto_engine::theme::{bundled, Color, ThemeColors, ThemeFile, DEFAULT_THEME};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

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

/// The themes there are, and the colors of the one in use. gpui-kit knows which
/// of light and dark it is now.
struct Themes {
    list: Vec<ThemeFile>,
    choice: ThemeChoice,
    to_save: Arc<Mutex<ToSave>>,
    system_dark: bool,
    light: Palette,
    dark: Palette,
}

impl Global for Themes {}

/// What isn't saved yet. Changes that follow each other quickly may be saved in
/// any order, so each saves all there is, which is the latest.
#[derive(Default)]
struct ToSave {
    choice: Option<ThemeChoice>,
    /// Imported themes by their IDs, or `None` for one that was removed.
    files: BTreeMap<String, Option<String>>,
}

impl ToSave {
    fn save(&mut self, backend: &Backend) -> Result<(), String> {
        for (id, theme) in std::mem::take(&mut self.files) {
            match theme {
                Some(theme) => themes::save(backend, &id, &theme)?,
                None => themes::remove(backend, &id)?,
            }
        }
        match self.choice.take() {
            Some(choice) => settings::set_theme(backend, &choice),
            None => Ok(()),
        }
    }
}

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
        to_save: Arc::default(),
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
        let theme = chosen(cx);
        // A side it doesn't have isn't shown, but gpui-kit wants both.
        let colors = theme.colors(dark).or_else(|| own(cx).colors(dark));
        let colors = colors.expect("Posto's own theme has both sides");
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

/// Whether it's dark now. A theme that's only light or only dark always is.
pub fn uses_dark(cx: &App) -> bool {
    let themes = cx.global::<Themes>();
    let wanted = match themes.choice.appearance {
        Appearance::System => themes.system_dark,
        Appearance::Light => false,
        Appearance::Dark => true,
    };
    match chosen(cx).has(wanted) {
        true => wanted,
        false => !wanted,
    }
}

/// All themes: Posto's own, the others that come with it, and imported ones.
pub fn all(cx: &App) -> &[ThemeFile] {
    &cx.global::<Themes>().list
}

/// The theme in use. Posto's own, if the chosen one is gone.
pub fn chosen(cx: &App) -> &ThemeFile {
    let themes = cx.global::<Themes>();
    let id = themes.choice.id.as_deref();
    let mut list = themes.list.iter();
    id.and_then(|id| list.find(|theme| theme.id == id && theme.has_any()))
        .unwrap_or_else(|| own(cx))
}

fn own(cx: &App) -> &ThemeFile {
    let mut list = cx.global::<Themes>().list.iter();
    list.find(|theme| theme.id == DEFAULT_THEME)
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

/// Changes what's chosen in every window at once, then saves it, with the file
/// of a theme that came or went.
fn change(
    cx: &mut App,
    file: Option<(String, Option<String>)>,
    change: impl FnOnce(&mut ThemeChoice),
) -> Task<Result<(), String>> {
    change(&mut cx.global_mut::<Themes>().choice);
    apply(cx);
    save(cx, file)
}

fn save(cx: &App, file: Option<(String, Option<String>)>) -> Task<Result<(), String>> {
    let themes = cx.global::<Themes>();
    let to_save = themes.to_save.clone();
    {
        let mut to_save = to_save.lock().unwrap_or_else(PoisonError::into_inner);
        to_save.choice = Some(themes.choice.clone());
        to_save.files.extend(file);
    }
    run(cx, move |backend| {
        let mut to_save = to_save.lock().unwrap_or_else(PoisonError::into_inner);
        to_save.save(&backend)
    })
}

pub fn set_appearance(appearance: Appearance, cx: &mut App) -> Task<Result<(), String>> {
    change(cx, None, |choice| choice.appearance = appearance)
}

pub fn choose(id: String, cx: &mut App) -> Task<Result<(), String>> {
    change(cx, None, |choice| choice.id = Some(id))
}

/// Keeps an imported theme and uses it.
pub fn import(theme: ThemeFile, cx: &mut App) -> Task<Result<(), String>> {
    let list = &mut cx.global_mut::<Themes>().list;
    list.retain(|known| !known.id.eq_ignore_ascii_case(&theme.id));
    list.push(theme.clone());
    let come_with_posto = list.iter().filter(|theme| !is_imported(&theme.id)).count();
    // Those that come with Posto are first.
    sort(&mut list[come_with_posto..]);
    let text = as_text(&theme);
    let id = theme.id.clone();
    change(cx, Some((theme.id, Some(text))), |choice| {
        choice.id = Some(id)
    })
}

fn as_text(theme: &ThemeFile) -> String {
    serde_json::to_string_pretty(theme).expect("a theme is only text")
}

/// Keeps the license of a theme that was imported without.
pub fn set_license(id: &str, license: String, cx: &mut App) -> Task<Result<(), String>> {
    let mut list = cx.global_mut::<Themes>().list.iter_mut();
    let Some(theme) = list.find(|theme| theme.id == id) else {
        return Task::ready(Ok(()));
    };
    theme.license = Some(license);
    let file = (theme.id.clone(), Some(as_text(theme)));
    save(cx, Some(file))
}

/// Forgets an imported theme. If it's in use, Posto's own takes over.
pub fn remove(id: String, cx: &mut App) -> Task<Result<(), String>> {
    let list = &mut cx.global_mut::<Themes>().list;
    list.retain(|theme| theme.id != id);
    change(cx, Some((id.clone(), None)), |choice| {
        if choice.id.as_ref() == Some(&id) {
            choice.id = None;
        }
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
        (theme.source, theme.copyright) = (None, None);
        theme
    }

    #[gpui_kit::test]
    async fn imports_chooses_and_forgets_themes(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::backend::init_in(root.path(), cx);
            init(cx);
            assert_eq!(chosen(cx).id, DEFAULT_THEME);
        });
        cx.executor().allow_parking();
        let page = |cx: &mut TestAppContext| {
            cx.update(|cx| cx.palette().get(Token::BackgroundPrimary).to_string())
        };
        assert_eq!(page(cx), "#ffffff");

        // One theme is for both.
        cx.update(|cx| choose("catppuccin".to_string(), cx))
            .await
            .unwrap();
        assert_eq!(page(cx), "#eff1f5");
        cx.update(|cx| set_appearance(Appearance::Dark, cx))
            .await
            .unwrap();
        assert_eq!(page(cx), "#1e1e2e");

        // One that's only dark is dark, whatever else is asked for.
        cx.update(|cx| set_appearance(Appearance::Light, cx))
            .await
            .unwrap();
        cx.update(|cx| import(dark_only("someone/night"), cx))
            .await
            .unwrap();
        assert_eq!(page(cx), "#1e1e2e");
        cx.update(|cx| {
            assert_eq!(cx.color(Token::BackgroundPrimary), {
                hsla(Color::parse("#1e1e2e").unwrap())
            });
            assert!(uses_dark(cx) && Theme::global(cx).is_dark());
            // As after a restart.
            init(cx);
            assert_eq!(chosen(cx).id, "someone/night");
            assert!(uses_dark(cx));
        });

        cx.update(|cx| set_license("someone/night", "Free".to_string(), cx))
            .await
            .unwrap();
        cx.update(|cx| {
            init(cx);
            assert_eq!(chosen(cx).license().unwrap(), ["Free"]);
        });

        cx.update(|cx| remove("someone/night".to_string(), cx))
            .await
            .unwrap();
        // Light was asked for all along.
        assert_eq!(page(cx), "#ffffff");
        cx.update(|cx| {
            init(cx);
            assert_eq!(chosen(cx).id, DEFAULT_THEME);
            assert!(from_repository("someone/night", cx).is_none());
            assert!(from_repository("insanum/Obsidian_nord", cx).is_some());
        });
    }
}
