use super::{Color, Look, ThemeColors};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Colors by the names of their variables.
pub type ColorSet = BTreeMap<String, String>;

/// A theme as Posto keeps it: its colors in light, in dark or in both, and what
/// else it changes. An Obsidian theme becomes one by reading what its stylesheet
/// comes down to.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ThemeFile {
    /// Its repository, `owner/name`, or one word for those that come with Posto.
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    /// The repository of one that comes with Posto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Who has the rights to one that comes with Posto. See [`LICENSE`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copyright: Option<String>,
    /// The license an imported one came with. Empty if it has none, and `None` if
    /// that isn't known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<ColorSet>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark: Option<ColorSet>,
    /// What else it changes.
    #[serde(default, skip_serializing_if = "Look::is_empty")]
    pub light_look: Look,
    #[serde(default, skip_serializing_if = "Look::is_empty")]
    pub dark_look: Look,
    /// The fonts it came with, which are kept beside it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fonts: Vec<PackedFont>,
}

/// A font family that came with a theme.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PackedFont {
    /// What the theme calls it.
    pub name: String,
    /// What it's called here, which is like no other font there may be.
    pub family: String,
}

impl ThemeFile {
    /// Whether it's what's in this repository.
    pub fn is_from(&self, repo: &str) -> bool {
        self.source
            .as_ref()
            .unwrap_or(&self.id)
            .eq_ignore_ascii_case(repo)
    }

    /// Whether it was installed from a repository, rather than coming with Posto.
    pub fn is_installed(&self) -> bool {
        self.id.contains('/')
    }

    /// What one may do with it, in paragraphs. `None` if it isn't known, and
    /// nothing if the theme doesn't say.
    pub fn license(&self) -> Option<Vec<String>> {
        let text = match (&self.copyright, &self.license) {
            (Some(copyright), _) => format!("MIT License\n\n{copyright}\n\n{LICENSE}"),
            (None, Some(license)) => license.clone(),
            (None, None) => return None,
        };
        // Its lines are broken for reading it as a file.
        let mut paragraphs = vec![String::new()];
        for line in text.lines() {
            let words = line.split_whitespace().collect::<Vec<_>>().join(" ");
            match paragraphs.last_mut() {
                Some(last) if !words.is_empty() => {
                    if !last.is_empty() {
                        last.push(' ');
                    }
                    last.push_str(&words);
                }
                _ => paragraphs.push(String::new()),
            }
        }
        paragraphs.retain(|paragraph| !paragraph.is_empty());
        Some(paragraphs)
    }

    pub fn has(&self, dark: bool) -> bool {
        self.side(dark).is_some()
    }

    pub fn has_any(&self) -> bool {
        self.has(false) || self.has(true)
    }

    fn side(&self, dark: bool) -> Option<&ColorSet> {
        match dark {
            true => self.dark.as_ref(),
            false => self.light.as_ref(),
        }
    }

    /// Its colors in light or in dark, if it has those.
    pub fn colors(&self, dark: bool) -> Option<ThemeColors> {
        let set = self.side(dark)?;
        Some(ThemeColors::resolve(dark, |key| {
            set.get(key).and_then(|value| Color::parse(value))
        }))
    }

    /// What else it changes in light or in dark, as far as it goes with these
    /// colors.
    pub fn look(&self, dark: bool, colors: &ThemeColors) -> Look {
        let look = match dark {
            true => &self.dark_look,
            false => &self.light_look,
        };
        look.clone().sound(colors)
    }
}

/// What Posto looks like without any other theme, and with one that's gone.
pub const DEFAULT_THEME: &str = "posto";

/// What all the themes from others that come with Posto are under: the MIT
/// license. It asks to be shown along with their copyright.
pub const LICENSE: &str = include_str!("../../themes/LICENSE.txt");

