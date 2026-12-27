//! The design system's colors. Each is a CSS variable that Obsidian documents
//! for its themes, by the same name and for the same purpose, so an Obsidian
//! theme is a Posto theme. Posto has no colors of its own beside these.
//!
//! <https://docs.obsidian.md/Reference/CSS+variables/CSS+variables>

use super::Color;

/// Where a color comes from when a theme doesn't set it, or can't be read.
#[derive(Clone, Copy, Debug)]
pub(super) enum Otherwise {
    /// Obsidian's own, in light and dark.
    Plain(u32, u32),
    Same(Token),
    /// Another color, with only this much of it.
    Faded(Token, f32),
}

/// What has to be true of a color for the app to stay usable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    /// The page, which everything else has to go with.
    Page,
    /// Lies below text, which has to be read on it. Nothing shows through it.
    Surface,
    /// Lies below what's made to be read on it, and has to be told from the page.
    Strong,
    /// The same, and the page has to stand out from it.
    Track,
    /// Can't be lost against the page.
    Text,
    /// Marks where a control is.
    Outline,
    /// Has to be read on [`Token::InteractiveAccent`].
    OnAccent,
    /// Has to be read on [`Token::NavItemBackgroundActive`].
    OnActive,
    /// Has to be told from [`Token::BackgroundModifierActiveHover`].
    OnChosen,
    /// Lies between the page and text, and may well be transparent.
    Tint,
    /// Lies on or between other things, whatever those are.
    Line,
}

