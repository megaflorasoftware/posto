//! Finds the fonts a theme asks for among those there are.

use gpui_kit::component::Theme;
use gpui_kit::{font, App, SharedString};
use posto_engine::theme::{Look, Part, ThemeFile};
use std::collections::HashMap;

/// What the app is written in without a theme's own fonts.
#[derive(Clone, Default)]
pub struct Defaults {
    pub text: SharedString,
    pub code: SharedString,
}

impl Defaults {
    pub fn new(installed: &Installed, cx: &App) -> Self {
        let theme = Theme::global(cx);
        let mut text = theme.font_family.clone();
        // GPUI's name for the system's font may stand for one that isn't there, as on
        // most Linux desktops. What it has instead then is never bold or slanted,
        // unless it's asked for by its own name.
        if !installed.0.is_empty() {
            let fonts = cx.text_system();
            let found = fonts.get_font_for_id(fonts.resolve_font(&font(text.clone())));
            text = found.map_or(text, |found| found.family);
        }
        Self {
            text,
            code: theme.mono_font_family.clone(),
        }
    }
}

/// Every font there is, by its name in lowercase.
pub struct Installed(HashMap<String, SharedString>);

impl Installed {
    pub fn new(cx: &App) -> Self {
        let names = cx.text_system().all_font_names().into_iter();
        Self(
            names
                .map(|name| (name.to_lowercase(), name.into()))
                .collect(),
        )
    }

    fn get(&self, name: &str) -> Option<SharedString> {
        self.0.get(&name.to_lowercase()).cloned()
    }
}

/// The families of a theme, by what they're for. Only those that aren't as they'd
/// be without it.
pub type Fonts = HashMap<Part, SharedString>;

/// The fonts that came with a theme and can be used, by what it calls them in
/// lowercase.
pub fn packed(theme: &ThemeFile, cx: &App) -> HashMap<String, SharedString> {
    if theme.fonts.is_empty() {
        return HashMap::new();
    }
    let text = cx.text_system();
    let nothing = text.resolve_font(&font("Posto has no such font"));
    let there = |family: &SharedString| text.resolve_font(&font(family.clone())) != nothing;
    let fonts = theme.fonts.iter();
    fonts
        .map(|font| (font.name.to_lowercase(), font.family.clone().into()))
        .filter(|(_, family)| there(family))
        .collect()
}

pub fn find(
    look: &Look,
    packed: &HashMap<String, SharedString>,
    installed: &Installed,
    defaults: &Defaults,
) -> Fonts {
    let mut fonts: Fonts = look
        .parts()
        .filter_map(|(part, style)| {
            let mut wanted = style.font.iter();
            let font = wanted.find_map(|name| {
                let own = packed.get(&name.to_lowercase()).cloned();
                own.or_else(|| named(name, installed, defaults))
            })?;
            Some((part, font))
        })
        .collect();
    // A page isn't in the interface's font just because it has none of its own.
    fonts
        .entry(Part::Page)
        .or_insert_with(|| defaults.text.clone());
    fonts
}

/// The font a theme means. Some names are for whatever the system has.
fn named(name: &str, installed: &Installed, defaults: &Defaults) -> Option<SharedString> {
    const SERIFS: &[&str] = &[
        "New York",
        "Georgia",
        "Cambria",
        "Noto Serif",
        "DejaVu Serif",
    ];
    match name.to_ascii_lowercase().as_str() {
        "sans-serif" | "ui-sans-serif" | "system-ui" | "-apple-system" | "blinkmacsystemfont" => {
            Some(defaults.text.clone())
        }
        "monospace" | "ui-monospace" => Some(defaults.code.clone()),
        "serif" | "ui-serif" => SERIFS.iter().find_map(|serif| installed.get(serif)),
        name => installed.get(name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(json: &str) -> Look {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn takes_the_first_font_there_is() {
        let names = ["Avenir Next", "Georgia", "Menlo"];
        let names = names.map(|name| (name.to_lowercase(), name.into()));
        let installed = Installed(names.into_iter().collect());
        let defaults = Defaults {
            text: "System".into(),
            code: "Menlo".into(),
        };
        let find = |families: &str| {
            let json = format!(r#"{{"h1":{{"font":[{families}]}}}}"#);
            let packed = [("own".to_string(), "Posto own 1".into())].into();
            let fonts = find(&look(&json), &packed, &installed, &defaults);
            assert_eq!(fonts[&Part::Page], "System");
            fonts.get(&Part::H1).map(|name| name.to_string())
        };
        let found = |families: &str| find(families).unwrap();
        assert_eq!(found(r#""Nowhere","avenir next","Georgia""#), "Avenir Next");
        assert_eq!(found(r#""Nowhere","serif""#), "Georgia");
        assert_eq!(found(r#""Nowhere","system-ui","Georgia""#), "System");
        assert_eq!(found(r#""ui-monospace""#), "Menlo");
        assert_eq!(found(r#""Own","Georgia""#), "Posto own 1");
        assert_eq!(find(r#""Nowhere""#), None);
    }
}