/// The themes that come with Posto, its own first. See `themes/NOTICE.md`.
pub fn bundled() -> Vec<ThemeFile> {
    [
        include_str!("../../themes/posto.json"),
        include_str!("../../themes/catppuccin.json"),
        include_str!("../../themes/flexoki.json"),
        include_str!("../../themes/gruvbox.json"),
        include_str!("../../themes/nord.json"),
        include_str!("../../themes/rose-pine.json"),
        include_str!("../../themes/wasp.json"),
    ]
    .map(|text| serde_json::from_str(text).expect("bundled themes are valid"))
    .into()
}

#[cfg(test)]
mod tests {
    use super::super::Token;
    use super::*;

    #[test]
    fn bundled_themes_have_both_sides_and_only_known_colors() {
        let themes = bundled();
        assert_eq!(themes[0].id, DEFAULT_THEME);
        assert!(themes[1].is_from("Catppuccin/obsidian"));
        for theme in &themes {
            for dark in [false, true] {
                let set = theme.side(dark).expect(&theme.id);
                for (key, value) in set {
                    let known = Token::ALL.iter().any(|token| token.key() == key);
                    assert!(known, "{}: {key}", theme.id);
                    assert!(Color::parse(value).is_some(), "{}: {key}", theme.id);
                }
            }
        }
    }

    #[test]
    fn themes_from_others_say_whose_they_are() {
        let notice = include_str!("../../themes/NOTICE.md");
        for theme in &bundled()[1..] {
            let (source, copyright) = (theme.source.as_ref(), theme.copyright.as_ref());
            assert!(notice.contains(source.unwrap()), "{}", theme.id);
            assert!(notice.contains(copyright.unwrap()), "{}", theme.id);
            assert!(!theme.author.is_empty());
        }
    }

    #[test]
    fn a_license_is_in_paragraphs() {
        let mut theme = bundled().remove(1);
        let license = theme.license().unwrap();
        assert_eq!(
            license[..2],
            ["MIT License", "Copyright (c) 2021 Catppuccin"]
        );
        assert!(license[2].starts_with("Permission is hereby granted"));
        theme.copyright = None;
        assert_eq!(theme.license(), None);
        theme.license = Some("  One\r\n two\r\n \r\n\r\nThree\n".to_string());
        assert_eq!(theme.license().unwrap(), ["One two", "Three"]);
        theme.license = Some(String::new());
        assert!(theme.license().unwrap().is_empty());
    }

    /// Posto's own theme is where to look up what a color is.
    #[test]
    fn posto_sets_every_color() {
        let posto = &bundled()[0];
        for token in Token::ALL {
            for dark in [false, true] {
                let set = posto.side(dark).unwrap();
                assert!(set.contains_key(token.key()), "{}", token.key());
            }
        }
    }

    #[test]
    fn bundled_themes_are_readable() {
        for theme in bundled() {
            for dark in [false, true] {
                let colors = theme.colors(dark).unwrap();
                let on = |text: Token, below: Token, least: f32| {
                    let page = colors.get(Token::BackgroundPrimary);
                    let below = colors.get(below).over(page);
                    let contrast = colors.get(text).over(below).contrast(below);
                    let id = &theme.id;
                    assert!(
                        contrast >= least,
                        "{id} {dark}: {text:?} on {below}: {contrast}"
                    );
                };
                on(Token::TextNormal, Token::BackgroundPrimary, 4.5);
                on(Token::TextNormal, Token::BackgroundSecondary, 4.5);
                on(Token::TextNormal, Token::ModalBackground, 4.5);
                // Rosé Pine means it to be this quiet.
                on(Token::TextMuted, Token::BackgroundPrimary, 2.5);
                on(Token::TextMuted, Token::BackgroundSecondary, 2.5);
                on(
                    Token::IconColorActive,
                    Token::BackgroundModifierActiveHover,
                    2.,
                );
                on(Token::TextOnAccent, Token::InteractiveAccent, 2.5);
                on(
                    Token::NavItemColorActive,
                    Token::NavItemBackgroundActive,
                    3.,
                );
            }
        }
    }
}
