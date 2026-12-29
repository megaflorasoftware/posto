//! Themes on phones: the same files, list and choice as on the desktop. Only iOS
//! asks for them. All of these block.

use crate::theme::community::{
    from_repository, readable_count, repository, search, CommunityTheme,
};
use crate::theme::install::{fetch, fetch_license, fetch_list};
use crate::theme::page::{Corners, Frame, Marks, Page, Pill, Sizes, TextLook};
use crate::theme::{bundled, Align, Color, Line, Look, Part, ThemeColors, ThemeFile, Token};
use posto_backend::settings::{get_theme, set_theme, Appearance, ThemeChoice};
use posto_backend::{block_on, themes, Backend};
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

/// A theme to choose.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ThemeEntry {
    pub id: String,
    pub name: String,
    pub author: String,
    /// `owner/name` on GitHub, for one that isn't Posto's own.
    pub repository: Option<String>,
    /// It was installed, rather than coming with Posto.
    pub installed: bool,
    pub light: Option<Swatch>,
    pub dark: Option<Swatch>,
}

/// A few colors to know a theme by.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Swatch {
    pub page: Color,
    pub around: Color,
    pub text: Color,
    pub accent: Color,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Themes {
    pub themes: Vec<ThemeEntry>,
    /// The one in use.
    pub chosen: String,
    pub appearance: Appearance,
    pub style: ThemeStyle,
}

/// What the theme in use makes of the app.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ThemeStyle {
    /// Posto's own, which phones draw in the system's colors.
    pub own: bool,
    /// Nothing for a side that it doesn't have.
    pub light: Option<SideStyle>,
    pub dark: Option<SideStyle>,
    /// The fonts that came with it, to load.
    pub font_files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SideStyle {
    /// By the tokens' names.
    pub colors: BTreeMap<&'static str, Color>,
    /// What can be read on the accent, and on what destroys something.
    pub on_accent: Color,
    pub on_error: Color,
    pub corners: Corners,
    /// The families to look for, by the part they're for.
    pub fonts: BTreeMap<Part, Vec<String>>,
    pub page: PageStyle,
}

/// The sizes are those of a phone with its usual size of text.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageStyle {
    pub body: WrittenText,
    pub headings: Vec<HeadingStyle>,
    pub quote: WrittenText,
    pub quote_frame: Frame,
    pub code_block: TextLook,
    pub code_frame: Frame,
    pub pill: Pill,
    pub underlines_links: bool,
    pub marker: Color,
    pub done: Option<Color>,
    pub rule: Line,
    pub gap: f32,
    pub image_radius: Option<f32>,
}

/// Text, and what marks make of it there.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WrittenText {
    pub text: TextLook,
    pub bold: TextLook,
    pub italic: TextLook,
    pub code: TextLook,
    pub link: TextLook,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HeadingStyle {
    #[serde(flatten)]
    pub written: WrittenText,
    pub frame: Frame,
    pub gap: f32,
    pub align: Option<Align>,
}

fn written(page: &Page, text: TextLook) -> WrittenText {
    let marked = |set: fn(&mut Marks)| {
        let mut marks = Marks::default();
        set(&mut marks);
        page.marked(marks, &text)
    };
    WrittenText {
        bold: marked(|marks| marks.bold = true),
        italic: marked(|marks| marks.italic = true),
        code: marked(|marks| marks.code = true),
        link: marked(|marks| marks.link = true),
        text,
    }
}

impl PageStyle {
    fn new(colors: &ThemeColors, look: &Look, corners: Corners) -> Self {
        let sizes = &Sizes::PHONE;
        let page = &Page {
            colors,
            look,
            sizes,
        };
        let body = page.body();
        let gap = page.gap();
        let heading = |level| HeadingStyle {
            written: written(page, page.heading(level, &body)),
            frame: page.heading_frame(level),
            gap: page.heading_gap(level, gap),
            align: look.get(Part::HEADINGS[level - 1]).align,
        };
        Self {
            headings: (1..=6).map(heading).collect(),
            quote: written(page, page.quote(&body)),
            quote_frame: page.quote_frame(),
            code_block: page.code_block(&body),
            code_frame: page.code_frame(corners.controls),
            pill: page.pill(),
            underlines_links: page.underlines_links(),
            marker: page.marker(),
            done: look.get(Part::DoneTask).color,
            rule: page.rule(),
            gap,
            image_radius: look.get(Part::Image).radius.map(|radius| radius.min(24.)),
            body: written(page, body),
        }
    }
}

