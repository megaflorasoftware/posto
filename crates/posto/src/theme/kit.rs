//! Gives gpui-kit's components the design system's colors and sizes.

use super::fonts::Defaults;
use super::{hsla, Palette};
use gpui_kit::component::ThemeConfig;
use gpui_kit::SharedString;
use posto_engine::theme::{Color, Part, ThemeColors, Token};
use serde_json::{json, Map, Value};

/// Which color each of the kit's gets. What isn't here it works out from these.
const COLORS: &[(&str, Token)] = &[
    ("background", Token::BackgroundPrimary),
    ("foreground", Token::TextNormal),
    ("border", Token::BackgroundModifierBorder),
    ("input.border", Token::BackgroundModifierBorderHover),
    ("muted.background", Token::BackgroundPrimaryAlt),
    ("muted.foreground", Token::TextMuted),
    ("accent.foreground", Token::TextNormal),
    ("primary.background", Token::InteractiveAccent),
    ("primary.hover.background", Token::InteractiveAccentHover),
    ("primary.foreground", Token::TextOnAccent),
    ("secondary.background", Token::InteractiveNormal),
    ("secondary.hover.background", Token::InteractiveHover),
    ("secondary.foreground", Token::TextNormal),
    ("danger.background", Token::TextError),
    ("success.background", Token::TextSuccess),
    ("warning.background", Token::TextWarning),
    ("info.background", Token::TextAccent),
    ("base.red", Token::TextError),
    ("base.green", Token::TextSuccess),
    ("base.yellow", Token::TextWarning),
    ("base.blue", Token::TextAccent),
    ("link", Token::TextAccent),
    ("link.hover", Token::TextAccentHover),
    ("link.active", Token::TextAccentHover),
    ("ring", Token::BackgroundModifierBorderFocus),
    ("caret", Token::CaretColor),
    ("selection.background", Token::TextSelection),
    ("popover.background", Token::ModalBackground),
    ("popover.foreground", Token::TextNormal),
    ("sidebar.background", Token::BackgroundSecondary),
    ("sidebar.foreground", Token::TextNormal),
    ("sidebar.border", Token::BackgroundModifierBorder),
    ("sidebar.accent.background", Token::NavItemBackgroundActive),
    ("sidebar.accent.foreground", Token::NavItemColorActive),
    ("list.active.background", Token::NavItemBackgroundActive),
    ("list.hover.background", Token::BackgroundModifierHover),
    ("overlay", Token::BackgroundModifierCover),
    ("title_bar.background", Token::BackgroundPrimary),
    ("title_bar.border", Token::BackgroundModifierBorder),
    ("drag.border", Token::InteractiveAccent),
    ("switch.background", Token::BackgroundModifierBorderHover),
    ("scrollbar.thumb.background", Token::ScrollbarThumbBg),
    (
        "tab_bar.segmented.background",
        Token::BackgroundSecondaryAlt,
    ),
];

/// Which color each kind of code gets in the raw editor.
const SYNTAX: &[(&str, Token)] = &[
    ("attribute", Token::CodeProperty),
    ("boolean", Token::CodeValue),
    ("comment", Token::CodeComment),
    ("comment_doc", Token::CodeComment),
    ("constant", Token::CodeValue),
    ("constructor", Token::CodeTag),
    ("embedded", Token::CodeNormal),
    ("enum", Token::CodeTag),
    ("function", Token::CodeFunction),
    ("keyword", Token::CodeKeyword),
    ("label", Token::CodeProperty),
    ("link_text", Token::LinkColor),
    ("link_uri", Token::TextMuted),
    ("number", Token::CodeValue),
    ("operator", Token::CodeOperator),
    ("preproc", Token::CodeKeyword),
    ("property", Token::CodeProperty),
    ("punctuation", Token::CodePunctuation),
    ("punctuation.special", Token::CodePunctuation),
    ("string", Token::CodeString),
    ("string.escape", Token::CodeImportant),
    ("string.regex", Token::CodeImportant),
    ("string.special", Token::CodeImportant),
    ("tag", Token::CodeTag),
    ("tag.doctype", Token::CodeComment),
    ("text.code.span", Token::CodeString),
    ("text.literal", Token::CodeString),
    ("title", Token::CodeKeyword),
    ("type", Token::CodeTag),
    ("variable", Token::CodeNormal),
    ("variable.special", Token::CodeValue),
    ("variant", Token::CodeValue),
];