macro_rules! tokens {
    ($($(#[doc = $about:literal])* $name:ident = $key:literal, $role:ident, $otherwise:expr;)+) => {
        /// A color of the design system.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Token {
            $($(#[doc = $about])* $name,)+
        }

        impl Token {
            pub const ALL: &[Self] = &[$(Self::$name,)+];

            /// The variable's name, without the dashes before it.
            pub const fn key(self) -> &'static str {
                match self {
                    $(Self::$name => $key,)+
                }
            }

            pub(super) const fn role(self) -> Role {
                match self {
                    $(Self::$name => Role::$role,)+
                }
            }

            pub(super) const fn otherwise(self) -> Otherwise {
                use Otherwise::*;
                use Token::*;
                match self {
                    $(Self::$name => $otherwise,)+
                }
            }
        }
    };
}

tokens! {
    // Surfaces

    /// The page: the editor, and what's in cards.
    BackgroundPrimary = "background-primary", Page, Plain(0xffffffff, 0x1c1c1cff);
    /// What stands out from the page: a pane's toolbar, an image's place.
    BackgroundPrimaryAlt = "background-primary-alt", Surface, Faded(TextNormal, 0.04);
    /// Around the page: the window's header, sidebars and strips.
    BackgroundSecondary = "background-secondary", Surface, Faded(TextNormal, 0.03);
    /// The track of a switch between views, whose handle is as the page.
    BackgroundSecondaryAlt = "background-secondary-alt", Track, Faded(TextNormal, 0.08);
    /// Menus, popovers and what's being dragged.
    ModalBackground = "modal-background", Surface, Same(BackgroundPrimary);
    /// Labels and buttons on top of a picture, whatever the picture is.
    BackgroundModifierMessage = "background-modifier-message", Line, Plain(0x000000e6, 0x000000e6);

    /// Over everything but the dialog that's open.
    BackgroundModifierCover = "background-modifier-cover", Line, Plain(0xdcdcdc66, 0x0a0a0a66);

    // States

    /// Under the pointer.
    BackgroundModifierHover = "background-modifier-hover", Tint, Faded(TextNormal, 0.067);
    /// Turned on, chosen, or about to take what's dragged.
    BackgroundModifierActiveHover = "background-modifier-active-hover", Tint, Faded(InteractiveAccent, 0.15);
    /// The open file, among others in a list.
    NavItemBackgroundActive = "nav-item-background-active", Line, Same(BackgroundModifierActiveHover);
    /// Its name.
    NavItemColorActive = "nav-item-color-active", OnActive, Same(TextNormal);
    /// Behind a mistake, or a button that destroys something.
    BackgroundModifierError = "background-modifier-error", Strong, Same(TextError);
    /// Behind good news.
    BackgroundModifierSuccess = "background-modifier-success", Strong, Same(TextSuccess);

    // Lines

    /// Between panes, around cards.
    BackgroundModifierBorder = "background-modifier-border", Line, Faded(TextNormal, 0.12);
    /// Around a control, such as a text field.
    BackgroundModifierBorderHover = "background-modifier-border-hover", Outline, Faded(TextNormal, 0.2);
    /// Around what has the keyboard.
    BackgroundModifierBorderFocus = "background-modifier-border-focus", Outline, Same(InteractiveAccent);
    /// A scrollbar's thumb.
    ScrollbarThumbBg = "scrollbar-thumb-bg", Line, Faded(TextNormal, 0.1);

    // Controls

    /// A button.
    InteractiveNormal = "interactive-normal", Surface, Faded(TextNormal, 0.05);
    /// A button under the pointer.
    InteractiveHover = "interactive-hover", Surface, Faded(TextNormal, 0.1);
    /// The main button, and whatever else is to catch the eye.
    InteractiveAccent = "interactive-accent", Strong, Plain(0x8a5cf5ff, 0x8a5cf5ff);
    /// The main button under the pointer.
    InteractiveAccentHover = "interactive-accent-hover", Strong, Same(InteractiveAccent);

    // Text

    /// Text and icons.
    TextNormal = "text-normal", Text, Plain(0x222222ff, 0xdadadaff);
    /// What matters less: descriptions, labels, idle buttons.
    TextMuted = "text-muted", Text, Faded(TextNormal, 0.7);
    /// What hardly matters: placeholders, what's turned off.
    TextFaint = "text-faint", Text, Faded(TextNormal, 0.5);
    /// On the accent, and on other strong colors where it's readable.
    TextOnAccent = "text-on-accent", OnAccent, Plain(0xffffffff, 0xffffffff);
    /// Links in the interface.
    TextAccent = "text-accent", Text, Same(InteractiveAccent);
    /// The same under the pointer.
    TextAccentHover = "text-accent-hover", Text, Same(TextAccent);
    /// A button that's turned on.
    IconColorActive = "icon-color-active", OnChosen, Same(TextAccent);
    /// Something is as it should be.
    TextSuccess = "text-success", Text, Plain(0x08b94eff, 0x44cf6eff);
    /// Something needs a look.
    TextWarning = "text-warning", Text, Plain(0xec7500ff, 0xe9973fff);
    /// Something is wrong.
    TextError = "text-error", Text, Plain(0xe93147ff, 0xfb464cff);
    /// Behind selected text.
    TextSelection = "text-selection", Tint, Faded(InteractiveAccent, 0.33);
    /// Behind what a search found.
    HighlightBackground = "highlight-background", Tint, Plain(0xe0ac004d, 0xe0de714d);
    /// The text cursor.
    CaretColor = "caret-color", Text, Same(TextNormal);

    // The body of a page

    /// Links in a page.
    LinkColor = "link-color", Text, Same(TextAccent);
    /// Headings, from the largest to the smallest.
    H1Color = "h1-color", Text, Same(TextNormal);
    H2Color = "h2-color", Text, Same(TextNormal);
    H3Color = "h3-color", Text, Same(TextNormal);
    H4Color = "h4-color", Text, Same(TextNormal);
    H5Color = "h5-color", Text, Same(TextNormal);
    H6Color = "h6-color", Text, Same(TextNormal);

    // Code, in a page and in the raw editor

    /// Behind code.
    CodeBackground = "code-background", Surface, Same(BackgroundPrimaryAlt);
    /// Code that's nothing in particular.
    CodeNormal = "code-normal", Text, Same(TextNormal);
    CodeComment = "code-comment", Text, Same(TextFaint);
    CodeFunction = "code-function", Text, Plain(0xe0ac00ff, 0xe0de71ff);
    /// What's special within something else, such as an escape in a string.
    CodeImportant = "code-important", Text, Plain(0xec7500ff, 0xe9973fff);
    CodeKeyword = "code-keyword", Text, Plain(0xd53984ff, 0xfa99cdff);
    CodeOperator = "code-operator", Text, Plain(0xe93147ff, 0xfb464cff);
    CodeProperty = "code-property", Text, Plain(0x00bfbcff, 0x53dfddff);
    CodePunctuation = "code-punctuation", Text, Same(TextMuted);
    CodeString = "code-string", Text, Plain(0x08b94eff, 0x44cf6eff);
    CodeTag = "code-tag", Text, Plain(0xe93147ff, 0xfb464cff);
    CodeValue = "code-value", Text, Plain(0x7852eeff, 0xa882ffff);
}

/// What text has to have to be easy to read.
const READABLE: f32 = 4.5;
/// Below this, a theme can't mean its normal text to be so.
const HARD_TO_READ: f32 = 2.;
/// Below this, text can't be made out. A theme may well mean its faint text to
/// be faint, so only what's as good as invisible is replaced.
const INVISIBLE: f32 = 1.35;
/// The same for the line around a control, and the track of a switch.
const LOST_OUTLINE: f32 = 1.08;
/// Below this, a main button is lost on the page.
const LOST_BUTTON: f32 = 1.15;
/// Below this, what's selected or found can't be read any more.
const COVERED: f32 = 1.5;
/// Below this, what's on a strong color or on a surface is hard to read.
const UNREADABLE: f32 = 2.5;
/// The same for a name in a list, which is smaller than a button's icon. Themes
/// may set its color and not what's below it.
const UNREADABLE_NAME: f32 = 3.;

/// All colors of a theme, in light or in dark.
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeColors(Vec<Color>);

impl ThemeColors {
    /// Completes what a theme sets, by the names of its variables.
    pub fn resolve(dark: bool, set: impl Fn(&str) -> Option<Color>) -> Self {
        let resolver = Resolver { dark, set };
        Self(
            Token::ALL
                .iter()
                .map(|token| resolver.get(*token))
                .collect(),
        )
    }

    pub fn get(&self, token: Token) -> Color {
        self.0[token as usize]
    }

    /// What can be read on a strong color.
    pub fn on(&self, token: Token) -> Color {
        let on_accent = self.get(Token::TextOnAccent);
        let page = self.get(Token::BackgroundPrimary);
        readable(on_accent, self.get(token).over(page), page)
    }
}

/// `wanted`, unless it can't be read on `below`. Then it's the color of the page,
/// as in Obsidian's phone apps, if that can.
fn readable(wanted: Color, below: Color, page: Color) -> Color {
    let can_be_read = |color: &Color| color.over(below).contrast(below) >= UNREADABLE;
    if let Some(color) = [wanted, page].into_iter().find(can_be_read) {
        return color;
    }
    match Color::WHITE.contrast(below) >= Color::BLACK.contrast(below) {
        true => Color::WHITE,
        false => Color::BLACK,
    }
}

struct Resolver<F> {
    dark: bool,
    set: F,
}

impl<F: Fn(&str) -> Option<Color>> Resolver<F> {
    fn get(&self, token: Token) -> Color {
        let set = (self.set)(token.key()).filter(|color| self.usable(token, *color));
        let color = set.unwrap_or_else(|| self.otherwise(token));
        match token.role() {
            Role::Surface | Role::Strong | Role::Track => color.over(self.page()),
            Role::OnAccent => readable(color, self.get(Token::InteractiveAccent), self.page()),
            Role::OnActive => {
                let below = self.get(Token::NavItemBackgroundActive).over(self.page());
                readable(color, below, self.page())
            }
            Role::OnChosen => {
                let chosen = self.get(Token::BackgroundModifierActiveHover);
                let below = chosen.over(self.page());
                match color.over(below).contrast(below) >= HARD_TO_READ {
                    true => color,
                    false => readable(color, below, self.page()),
                }
            }
            _ => color,
        }
    }

    fn page(&self) -> Color {
        self.get(Token::BackgroundPrimary)
    }

    /// What to have in place of a color. It has to go with what the theme does
    /// set, so it's put to the same test, down to what always passes.
    fn otherwise(&self, token: Token) -> Color {
        let color = match token.otherwise() {
            Otherwise::Plain(light, dark) => Color::rgba(if self.dark { dark } else { light }),
            Otherwise::Same(other) => self.get(other),
            Otherwise::Faded(other, strength) => self.get(other).faded(strength),
        };
        let goes = match token {
            Token::BackgroundPrimary => true,
            // The theme has no say in it, so there's no reason for less.
            Token::TextNormal => color.contrast(self.page()) >= READABLE,
            token => self.usable(token, color),
        };
        if goes {
            return color;
        }
        match token.role() {
            Role::Text if token != Token::TextNormal => self.get(Token::TextNormal),
            Role::Text | Role::Strong => self.away_from_page(),
            Role::Outline | Role::Track => self.away_from_page().faded(0.2),
            Role::Surface => self.page(),
            Role::Tint => self.get(Token::InteractiveAccent).faded(0.2),
            Role::Page | Role::OnAccent | Role::OnActive | Role::OnChosen | Role::Line => color,
        }
    }

    /// The text of light or of dark, whichever can be read on the page.
    fn away_from_page(&self) -> Color {
        let page = self.page();
        let texts = [0x222222ff, 0xdadadaff, 0x000000ff, 0xffffffff].map(Color::rgba);
        let read = texts.iter().find(|text| text.contrast(page) >= READABLE);
        read.copied().unwrap_or(Color::BLACK)
    }

    fn usable(&self, token: Token, color: Color) -> bool {
        let stands_out = |least: f32| {
            let page = self.page();
            color.over(page).contrast(page) >= least
        };
        let readable = |text: Token, least: f32| {
            let below = color.over(self.page());
            self.get(text).over(below).contrast(below) >= least
        };
        match token.role() {
            Role::Page => color.is_solid(),
            Role::Surface if token == Token::CodeBackground => {
                readable(Token::CodeNormal, UNREADABLE)
            }
            Role::Surface => readable(Token::TextNormal, UNREADABLE),
            Role::Strong => stands_out(LOST_BUTTON),
            Role::Tint => readable(Token::TextNormal, COVERED),
            Role::Line => true,
            Role::Text if token == Token::TextNormal => stands_out(HARD_TO_READ),
            Role::Text | Role::OnChosen => stands_out(INVISIBLE),
            Role::Outline | Role::Track => stands_out(LOST_OUTLINE),
            Role::OnAccent => color.alpha > 0,
            Role::OnActive => {
                let below = self.get(Token::NavItemBackgroundActive).over(self.page());
                color.over(below).contrast(below) >= UNREADABLE_NAME
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn resolve(dark: bool, set: &[(&str, &str)]) -> ThemeColors {
        ThemeColors::resolve(dark, |key| {
            let (_, value) = set.iter().find(|(name, _)| *name == key)?;
            Color::parse(value)
        })
    }

    #[test]
    fn a_chosen_buttons_icon_is_seen() {
        let colors = resolve(
            false,
            &[
                ("background-modifier-active-hover", "#c04040"),
                ("icon-color-active", "#c84848"),
            ],
        );
        let below = colors.get(Token::BackgroundModifierActiveHover);
        assert!(colors.get(Token::IconColorActive).contrast(below) >= UNREADABLE);
    }

    #[test]
    fn names_are_unique_and_in_order() {
        let keys: HashSet<_> = Token::ALL.iter().map(|token| token.key()).collect();
        assert_eq!(keys.len(), Token::ALL.len());
        for (index, token) in Token::ALL.iter().enumerate() {
            assert_eq!(*token as usize, index);
        }
    }

    /// Also shows that no color falls back to itself.
    #[test]
    fn a_theme_that_sets_nothing_is_usable() {
        for dark in [false, true] {
            let colors = resolve(dark, &[]);
            let page = colors.get(Token::BackgroundPrimary);
            let text = colors.get(Token::TextNormal);
            assert!(text.contrast(page) > 7.);
            for token in Token::ALL {
                if matches!(token.role(), Role::Surface | Role::Strong | Role::Track) {
                    assert!(colors.get(*token).is_solid(), "{token:?}");
                }
            }
        }
    }

    #[test]
    fn colors_follow_those_they_come_from() {
        let colors = resolve(true, &[("interactive-accent", "#ff0000")]);
        assert_eq!(colors.get(Token::LinkColor).to_string(), "#ff0000");
        assert_eq!(
            colors.get(Token::NavItemBackgroundActive).to_string(),
            "#ff000026"
        );
    }

    #[test]
    fn nothing_shows_through_a_surface() {
        let set = [
            ("background-primary", "#000000"),
            ("background-secondary", "#ffffff80"),
        ];
        let colors = resolve(true, &set);
        assert_eq!(
            colors.get(Token::BackgroundSecondary).to_string(),
            "#808080"
        );
        // Nothing lies below the page.
        let colors = resolve(true, &[("background-primary", "#00000000")]);
        assert_eq!(colors.get(Token::BackgroundPrimary).to_string(), "#1c1c1c");
    }

    #[test]
    fn replaces_what_cannot_be_seen() {
        let set = [
            ("background-primary", "#ffffff"),
            ("text-normal", "#fefefe"),
            ("text-muted", "#00000000"),
            ("background-modifier-border-hover", "#00000000"),
            ("background-secondary-alt", "#fefefe"),
            // Faint is fine.
            ("text-faint", "#bbbbbb"),
        ];
        let colors = resolve(false, &set);
        assert_eq!(colors.get(Token::TextNormal).to_string(), "#222222");
        assert_eq!(colors.get(Token::TextMuted).to_string(), "#222222b3");
        assert_eq!(colors.get(Token::TextFaint).to_string(), "#bbbbbb");
        let outline = colors.get(Token::BackgroundModifierBorderHover);
        assert_eq!(outline.to_string(), "#22222233");
        let track = colors.get(Token::BackgroundSecondaryAlt);
        assert_eq!(track.to_string(), "#eeeeee");
    }

    /// Whatever a theme sets, and what it leaves out, one can read and use it.
    #[test]
    fn what_a_theme_leaves_out_goes_with_what_it_sets() {
        let odd = [
            "#000000",
            "#222222",
            "#dadada",
            "#ffffff",
            "#808080",
            "#ff0000",
            "#00000000",
        ];
        for dark in [false, true] {
            for page in odd {
                for other in odd {
                    let set = [
                        ("background-primary", page),
                        ("background-secondary", other),
                        ("modal-background", other),
                        ("interactive-normal", other),
                        ("interactive-accent", other),
                        ("text-selection", other),
                    ];
                    let colors = resolve(dark, &set);
                    let case = format!("{page} {other} {dark}");
                    let contrast = |text: Token, below: Token| {
                        let below = colors.get(below).over(colors.get(Token::BackgroundPrimary));
                        colors.get(text).over(below).contrast(below)
                    };
                    for below in [
                        Token::BackgroundPrimary,
                        Token::BackgroundSecondary,
                        Token::ModalBackground,
                        Token::InteractiveNormal,
                        Token::CodeBackground,
                    ] {
                        assert!(
                            contrast(Token::TextNormal, below) >= 2.5,
                            "{case} {below:?}"
                        );
                    }
                    assert!(
                        contrast(Token::TextMuted, Token::BackgroundPrimary) >= 1.35,
                        "{case}"
                    );
                    assert!(
                        contrast(Token::TextNormal, Token::TextSelection) >= 1.5,
                        "{case}"
                    );
                    assert!(
                        contrast(Token::TextOnAccent, Token::InteractiveAccent) >= 2.5,
                        "{case}"
                    );
                    let button = contrast(Token::InteractiveAccent, Token::BackgroundPrimary);
                    assert!(button >= 1.15, "{case}");
                }
            }
        }
    }

    #[test]
    fn text_on_strong_colors_is_readable() {
        let set = [
            ("background-primary", "#1e1e2e"),
            ("interactive-accent", "#cba6f7"),
            ("text-on-accent", "#ffffff"),
            ("background-modifier-error", "#a00000"),
        ];
        let colors = resolve(true, &set);
        assert_eq!(colors.get(Token::TextOnAccent).to_string(), "#1e1e2e");
        assert_eq!(
            colors.on(Token::BackgroundModifierError),
            Color::WHITE,
            "the page's color isn't readable on dark red"
        );
    }
}