impl SideStyle {
    fn new(theme: &ThemeFile, dark: bool) -> Option<Self> {
        let colors = theme.colors(dark)?;
        let look = theme.look(dark, &colors);
        let corners = Corners::new(&look);
        // What the theme calls its fonts, and what they're called here.
        let family = |name: &String| {
            let mut own = theme.fonts.iter();
            let own = own.find(|font| font.name.eq_ignore_ascii_case(name));
            own.map_or(name, |font| &font.family).clone()
        };
        let fonts = look.parts().filter(|(_, style)| !style.font.is_empty());
        Some(Self {
            colors: Token::ALL
                .iter()
                .map(|token| (token.key(), colors.get(*token)))
                .collect(),
            on_accent: colors.on(Token::InteractiveAccent),
            on_error: colors.on(Token::BackgroundModifierError),
            fonts: fonts
                .map(|(part, style)| (part, style.font.iter().map(family).collect()))
                .collect(),
            page: PageStyle::new(&colors, &look, corners),
            corners,
        })
    }
}

fn all(backend: &Backend) -> Vec<ThemeFile> {
    let saved = themes::load(backend);
    let saved = saved
        .iter()
        .filter_map(|text| serde_json::from_str(text).ok());
    let mut saved: Vec<ThemeFile> = saved.filter(ThemeFile::has_any).collect();
    saved.sort_by_key(|theme| theme.name.to_lowercase());
    bundled().into_iter().chain(saved).collect()
}

fn swatch(theme: &ThemeFile, dark: bool) -> Option<Swatch> {
    let colors = theme.colors(dark)?;
    Some(Swatch {
        page: colors.get(Token::BackgroundPrimary),
        around: colors.get(Token::BackgroundSecondary),
        text: colors.get(Token::TextNormal),
        accent: colors.get(Token::InteractiveAccent),
    })
}

/// All themes: Posto's own, the others that come with it, and installed ones.
pub fn list_themes(backend: &Backend) -> Themes {
    let list = all(backend);
    let choice = get_theme(backend);
    let chosen = list
        .iter()
        .find(|theme| Some(&theme.id) == choice.id.as_ref());
    // Posto's own, if the chosen one is gone.
    let chosen = chosen.unwrap_or(&list[0]);
    let entry = |theme: &ThemeFile| ThemeEntry {
        id: theme.id.clone(),
        name: theme.name.clone(),
        author: theme.author.clone(),
        repository: (theme.source.clone()).or(theme.is_installed().then(|| theme.id.clone())),
        installed: theme.is_installed(),
        light: swatch(theme, false),
        dark: swatch(theme, true),
    };
    Themes {
        appearance: choice.appearance,
        style: ThemeStyle {
            own: chosen.id == list[0].id,
            light: SideStyle::new(chosen, false),
            dark: SideStyle::new(chosen, true),
            font_files: match chosen.fonts.is_empty() {
                true => Vec::new(),
                false => themes::font_files(backend, &chosen.id),
            },
        },
        chosen: chosen.id.clone(),
        themes: list.iter().map(entry).collect(),
    }
}

/// Uses a theme, if one is given, and light, dark or whichever the system is.
pub fn choose_theme(
    backend: &Backend,
    id: Option<String>,
    appearance: Option<Appearance>,
) -> Result<Themes, String> {
    let now = get_theme(backend);
    let choice = ThemeChoice {
        id: id.or(now.id),
        appearance: appearance.unwrap_or(now.appearance),
    };
    set_theme(backend, &choice)?;
    Ok(list_themes(backend))
}

pub fn remove_theme(backend: &Backend, id: String) -> Result<Themes, String> {
    themes::remove(backend, &id)?;
    let now = get_theme(backend);
    if now.id.as_ref() == Some(&id) {
        set_theme(backend, &ThemeChoice { id: None, ..now })?;
    }
    Ok(list_themes(backend))
}

/// A theme on Obsidian's list.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FoundTheme {
    pub repo: String,
    pub name: String,
    pub author: String,
    pub screenshot: Option<String>,
    pub light: bool,
    pub dark: bool,
    /// In short, such as "585k". Nothing if there are none.
    pub downloads: Option<String>,
    /// It comes with Posto.
    pub included: bool,
    pub installed: bool,
}

/// The list as it was last read.
static LISTED: Mutex<Option<Vec<CommunityTheme>>> = Mutex::new(None);

/// Runs with the list, which is read first if it wasn't yet.
fn with_list<R>(run: impl FnOnce(&[CommunityTheme]) -> R) -> Result<R, String> {
    let mut listed = LISTED.lock().unwrap_or_else(PoisonError::into_inner);
    let list = match listed.take() {
        Some(list) => list,
        None => fetch_list()?,
    };
    Ok(run(listed.insert(list)))
}

