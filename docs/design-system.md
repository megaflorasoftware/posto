# Design system

What the desktop app looks like comes from three places:

- **Colors** are tokens, which a theme sets. `crates/posto-engine/src/theme/token.rs`
  has all of them and says what each is for.
- **Sizes** of corners and text are named and always the same.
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

## Sizes

| For                                           | Name                  |
| --------------------------------------------- | --------------------- |
| Corners of badges, small buttons and pictures | `RADIUS_SMALL`        |
| Corners of controls and rows                  | `RADIUS`              |
| Corners of panes, cards, menus and dialogs    | `RADIUS_LARGE`        |
| Details, labels of sections                   | `text_xs`             |
| Rows, descriptions, most of the interface     | `text_sm`             |
| Text to read                                  | `text_base`           |
| Titles                                        | `text_lg`, `text_2xl` |

The body of a page has its own sizes, in `rich_text/document.rs`.

## Themes

A theme is a `ThemeFile`: colors for light, for dark or for both, by the names of
the tokens. People choose one theme for light and one for dark. Those that come
with Posto are in `crates/posto-engine/themes`; `posto.json` sets every token.

**Importing.** The dialog searches Obsidian's list of community themes, or takes
any GitHub repository. An Obsidian theme is a stylesheet whose variables refer to
each other and are computed, so only a browser can say what they come down to.
`preview::ask_page` puts it in a page that's never shown, on top of Obsidian's
documented defaults (`reader.css`), and `reader.js` reads the tokens back. The
page can't load anything. Only the resulting colors are kept, in the `themes`
folder beside the settings, and none of the stylesheet.

An import takes over a theme's colors, not its fonts, spacing or layout.
