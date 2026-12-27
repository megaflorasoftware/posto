//! Posto's design system: its colors, corners, fonts and what else a theme sets,
//! and its sizes, which are always the same. `docs/design-system.md` says when to
//! use which.
//!
//! Every color drawn is a [`Token`], from [`ActiveColors::color`]. gpui-kit has its
//! own names for colors, which its components use; [`kit`] gives those the same
//! colors.

mod fonts;
mod kit;
#[cfg(test)]
mod usage;

use crate::backend::{backend, run};
use crate::preview::WebPreview;
use fonts::{Defaults, Fonts, Installed};
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    px, Anchor, App, Global, Hsla, Pixels, Rgba, SharedString, Task, Window, WindowAppearance,
};
use posto_backend::settings::{self, Appearance, ThemeChoice};
use posto_backend::{themes, Backend};
use posto_engine::theme::{bundled, Look, ThemeColors, ThemeFile, DEFAULT_THEME};
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

pub use posto_engine::theme::{Align, Color, Line, Part, Style, Token};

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

/// How round corners are.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Corners {
    small: Pixels,
    controls: Pixels,
    rows: Pixels,
    large: Pixels,
}

impl Corners {
    const OWN: Self = Self {
        small: px(4.),
        controls: px(6.),
        rows: px(6.),
        large: px(10.),
    };
    /// Beyond these, what's in a corner would be cut off.
    const MOST: Self = Self {
        small: px(4.),
        controls: px(14.),
        rows: px(14.),
        large: px(20.),
    };

    fn new(look: &Look) -> Self {
        let first = |parts: [Part; 2], own: Pixels, most: Pixels| {
            let mut set = parts.iter().filter_map(|part| look.get(*part).radius);
            set.next().map_or(own, |radius| px(radius).min(most))
        };
        let (own, most) = (Self::OWN, Self::MOST);
        let controls = first([Part::Button, Part::Input], own.controls, most.controls);
        Self {
            small: controls.min(most.small),
            controls,
            rows: first([Part::Row, Part::Row], own.rows, most.rows),
            large: first([Part::Dialog, Part::Menu], own.large, most.large),
        }
    }
}

/// The themes there are, and the colors of the one in use. gpui-kit knows which
/// of light and dark it is now.
struct Themes {
    list: Vec<ThemeFile>,
    choice: ThemeChoice,
    to_save: Arc<Mutex<ToSave>>,
    system_dark: bool,
    light: Palette,
    dark: Palette,
    installed_fonts: Installed,
    default_fonts: Defaults,
    /// Families that came with themes and were given to GPUI, which keeps them.
    loaded_fonts: HashSet<String>,
}

impl Global for Themes {}

/// What isn't saved yet. Changes that follow each other quickly may be saved in
/// any order, so each saves all there is, which is the latest.
#[derive(Default)]
struct ToSave {
    choice: Option<ThemeChoice>,
    /// What changed of imported themes, by their IDs.
    files: BTreeMap<String, Change>,
}

enum Change {
    /// The theme's file, and its fonts if those changed as well.
    Kept(String, Option<Vec<Vec<u8>>>),
    Removed,
}

impl ToSave {
    fn add(&mut self, id: String, change: Change) {
        let change = match (self.files.remove(&id), change) {
            // Its fonts are still to be saved.
            (Some(Change::Kept(_, fonts)), Change::Kept(theme, None)) => Change::Kept(theme, fonts),
            (_, change) => change,
        };
        self.files.insert(id, change);
    }

    /// What to save next.
    fn take(&mut self) -> Option<Work> {
        let file = self.files.pop_first();
        file.map(|(id, change)| Work::File(id, change))
            .or_else(|| self.choice.take().map(Work::Choice))
    }

    /// For what couldn't be saved, to be tried again with the next change, unless
    /// something newer is there by now.
    fn put_back(&mut self, work: Work) {
        match work {
            Work::Choice(choice) => {
                self.choice.get_or_insert(choice);
            }
            Work::File(id, change) => {
                let change = match (change, self.files.remove(&id)) {
                    (Change::Kept(_, fonts), Some(Change::Kept(theme, None))) => {
                        Change::Kept(theme, fonts)
                    }
                    (change, newer) => newer.unwrap_or(change),
                };
                self.files.insert(id, change);
            }
        }
    }
}

enum Work {
    File(String, Change),
    Choice(ThemeChoice),
}

impl Work {
    fn save(&self, backend: &Backend) -> Result<(), String> {
        match self {
            Self::File(id, Change::Kept(theme, Some(fonts))) => {
                themes::save(backend, id, theme, fonts)
            }
            Self::File(id, Change::Kept(theme, None)) => themes::update(backend, id, theme),
            Self::File(id, Change::Removed) => themes::remove(backend, id),
            Self::Choice(choice) => settings::set_theme(backend, choice),
        }
    }
}

