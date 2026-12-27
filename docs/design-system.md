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
the tokens. People choose one theme, which is light or dark as the system is or as
they say. One that's only light or only dark always is. Those that come with
Posto are in `crates/posto-engine/themes`; `posto.json` sets every token.

**Importing.** The dialog searches Obsidian's list of community themes, or takes
any GitHub repository. An Obsidian theme is a stylesheet that can change all of
Obsidian. Posto takes from it what
[Obsidian's phone apps](https://docs.obsidian.md/themes/native-interface) take for
the parts of them that aren't a page: the variables, on the body. So an import
takes over a theme's colors, not its fonts, spacing or layout.

`theme::css` works out what the variables come down to, without a browser: which
rule wins, what refers to what, and colors that are computed or mixed. It starts
from `reader.css`, Obsidian's own values. These colors of the phone apps have no
use in Posto, which has no callouts and no colored highlights: `--callout-*` and
`--color-red` to `--color-purple`.

The stylesheet comes from the release that the theme's manifest names, as in
Obsidian, or else from the repository's files. Only the colors and the license are kept, in
the `themes` folder beside the settings.

`tests/theme_css.rs` holds `theme::css` to what Chromium says, which Obsidian runs
in. To add a case, put it in `scripts/golden/theme-css.mjs` and record it again.
When Obsidian changes its values, change `reader.css`.
