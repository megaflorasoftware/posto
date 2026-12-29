# Design system

What the desktop app looks like comes from four places:

- **Colors** are tokens, which a theme sets. `crates/posto-engine/src/theme/token.rs`
  has all of them and says what each is for.
- **The look** is what else a theme can change: fonts, corners, and how each part of
  a page is written and framed. `look.rs` beside the tokens has it.
- **Sizes** of text in the interface are named and always the same.
- **Shared controls** in `crates/posto/src/ui` put those together.

`theme::usage` is a test that fails on a color or a size that isn't one of these.

## Colors

```rust
use crate::theme::{ActiveColors as _, Token};

div()
    .bg(cx.color(Token::BackgroundPrimary))
    .text_color(cx.color(Token::TextMuted))
```

A token is a CSS variable that
[Obsidian documents](https://docs.obsidian.md/Reference/CSS+variables/CSS+variables)
for its themes, with the same name and purpose: `Token::TextMuted` is
`--text-muted`. That's why an Obsidian theme works in Posto. Don't make up a
token that Obsidian doesn't have, because no theme would set it.

| For                                           | Token                                                  |
| --------------------------------------------- | ------------------------------------------------------ |
| The page, cards                               | `BackgroundPrimary`                                    |
| A pane's toolbar, the place of an image       | `BackgroundPrimaryAlt`                                 |
| The window's header, sidebars                 | `BackgroundSecondary`                                  |
| Menus and popovers                            | `ModalBackground`                                      |
| Labels and buttons on a picture               | `BackgroundModifierMessage`                            |
| Under the pointer                             | `BackgroundModifierHover`                              |
| Turned on, chosen, about to take a drop       | `BackgroundModifierActiveHover`                        |
| The open row of a list                        | `ui::RowStates`, `ui::row_muted`                       |
| Lines between panes, around cards             | `BackgroundModifierBorder`                             |
| Around a control, and with the keyboard on it | `BackgroundModifierBorderHover`, `…Focus`              |
| The main button, a drop's border              | `InteractiveAccent`                                    |
| Text                                          | `TextNormal`, `TextMuted`, `TextFaint`                 |
| Links, buttons that are on                    | `TextAccent`                                           |
| How something went                            | `TextSuccess`, `TextWarning`, `TextError`              |
| A red or green button                         | `BackgroundModifierError`, `BackgroundModifierSuccess` |

Text on a strong color is `cx.color_on(token)`, which stays readable whatever the
theme. Don't fade a color with `opacity` to get another shade: use the token for
that. Fading a whole element, as for something that's turned off, is fine.

A theme doesn't have to set every color. Each token says what it falls back to,
and a color that couldn't be seen, such as text as light as the page, falls back
as well.

gpui-kit's components have their own names for colors. `theme/kit.rs` says which
token each gets. The previews of Google, X and Facebook in `seo` have the colors
of those sites.

## Sizes and corners

| For                                        | Name                  |
| ------------------------------------------ | --------------------- |
| Corners of badges and small buttons        | `cx.radius_small()`   |
| Corners of controls and of boxes like them | `cx.radius()`         |
| Corners of rows to choose from             | `cx.radius_row()`     |
| Corners of panes, cards, menus and dialogs | `cx.radius_large()`   |
| Details, labels of sections                | `text_xs`             |
| Rows, descriptions, most of the interface  | `text_sm`             |
| Text to read                               | `text_base`           |
| Titles                                     | `text_lg`, `text_2xl` |

A theme can make corners square or rounder, up to where they'd cut into what's in
them.

## Buttons and text fields

A button that isn't the main one is a plain `Button::new`, without `.outline()`,
which would keep the theme's own button colors from showing. A text field with a
box around it gets `.themed(cx)` from `ui::ThemedField`, because the kit has no
color of its own for what's behind it.

## The body of a page

`theme/page.rs` in posto-engine has Posto's own sizes, gaps and lines, for desktops
and for phones, and what a theme makes of them. `rich_text/look.rs` turns that into
GPUI's styles: `cx.look(Part::Quote)` is what the theme changes of quotes, and
`cx.font(Part::H1)` its font for the largest headings. Everything in there is
optional. Where a theme says nothing, the page is as Posto has it.

## On iOS

The iOS app has the same themes, kept in the same form and installed from the same
list: `posto_engine::mobile` gives it the colors, the page's look and the fonts, all
worked out. `ThemeStore` in `apps/ios` loads them. Lists and forms are a `ThemedList`
or a `ThemedForm`, and the page is drawn by its `PageStyle`.

Posto's own theme leaves an iPhone in the system's colors. What a theme says of the
interface's font, and of buttons, fields and menus, isn't used there, as those are
the system's.

## Themes

A theme is a `ThemeFile`: colors for light, for dark or for both, by the names of
the tokens, and a `Look` for each. People choose one theme, which is light or dark as the system is or as
they say. One that's only light or only dark always is. Those that come with
Posto are in `crates/posto-engine/themes`; `posto.json` sets every token.

**Installing.** The dialog searches Obsidian's list of community themes, or takes
any GitHub repository. An Obsidian theme is a stylesheet that can change all of
Obsidian, which is a web page. Posto isn't one, so it works out what the stylesheet
comes down to, without a browser, and keeps that. `theme::css` does that: which rule
wins, what refers to what, what's inherited, and colors and sizes that are computed.

- **Colors** are what the variables are on the body, as
  [Obsidian's phone apps](https://docs.obsidian.md/themes/native-interface) take
  them. If a theme colors an element without its variable, as in
  `h1 { color: red }`, the token follows the element.
- **The look** comes from trying the stylesheet on `reader.page`, which has the
  elements of Obsidian that Posto has something like. `look_reader.rs` compares each
  to what it is without the theme, in `reader.css`, and keeps what's different.
- **Fonts** are the first of those a theme names that's installed, or that's packed
  in the stylesheet. Packed ones are unpacked to TrueType and get a name of their
  own, in `theme/packed.rs`. Fonts from elsewhere on the web aren't fetched.

What can't be read or would break the app is left out, in `Style::sound` and in the
tokens' roles.

Some of what themes do has no counterpart in Posto: what's only in Obsidian, such as
its tabs, callouts, special checkboxes and the options of its Style Settings plugin,
and what GPUI can't draw, such as gradients behind text, decorations with
`::before`, capitals by style and the space between letters. A font that can have
any weight only has the one it starts with.

The stylesheet comes from the release that the theme's manifest names, as in
Obsidian, or else from the repository's files. What's kept of it is in the
`themes` folder beside the settings: what it comes down to, its license, and its
fonts in a folder of their own.

`tests/theme_css.rs` holds `theme::css` to what Chromium says, which Obsidian runs
in. To add a case, put it in `scripts/golden/theme-css.mjs` and record it again.
When Obsidian changes its values or elements, change `reader.css` and
`reader.page`.