/// Themes on Obsidian's list that match, or the repository that the query is a
/// link to.
pub fn search_themes(backend: &Backend, query: String) -> Result<Vec<FoundTheme>, String> {
    let have = all(backend);
    let found = |theme: &CommunityTheme| {
        let here = have.iter().find(|known| known.is_from(&theme.repo));
        FoundTheme {
            repo: theme.repo.clone(),
            name: theme.name.clone(),
            author: theme.author.clone(),
            screenshot: theme.screenshot.clone(),
            light: theme.light,
            dark: theme.dark,
            downloads: (theme.downloads > 0).then(|| readable_count(theme.downloads)),
            included: here.is_some_and(|here| !here.is_installed()),
            installed: here.is_some_and(ThemeFile::is_installed),
        }
    };
    with_list(|list| {
        let matching = search(list, &query);
        match repository(&query).filter(|_| matching.is_empty()) {
            Some(repo) => vec![found(&from_repository(repo))],
            None => matching
                .into_iter()
                .map(|index| found(&list[index]))
                .collect(),
        }
    })
}

/// A small copy of a theme's picture, as a file.
pub fn theme_picture(backend: &Backend, url: String) -> Result<String, String> {
    let picture = block_on(themes::picture(backend.clone(), url))?;
    Ok(picture.to_string_lossy().into_owned())
}

/// Installs the theme in a repository, and uses it.
pub fn install_theme(backend: &Backend, repo: String) -> Result<Themes, String> {
    let known = with_list(|list| {
        let known = list
            .iter()
            .find(|theme| theme.repo.eq_ignore_ascii_case(&repo));
        known.cloned()
    });
    // Without the list it's still what the link says.
    let known = known.ok().flatten();
    let listed = known.is_some();
    let theme = known.unwrap_or_else(|| from_repository(repo));
    let (theme, fonts) = fetch(&theme, listed)?;
    let text = serde_json::to_string_pretty(&theme).map_err(|error| error.to_string())?;
    themes::save(backend, &theme.id, &text, &fonts)?;
    choose_theme(backend, Some(theme.id), None)
}

/// What one may do with a theme, in paragraphs. That of an installed one is kept,
/// once it's known.
pub fn theme_license(backend: &Backend, id: String) -> Result<Vec<String>, String> {
    let mut list = all(backend).into_iter();
    let mut theme = list
        .find(|theme| theme.id == id)
        .ok_or("This theme is gone.")?;
    if let Some(license) = theme.license() {
        return Ok(license);
    }
    if theme.is_installed() {
        theme.license = Some(fetch_license(&theme.id)?);
        let text = serde_json::to_string_pretty(&theme).map_err(|error| error.to_string())?;
        themes::update(backend, &theme.id, &text)?;
    }
    Ok(theme.license().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_backend::AppDirs;

    fn backend() -> (tempfile::TempDir, Backend) {
        let dir = tempfile::tempdir().unwrap();
        let path = || Some(dir.path().to_path_buf());
        let backend = Backend::new(AppDirs {
            data: path(),
            cache: path(),
            config: path(),
            log: None,
        });
        (dir, backend)
    }

    #[test]
    fn the_chosen_theme_is_kept_and_styled() {
        let (_dir, backend) = backend();
        let themes = list_themes(&backend);
        assert!(themes.style.own && themes.themes[0].repository.is_none());
        let themes = choose_theme(&backend, Some("flexoki".into()), None).unwrap();
        assert_eq!(themes.chosen, "flexoki");
        let dark = themes.style.dark.as_ref().unwrap();
        assert_eq!(dark.page.headings.len(), 6);
        assert_eq!(dark.page.body.text.size, 17.);
        assert_eq!(dark.colors.len(), Token::ALL.len());
        assert_eq!(list_themes(&backend), themes);
        // Only what's asked for changes.
        let themes = choose_theme(&backend, None, Some(Appearance::Dark)).unwrap();
        assert_eq!(themes.chosen, "flexoki");
        assert_eq!(themes.appearance, Appearance::Dark);
    }

    #[test]
    fn an_installed_theme_has_its_own_fonts_until_it_is_removed() {
        let (_dir, backend) = backend();
        let text = r##"{"id":"some/one","name":"One","dark":{"text-normal":"#ffffff"},
            "dark_look":{"page":{"font":["Boxes","Georgia"]}},"license":"Do as you like",
            "fonts":[{"name":"boxes","family":"Posto boxes 1"}]}"##;
        themes::save(&backend, "some/one", text, &[vec![1, 2, 3]]).unwrap();
        let themes = choose_theme(&backend, Some("some/one".into()), None).unwrap();
        assert_eq!(themes.style.light, None);
        let fonts = &themes.style.dark.as_ref().unwrap().fonts;
        assert_eq!(fonts[&Part::Page], ["Posto boxes 1", "Georgia"]);
        assert_eq!(themes.style.font_files.len(), 1);
        assert_eq!(
            std::fs::read(&themes.style.font_files[0]).unwrap(),
            [1, 2, 3]
        );
        let license = theme_license(&backend, "some/one".into()).unwrap();
        assert_eq!(license, ["Do as you like"]);
        let themes = remove_theme(&backend, "some/one".into()).unwrap();
        assert!(themes.style.own && !themes.themes.iter().any(|theme| theme.installed));
    }
}
