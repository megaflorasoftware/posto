//! Gives gpui-kit's components the design system's colors and sizes.

use super::{hsla, RADIUS, RADIUS_LARGE};
use gpui_kit::component::ThemeConfig;
use posto_engine::theme::{ThemeColors, Token};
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

pub fn config(name: &str, dark: bool, colors: &ThemeColors) -> ThemeConfig {
    let color = |token: Token| colors.get(token).to_string();
    let page = colors.get(Token::BackgroundPrimary);
    let mut set: Map<String, Value> = COLORS
        .iter()
        .map(|(key, token)| (key.to_string(), color(*token).into()))
        .collect();
    // The kit halves this in the dark, which would leave nothing of a tint.
    let hover = colors.get(Token::BackgroundModifierHover).over(page);
    set.insert("accent.background".into(), hover.to_string().into());
    for (key, token) in [
        ("danger.foreground", Token::TextError),
        ("success.foreground", Token::TextSuccess),
        ("warning.foreground", Token::TextWarning),
        ("info.foreground", Token::TextAccent),
    ] {
        set.insert(key.into(), colors.on(token).to_string().into());
    }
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
        "font.size": 15,
        "mono_font.size": 12.5,
        "radius": f32::from(RADIUS) as usize,
        "radius.lg": f32::from(RADIUS_LARGE) as usize,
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
    use gpui_kit::component::Theme;
    use posto_engine::theme::bundled;

    /// The kit leaves out names it doesn't know without a word.
    #[test]
    fn the_kit_knows_every_name() {
        let colors = bundled()[0].colors(true).unwrap();
        let config = serde_json::to_value(config("Test", true, &colors)).unwrap();
        for (key, token) in COLORS {
            let color = colors.get(*token).to_string();
            assert_eq!(config["colors"][key], json!(color), "{key}");
        }
        for (kind, _) in SYNTAX {
            assert!(!config["highlight"]["syntax"][kind].is_null(), "{kind}");
        }
    }

    #[test]
    fn components_get_the_colors() {
        let colors = bundled()[0].colors(false).unwrap();
        let mut theme = Theme::default();
        theme.apply_config(&config("Test", false, &colors).into());
        assert_eq!(theme.primary, hsla(colors.get(Token::InteractiveAccent)));
        assert_eq!(theme.radius, RADIUS);
        let style = theme.highlight_theme.style("keyword").unwrap();
        assert_eq!(style.color, Some(hsla(colors.get(Token::CodeKeyword))));
        let bold = theme.highlight_theme.style("emphasis.strong").unwrap();
        assert_eq!(bold.font_weight, Some(gpui_kit::FontWeight::BOLD));
    }
}