/// Saves all there is, one after the other. What's waiting is only held on to for a
/// moment, as the window may want to add to it.
fn save_all(to_save: &Mutex<ToSave>, backend: &Backend) -> Result<(), String> {
    static SAVING: Mutex<()> = Mutex::new(());
    let _alone = SAVING.lock().unwrap_or_else(PoisonError::into_inner);
    let waiting = || to_save.lock().unwrap_or_else(PoisonError::into_inner);
    let mut failed = Vec::new();
    let mut result = Ok(());
    loop {
        // Not in the loop's head, where it would be locked throughout.
        let Some(work) = waiting().take() else {
            break;
        };
        if let Err(error) = work.save(backend) {
            failed.push(work);
            result = result.and(Err(error));
        }
    }
    let mut waiting = waiting();
    for work in failed {
        waiting.put_back(work);
    }
    result
}

/// What a theme makes of the app, in light or in dark.
struct Palette {
    colors: ThemeColors,
    /// The colors as GPUI takes them, in the order of [`Token::ALL`].
    ready: Vec<Hsla>,
    look: Look,
    corners: Corners,
    fonts: Fonts,
}

impl Palette {
    fn new(colors: ThemeColors, look: Look, fonts: Fonts) -> Self {
        let ready = Token::ALL.iter().map(|token| hsla(colors.get(*token)));
        Self {
            ready: ready.collect(),
            colors,
            corners: Corners::new(&look),
            look,
            fonts,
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

    /// What the theme changes of a part, beside its [`Token`]s.
    fn look(&self, part: Part) -> &Style;

    /// The font the theme has for a part. A page always has one.
    fn font(&self, part: Part) -> Option<SharedString>;

    /// Corners of what's inside a control or a row: badges, small buttons,
    /// pictures.
    fn radius_small(&self) -> Pixels;

    /// Corners of controls, and of boxes like them.
    fn radius(&self) -> Pixels;

    /// Corners of rows to choose from.
    fn radius_row(&self) -> Pixels;

    /// Corners of what holds those: panes, cards, menus and dialogs.
    fn radius_large(&self) -> Pixels;
}

impl ActiveColors for App {
    fn palette(&self) -> &ThemeColors {
        &active(self).colors
    }

    fn color(&self, token: Token) -> Hsla {
        active(self).ready[token as usize]
    }

    fn look(&self, part: Part) -> &Style {
        active(self).look.get(part)
    }

    fn font(&self, part: Part) -> Option<SharedString> {
        active(self).fonts.get(&part).cloned()
    }

    fn radius_small(&self) -> Pixels {
        active(self).corners.small
    }

    fn radius(&self) -> Pixels {
        active(self).corners.controls
    }

    fn radius_row(&self) -> Pixels {
        active(self).corners.rows
    }

    fn radius_large(&self) -> Pixels {
        active(self).corners.large
    }
}

/// Tests may draw something without any of the app around it.
fn active(cx: &App) -> &Palette {
    static PLAIN: OnceLock<Palette> = OnceLock::new();
    cx.try_global::<Themes>().map_or_else(
        || {
            PLAIN.get_or_init(|| {
                let colors = ThemeColors::resolve(false, |_| None);
                Palette::new(colors, Look::default(), Fonts::new())
            })
        },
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
        .filter_map(|text| {
            let theme = serde_json::from_str(text);
            theme
                .inspect_err(|error| log::warn!("A saved theme can't be read: {error}"))
                .ok()
        })
        .collect();
    sort(&mut saved);
    list.extend(saved);
    let own = |dark| {
        let colors = list[0].colors(dark).expect("Posto's own theme has both");
        Palette::new(colors, Look::default(), Fonts::new())
    };
    // A theme may be in use already, and what's there is that theme's then.
    let installed_fonts = Installed::new(cx);
    let default_fonts = match cx.try_global::<Themes>() {
        Some(themes) => themes.default_fonts.clone(),
        None => Defaults::new(&installed_fonts, cx),
    };
    cx.set_global(Themes {
        choice: settings::get_theme(&backend),
        to_save: Arc::default(),
        system_dark: is_dark(cx.window_appearance()),
        light: own(false),
        dark: own(true),
        list,
        installed_fonts,
        default_fonts,
        loaded_fonts: HashSet::new(),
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

/// Makes the fonts that came with a theme known. `fonts` are at hand when it was
/// just imported.
fn load_fonts(theme: &ThemeFile, fonts: Option<&[Vec<u8>]>, cx: &mut App) {
    let loaded = &cx.global::<Themes>().loaded_fonts;
    if theme.fonts.iter().all(|font| loaded.contains(&font.family)) {
        return;
    }
    let fonts = match fonts {
        Some(fonts) => fonts.to_vec(),
        None => themes::load_fonts(&backend(cx), &theme.id),
    };
    let mut any = false;
    for font in fonts {
        // One that's broken shouldn't keep the others from being used.
        match cx.text_system().add_fonts(vec![font.into()]) {
            Ok(()) => any = true,
            Err(error) => log::warn!("A font of {} can't be used: {error}", theme.name),
        }
    }
    // Otherwise they may still come with the theme when it's installed again.
    if any {
        let families = theme.fonts.iter().map(|font| font.family.clone());
        cx.global_mut::<Themes>().loaded_fonts.extend(families);
    }
}

/// Draws every window in the theme that's to be used now.
fn apply(cx: &mut App) {
    let theme = chosen(cx).clone();
    load_fonts(&theme, None, cx);
    let packed = fonts::packed(&theme, cx);
    for dark in [false, true] {
        // A side it doesn't have isn't shown, but gpui-kit wants both.
        let colors = theme.colors(dark).or_else(|| own(cx).colors(dark));
        let colors = colors.expect("Posto's own theme has both sides");
        let look = theme.look(dark, &colors);
        let themes = cx.global::<Themes>();
        let fonts = fonts::find(
            &look,
            &packed,
            &themes.installed_fonts,
            &themes.default_fonts,
        );
        let palette = Palette::new(colors, look, fonts);
        let config = kit::config(&theme.name, dark, &palette, &themes.default_fonts).into();
        let themes = cx.global_mut::<Themes>();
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

/// What text is in without any theme's font.
pub fn default_font(cx: &App) -> SharedString {
    let themes = cx.try_global::<Themes>();
    themes.map_or_else(
        || Theme::global(cx).font_family.clone(),
        |themes| themes.default_fonts.text.clone(),
    )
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
    file: Option<(String, Change)>,
    change: impl FnOnce(&mut ThemeChoice),
) -> Task<Result<(), String>> {
    change(&mut cx.global_mut::<Themes>().choice);
    apply(cx);
    save(cx, file)
}

fn save(cx: &App, file: Option<(String, Change)>) -> Task<Result<(), String>> {
    let themes = cx.global::<Themes>();
    let to_save = themes.to_save.clone();
    {
        let mut to_save = to_save.lock().unwrap_or_else(PoisonError::into_inner);
        to_save.choice = Some(themes.choice.clone());
        if let Some((id, change)) = file {
            to_save.add(id, change);
        }
    }
    run(cx, move |backend| save_all(&to_save, &backend))
}

pub fn set_appearance(appearance: Appearance, cx: &mut App) -> Task<Result<(), String>> {
    change(cx, None, |choice| choice.appearance = appearance)
}

pub fn choose(id: String, cx: &mut App) -> Task<Result<(), String>> {
    change(cx, None, |choice| choice.id = Some(id))
}

/// Keeps an imported theme with its fonts, and uses it.
pub fn import(theme: ThemeFile, fonts: Vec<Vec<u8>>, cx: &mut App) -> Task<Result<(), String>> {
    load_fonts(&theme, Some(&fonts), cx);
    let list = &mut cx.global_mut::<Themes>().list;
    list.retain(|known| !known.id.eq_ignore_ascii_case(&theme.id));
    list.push(theme.clone());
    let come_with_posto = list.iter().filter(|theme| !is_imported(&theme.id)).count();
    // Those that come with Posto are first.
    sort(&mut list[come_with_posto..]);
    let text = as_text(&theme);
    let id = theme.id.clone();
    let file = (theme.id, Change::Kept(text, Some(fonts)));
    change(cx, Some(file), |choice| choice.id = Some(id))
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
    let file = (theme.id.clone(), Change::Kept(as_text(theme), None));
    save(cx, Some(file))
}

/// Forgets an imported theme. If it's in use, Posto's own takes over.
pub fn remove(id: String, cx: &mut App) -> Task<Result<(), String>> {
    let list = &mut cx.global_mut::<Themes>().list;
    list.retain(|theme| theme.id != id);
    change(cx, Some((id.clone(), Change::Removed)), |choice| {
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

    /// One that can't be saved keeps nothing else from being saved, and isn't lost.
    #[test]
    fn saves_what_it_can() {
        let root = tempfile::tempdir().unwrap();
        let backend = Backend::new(posto_backend::AppDirs::in_root(root.path()));
        let kept = |text: &str, fonts| Change::Kept(text.to_string(), fonts);
        let to_save = Mutex::new(ToSave::default());
        let add = |id: &str, change| to_save.lock().unwrap().add(id.to_string(), change);
        add("a/../b", kept("{}", None));
        add("c/d", kept("{}", Some(vec![vec![1]])));
        add("c/d", kept("{ }", None));
        assert!(save_all(&to_save, &backend).is_err());
        assert_eq!(themes::load(&backend), ["{ }"]);
        assert_eq!(themes::load_fonts(&backend, "c/d"), [[1]]);
        let left = to_save.lock().unwrap();
        assert_eq!(left.files.keys().collect::<Vec<_>>(), ["a/../b"]);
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
        cx.update(|cx| import(dark_only("someone/night"), Vec::new(), cx))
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