/// The kit has one solid color for what's under the pointer or the keyboard,
/// wherever that is, and takes half of it for quiet buttons in the dark. A
/// theme's is a tint that's to be seen on everything, so this is made stronger
/// until it is.
fn hover(dark: bool, colors: &ThemeColors) -> Color {
    let menu = colors.get(Token::ModalBackground);
    let share = if dark { 0.5 } else { 1. };
    let seen = |hover: &Color| {
        let behind_buttons = [Token::BackgroundPrimary, Token::BackgroundSecondary];
        hover.contrast(menu) >= SEEN_IN_MENU
            && behind_buttons.into_iter().all(|below| {
                let below = colors.get(below);
                hover.faded(share).over(below).contrast(below) >= SEEN_ON_BUTTON
            })
    };
    let own = colors.get(Token::BackgroundModifierHover).over(menu);
    let text = colors.get(Token::TextNormal);
    let stronger = (1..=20).map(|step| text.faded(0.02 * step as f32).over(own));
    let mut choices = std::iter::once(own).chain(stronger);
    choices.find(seen).unwrap_or(own)
}

/// The least contrast that shows which row of a menu is meant.
const SEEN_IN_MENU: f32 = 1.12;
/// The same for a button, which the pointer is on.
const SEEN_ON_BUTTON: f32 = 1.07;

/// What a theme makes of buttons and text fields, as far as it goes with what the
/// kit does with them.
fn controls(palette: &Palette) -> Vec<(&'static str, Color)> {
    let (colors, look) = (&palette.colors, &palette.look);
    let page = colors.get(Token::BackgroundPrimary);
    let mut set = Vec::new();
    let button = look.get(Part::Button);
    let text = button.color.unwrap_or(colors.get(Token::TextNormal));
    let below = button.background.map_or(page, |own| own.over(page));
    if let Some(background) = button.background {
        // Under the pointer it's a bit more like its text.
        let hover = colors.get(Token::InteractiveHover);
        let hover = match hover.contrast(below) >= SEEN_ON_BUTTON {
            true if text.over(hover).contrast(hover) >= LEGIBLE => hover,
            _ => text.faded(0.1).over(below),
        };
        set.extend([
            ("button.background", background),
            ("button.hover.background", hover),
            ("button.active.background", text.faded(0.08).over(hover)),
        ]);
    }
    if button.color.is_some() && text.over(below).contrast(below) >= LEGIBLE {
        set.push(("button.foreground", text));
    }

    let main = look.get(Part::MainButton);
    let on_main = main.color.unwrap_or(colors.get(Token::TextOnAccent));
    if let Some(background) = main.background {
        let below = background.over(page);
        set.extend([
            ("button.primary.background", background),
            (
                "button.primary.hover.background",
                on_main.faded(0.12).over(below),
            ),
            (
                "button.primary.active.background",
                on_main.faded(0.2).over(below),
            ),
        ]);
    }
    if main.color.is_some() {
        set.push(("button.primary.foreground", on_main));
    }

    // The kit has the same line around both, and it has to show where they are.
    let line = look.get(Part::Input).bottom;
    if let Some(line) = line.filter(|line| line.width > 0.) {
        if line.color.over(page).contrast(page) >= SEEN_ON_BUTTON {
            set.push(("input.border", line.color));
        }
    }
    set
}

/// What text on a button has to have to be read.
const LEGIBLE: f32 = 2.5;

pub(super) fn config(
    name: &str,
    dark: bool,
    palette: &Palette,
    default_fonts: &Defaults,
) -> ThemeConfig {
    let colors = &palette.colors;
    let color = |token: Token| colors.get(token).to_string();
    let mut set: Map<String, Value> = COLORS
        .iter()
        .map(|(key, token)| (key.to_string(), color(*token).into()))
        .collect();
    set.insert(
        "accent.background".into(),
        hover(dark, colors).to_string().into(),
    );
    for (key, token) in [
        ("danger.foreground", Token::TextError),
        ("success.foreground", Token::TextSuccess),
        ("warning.foreground", Token::TextWarning),
        ("info.foreground", Token::TextAccent),
    ] {
        set.insert(key.into(), colors.on(token).to_string().into());
    }
    for (key, color) in controls(palette) {
        set.insert(key.into(), color.to_string().into());
    }
    let font = |part, default: &SharedString| {
        let font = palette.fonts.get(&part).unwrap_or(default);
        font.to_string()
    };
    let mut syntax: Map<String, Value> = SYNTAX
        .iter()
        .map(|(kind, token)| (kind.to_string(), json!({ "color": color(*token) })))
        .collect();
    syntax["title"]["font_weight"] = json!(600);
    syntax["link_uri"]["font_style"] = json!("italic");
    // These have the color of what's around them.
    syntax.insert("emphasis".into(), json!({ "font_style": "italic" }));
    syntax.insert("emphasis.strong".into(), json!({ "font_weight": 700 }));
    let mut config: ThemeConfig = serde_json::from_value(json!({
        "name": name,
        "mode": if dark { "dark" } else { "light" },
        "font.family": font(Part::Interface, &default_fonts.text),
        "font.size": 15,
        "mono_font.family": font(Part::Code, &default_fonts.code),
        "mono_font.size": 12.5,
        "radius": f32::from(palette.corners.controls).round() as usize,
        "radius.lg": f32::from(palette.corners.large).round() as usize,
        "shadow": true,
        "colors": set,
        "highlight": {
            "error": color(Token::TextError),
            "warning": color(Token::TextWarning),
            "info": color(Token::TextAccent),
            "success": color(Token::TextSuccess),
            "syntax": syntax,
        },
    }))
    .expect("the kit's config takes these");
    if let Some(style) = &mut config.highlight {
        let get = |token| Some(hsla(colors.get(token)));
        style.editor_background = get(Token::BackgroundPrimary);
        style.editor_foreground = get(Token::CodeNormal);
        style.editor_active_line = get(Token::BackgroundModifierHover);
        style.editor_line_number = get(Token::TextFaint);
        style.editor_active_line_number = get(Token::TextMuted);
        style.editor_invisible = get(Token::TextFaint);
    }
    config
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::fonts::Fonts;
    use gpui_kit::component::Theme;
    use gpui_kit::px;
    use posto_engine::theme::{bundled, Look};

    /// Posto's own theme, with some changes.
    fn palette(dark: bool, look: &str) -> Palette {
        let colors = bundled()[0].colors(dark).unwrap();
        let look: Look = serde_json::from_str(look).unwrap();
        let look = look.sound(&colors);
        Palette::new(colors, look, Fonts::new())
    }

    fn config(palette: &Palette) -> ThemeConfig {
        let dark = palette.colors.get(Token::BackgroundPrimary) != Color::WHITE;
        super::config("Test", dark, palette, &Defaults::default())
    }

    /// The kit leaves out names it doesn't know without a word.
    #[test]
    fn the_kit_knows_every_name() {
        let palette = palette(true, "{}");
        let config = serde_json::to_value(config(&palette)).unwrap();
        for (key, token) in COLORS {
            let color = palette.colors.get(*token).to_string();
            assert_eq!(config["colors"][key], json!(color), "{key}");
        }
        for (kind, _) in SYNTAX {
            assert!(!config["highlight"]["syntax"][kind].is_null(), "{kind}");
        }
    }

    #[test]
    fn hovering_shows_in_every_theme() {
        for theme in bundled() {
            for dark in [false, true] {
                let colors = theme.colors(dark).unwrap();
                let hover = hover(dark, &colors);
                let menu = colors.get(Token::ModalBackground);
                assert!(hover.contrast(menu) >= SEEN_IN_MENU, "{}", theme.id);
                // And what's on it can still be read.
                let text = colors.get(Token::TextNormal);
                assert!(text.contrast(hover) >= 3.5, "{} {dark}", theme.id);
            }
        }
    }

    #[test]
    fn components_get_the_colors() {
        let palette = palette(false, "{}");
        let colors = &palette.colors;
        let mut theme = Theme::default();
        theme.apply_config(&config(&palette).into());
        assert_eq!(theme.primary, hsla(colors.get(Token::InteractiveAccent)));
        assert_eq!((theme.radius, theme.radius_lg), (px(6.), px(10.)));
        let style = theme.highlight_theme.style("keyword").unwrap();
        assert_eq!(style.color, Some(hsla(colors.get(Token::CodeKeyword))));
        let bold = theme.highlight_theme.style("emphasis.strong").unwrap();
        assert_eq!(bold.font_weight, Some(gpui_kit::FontWeight::BOLD));
    }

    #[test]
    fn a_theme_changes_buttons_and_fields() {
        let look = r##"{
            "button": { "background": "#224466", "color": "#ffffff", "radius": 0 },
            "main-button": { "background": "#aa0000" },
            "input": { "bottom": { "width": 1, "color": "#ff8800" } },
            "dialog": { "radius": 99 }
        }"##;
        let mut theme = Theme::default();
        theme.apply_config(&config(&palette(false, look)).into());
        let color = |hex| hsla(Color::parse(hex).unwrap());
        assert_eq!(theme.button, color("#224466"));
        assert_ne!(theme.button_hover, theme.button);
        assert_eq!(theme.button_foreground, color("#ffffff"));
        assert_eq!(theme.button_primary, color("#aa0000"));
        assert_eq!(theme.input, color("#ff8800"));
        assert_eq!((theme.radius, theme.radius_lg), (px(0.), px(20.)));
        // What's main elsewhere stays the accent.
        assert_ne!(theme.primary, theme.button_primary);

        // Buttons are on the page unless they have a color of their own.
        let look = r##"{ "button": { "color": "#ffffff" } }"##;
        theme.apply_config(&config(&palette(false, look)).into());
        assert_ne!(theme.button_foreground, color("#ffffff"));
    }
}
