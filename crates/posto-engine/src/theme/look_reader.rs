//! Finds what a theme changes of each part of a page, by comparing it to the same
//! page without the theme. What only follows from the theme's colors isn't a
//! change, and what a theme leaves alone stays as Posto has it.

use super::css::dom::Dom;
use super::css::property::{Align as Aligned, Computed, LineHeight, LineStyle, Property, Side};
use super::css::Styles;
use super::look::{Align, Line, Look, Part, Style, MOST_FONTS};
use super::{Color, ColorSet, Token};
use std::collections::HashSet;

/// The size of text in Obsidian, unless a theme changes it.
const USUAL_SIZE: f64 = 16.;

pub(super) fn read<'a>(
    dom: &Dom,
    dark: bool,
    plain: &mut Styles<'a>,
    themed: &mut Styles<'a>,
    colors: &mut ColorSet,
) -> Look {
    let mut reader = Reader {
        dom,
        dark,
        text: 0,
        plain,
        themed,
        colors,
    };
    reader.text = reader.find("paragraph");
    reader.look()
}

struct Reader<'a, 'b> {
    dom: &'a Dom,
    dark: bool,
    /// The body of the page.
    text: usize,
    plain: &'a mut Styles<'b>,
    themed: &'a mut Styles<'b>,
    colors: &'a mut ColorSet,
}

impl Reader<'_, '_> {
    fn find(&self, name: &str) -> usize {
        self.dom.named(name).expect("the page has all of these")
    }

    /// A color that the theme gives a variable, or none at all.
    fn variable(&mut self, name: &str) -> Color {
        let body = self.find("body");
        let color = self.themed.color(body, name);
        color.unwrap_or(Color::rgba(0))
    }

    /// What a property has become, if it isn't what it was.
    fn changed(&mut self, node: usize, property: Property) -> Option<Computed> {
        let is = self.themed.get(node, property);
        (is != self.plain.get(node, property)).then_some(is)
    }

    fn color(&mut self, node: usize, property: Property) -> Color {
        match self.themed.get(node, property) {
            Computed::Color(color) => color,
            _ => Color::rgba(0),
        }
    }

    /// The color its text is seen in. Letters without any are there to show what's
    /// behind them, which Posto can't do.
    fn text_color(&mut self, node: usize) -> Color {
        match self.themed.get(node, Property::Fill) {
            Computed::Color(fill) if fill.alpha > 0 => fill,
            _ => self.color(node, Property::Color),
        }
    }

    /// The color of its text, if that isn't as `usual`.
    fn own_color(&mut self, node: usize, usual: Color) -> Option<Color> {
        Some(self.text_color(node)).filter(|color| *color != usual)
    }

    /// What's behind it, if that isn't as `usual`.
    fn background(&mut self, node: usize, usual: Color) -> Option<Color> {
        if self.themed.get(node, Property::BehindLetters) == Computed::Yes(true) {
            return None;
        }
        let color = self.color(node, Property::Background);
        let changed = color != usual && (color.alpha, usual.alpha) != (0, 0);
        changed.then_some(color)
    }

    fn number(&mut self, node: usize, property: Property) -> Option<f32> {
        match self.changed(node, property)? {
            Computed::Number(number) => Some(short(number)),
            _ => None,
        }
    }

    /// How round its corners are, if that has changed, for one that's usually this
    /// high.
    fn radius(&mut self, node: usize, height: f64) -> Option<f32> {
        match self.changed(node, Property::Radius)? {
            Computed::Number(radius) => Some(short(radius)),
            Computed::Share(share) => Some(short(share * height)),
            _ => None,
        }
    }

    /// A length in sizes of the page's text, if that has changed.
    fn length(&mut self, node: usize, property: Property) -> Option<f32> {
        let in_sizes = |styles: &mut Styles| match styles.get(node, property) {
            Computed::Number(number) => Some(short(number / styles.size(self.text).max(1.))),
            _ => None,
        };
        let is = in_sizes(self.themed)?;
        (Some(is) != in_sizes(self.plain)).then_some(is)
    }

    fn line_height(&mut self, node: usize) -> Option<f32> {
        let of = |styles: &mut Styles| match styles.get(node, Property::LineHeight) {
            Computed::LineHeight(LineHeight::Times(times)) => short(times),
            Computed::LineHeight(LineHeight::Fixed(height)) => {
                short(height / styles.size(node).max(1.))
            }
            _ => 0.,
        };
        let is = of(self.themed);
        (is != of(self.plain)).then_some(is)
    }

    fn italic(&mut self, node: usize) -> Option<bool> {
        match self.changed(node, Property::FontStyle)? {
            Computed::Italic(italic) => Some(italic),
            _ => None,
        }
    }

    fn families(&mut self, node: usize) -> Vec<String> {
        families(self.themed, node)
    }

    /// Its fonts, if they aren't those it would have without the theme.
    fn font(&mut self, node: usize) -> Vec<String> {
        let fonts = self.families(node);
        match fonts == families(self.plain, node) {
            true => Vec::new(),
            false => fonts,
        }
    }

    /// Its fonts, if they aren't those of the page.
    fn own_font(&mut self, node: usize) -> Vec<String> {
        let of_page = self.families(self.text);
        let fonts = self.families(node);
        match fonts == of_page {
            true => Vec::new(),
            false => fonts,
        }
    }

    /// The line on a side, if it isn't the usual one. `usual` is the color that
    /// one has with this theme.
    fn line(&mut self, node: usize, side: Side, usual: Color) -> Option<Line> {
        let color = self.color(node, Property::BorderColor(side));
        let of = |styles: &mut Styles| {
            let width = match styles.get(node, Property::BorderWidth(side)) {
                Computed::Number(width) => short(width),
                _ => 0.,
            };
            let style = styles.get(node, Property::BorderStyle(side));
            (width, style == Computed::Line(LineStyle::Dashed))
        };
        let (is, was) = (of(self.themed), of(self.plain));
        let recolored = is.0 > 0. && color != usual;
        (is != was || recolored).then_some(Line {
            width: is.0,
            dashed: is.1,
            color,
        })
    }

    /// What's around a part: its corners and lines.
    fn frame(&mut self, node: usize, usual: Color) -> Style {
        Style {
            radius: self.number(node, Property::Radius),
            top: self.line(node, Side::Top, usual),
            right: self.line(node, Side::Right, usual),
            bottom: self.line(node, Side::Bottom, usual),
            left: self.line(node, Side::Left, usual),
            ..Style::default()
        }
    }

    /// Has a token follow what a theme makes of an element, for themes that change
    /// that and not its variable.
    fn follow(&mut self, token: Token, usual: Color, is: Color) {
        if is != usual && is.alpha > 0 {
            self.colors.insert(token.key().to_string(), is.to_string());
        }
    }

    fn look(&mut self) -> Look {
        let mut look = Look::default();
        let body = self.find("body");
        let interface = Style {
            font: self.font(body),
            ..Style::default()
        };
        look.set(Part::Interface, interface);
        look.set(Part::Page, self.page());
        for (part, style) in Part::HEADINGS.into_iter().zip(self.headings()) {
            look.set(part, style);
        }
        self.words(&mut look);
        self.blocks(&mut look);
        self.table(&mut look);
        self.controls(&mut look);
        look
    }

    fn page(&mut self) -> Style {
        let (text, column) = (self.text, self.find("text"));
        let normal = self.variable("text-normal");
        let size = self.number(text, Property::FontSize);
        Style {
            color: self.own_color(text, normal),
            font: self.font(text),
            size: size.map(|size| short(f64::from(size) / USUAL_SIZE)),
            weight: self.number(text, Property::FontWeight),
            line_height: self.line_height(text),
            gap: self.length(text, Property::Margin(Side::Bottom)),
            width: self.length(column, Property::MaxWidth),
            ..Style::default()
        }
    }

    fn headings(&mut self) -> [Style; 6] {
        const TOKENS: [Token; 6] = [
            Token::H1Color,
            Token::H2Color,
            Token::H3Color,
            Token::H4Color,
            Token::H5Color,
            Token::H6Color,
        ];
        let nodes = [1, 2, 3, 4, 5, 6].map(|level| self.find(&format!("h{level}")));
        let normal = self.variable("text-normal");
        let mut styles = nodes.map(|node| {
            let color = self.text_color(node);
            let background = self.background(node, Color::rgba(0));
            let align = match self.changed(node, Property::TextAlign) {
                Some(Computed::Align(align)) => Some(aligned(align)),
                _ => None,
            };
            Style {
                font: self.own_font(node),
                size: self.length(node, Property::FontSize),
                weight: self.number(node, Property::FontWeight),
                line_height: self.line_height(node),
                italic: self.italic(node),
                align,
                // The two go together, whatever the page is like.
                color: background.map(|_| color),
                background,
                gap: self.length(node, Property::Margin(Side::Top)),
                ..self.frame(node, color)
            }
        });
        for (token, node) in TOKENS.into_iter().zip(nodes) {
            let color = self.text_color(node);
            let set = self.colors.get(token.key());
            let usual = set.and_then(|set| Color::parse(set)).unwrap_or(normal);
            self.follow(token, usual, color);
        }
        // These go together. With only some of a theme's, one heading could be
        // larger than that above it.
        if styles.iter().any(|style| style.size.is_some()) {
            for (style, node) in styles.iter_mut().zip(nodes) {
                let size = self.themed.size(node) / self.themed.size(self.text).max(1.);
                style.size = Some(short(size));
            }
        }
        if styles.iter().any(|style| style.weight.is_some()) {
            for (style, node) in styles.iter_mut().zip(nodes) {
                if let Computed::Number(weight) = self.themed.get(node, Property::FontWeight) {
                    style.weight = Some(short(weight));
                }
            }
        }
        styles
    }

    /// What's within text.
    fn words(&mut self, look: &mut Look) {
        let around = self.text_color(self.text);
        let bold = self.find("bold");
        let style = Style {
            color: self.own_color(bold, around),
            font: self.own_font(bold),
            weight: self.number(bold, Property::FontWeight),
            ..Style::default()
        };
        look.set(Part::Bold, style);

        let italic = self.find("italic");
        let style = Style {
            color: self.own_color(italic, around),
            font: self.own_font(italic),
            italic: self.italic(italic),
            ..Style::default()
        };
        look.set(Part::Italic, style);

        let link = self.find("link");
        let (usual, is) = (self.variable("text-accent"), self.text_color(link));
        self.follow(Token::LinkColor, usual, is);
        let underline = match self.changed(link, Property::Decoration) {
            Some(Computed::Decoration(line)) => Some(line.underline),
            _ => None,
        };
        let style = Style {
            underline,
            font: self.own_font(link),
            italic: self.italic(link),
            weight: self.number(link, Property::FontWeight),
            ..Style::default()
        };
        look.set(Part::Link, style);

        let code = self.find("code");
        let below = self.variable("code-background");
        let border = self.variable("background-modifier-border");
        let style = Style {
            // Without this, Posto has it in the color of the text around it.
            color: self.own_color(code, around),
            background: self.background(code, below),
            font: self.font(code),
            size: self.length(code, Property::FontSize),
            ..self.frame(code, border)
        };
        look.set(Part::Code, style);

        let item = self.find("item");
        let faint = self.variable("text-faint");
        let marker = self.themed.color(item, "list-marker-color");
        let style = Style {
            color: marker.filter(|color| *color != faint),
            ..Style::default()
        };
        look.set(Part::Marker, style);

        let task = self.find("done-task");
        let muted = self.variable("text-muted");
        let style = Style {
            color: self.own_color(task, muted),
            ..Style::default()
        };
        look.set(Part::DoneTask, style);
    }

    fn blocks(&mut self, look: &mut Look) {
        let border = self.variable("background-modifier-border");
        let accent = self.variable("interactive-accent");
        let (block, code) = (self.find("code-block"), self.find("code-block-text"));
        let (color, below) = (
            self.variable("code-normal"),
            self.variable("code-background"),
        );
        let style = Style {
            color: self.own_color(code, color),
            background: self.background(block, below),
            font: self.font(code),
            size: self.length(code, Property::FontSize),
            line_height: self.line_height(code),
            ..self.frame(block, border)
        };
        look.set(Part::CodeBlock, style);

        let (quote, text) = (self.find("quote"), self.find("quote-text"));
        let around = self.text_color(self.text);
        let mut style = Style {
            color: self.own_color(text, around),
            background: self.background(quote, Color::rgba(0)),
            size: self.length(text, Property::FontSize),
            italic: self.italic(text),
            ..self.frame(quote, accent)
        };
        // Its text is as large as the page's.
        if style.size == Some(1.) {
            style.size = None;
        }
        look.set(Part::Quote, style);

        let rule = self.find("rule");
        let mut style = Style {
            top: self.line(rule, Side::Top, border),
            ..Style::default()
        };
        // A line may as well be an element without height, or with a color of
        // its own.
        if style.top.is_some_and(|line| line.width == 0.) {
            let filled = self.background(rule, Color::rgba(0));
            style.top = match (filled, self.line(rule, Side::Bottom, border)) {
                (Some(color), _) => Some(Line {
                    width: 1.,
                    dashed: false,
                    color,
                }),
                (None, line) => line,
            };
        }
        look.set(Part::Rule, style);

        let image = self.find("image");
        look.set(Part::Image, self.frame(image, border));
    }

    fn table(&mut self, look: &mut Look) {
        let border = self.variable("background-modifier-border");
        let (table, cell) = (self.find("table"), self.find("cell"));
        let around = self.frame(table, border);
        let style = Style {
            radius: around.radius,
            top: around.top,
            left: around.left,
            right: self.line(cell, Side::Right, border),
            bottom: self.line(cell, Side::Bottom, border),
            ..Style::default()
        };
        look.set(Part::Table, style);

        let group = self.find("header-group");
        let (row, cell) = (self.find("header-row"), self.find("header-cell"));
        let normal = self.variable("text-normal");
        let style = Style {
            color: self.own_color(cell, normal),
            background: self.row_background(&[cell, row, group, table]),
            weight: self.number(cell, Property::FontWeight),
            bottom: self.line(cell, Side::Bottom, border),
            ..Style::default()
        };
        look.set(Part::TableHeader, style);

        let rows = self.find("row-group");
        for (part, row, cell) in [
            (Part::TableRow, "first-row", "cell"),
            (Part::TableRowAlt, "second-row", "second-cell"),
        ] {
            let (row, cell) = (self.find(row), self.find(cell));
            let style = Style {
                background: self.row_background(&[cell, row, rows, table]),
                ..Style::default()
            };
            look.set(part, style);
        }
    }

    /// What's behind a row: the first color there is, from the innermost out.
    fn row_background(&mut self, layers: &[usize]) -> Option<Color> {
        let none = Color::rgba(0);
        let mut layers = layers.iter();
        layers.find_map(|layer| self.background(*layer, none))
    }

    fn controls(&mut self, look: &mut Look) {
        let normal = self.variable("text-normal");
        let border = self.variable("background-modifier-border");
        // Obsidian has these like the page or like a raised surface, and has no
        // other variable for that.
        let raised = |light: &'static str, dark: &'static str| match self.dark {
            true => dark,
            false => light,
        };
        let raised_button = raised("color-base-00", "color-base-30");
        let raised_input = raised("color-base-00", "color-base-25");

        let button = self.find("button");
        let (below, usual) = (
            self.variable("interactive-normal"),
            self.variable(raised_button),
        );
        let is = self.color(button, Property::Background);
        self.follow(Token::InteractiveNormal, below, is);
        let style = Style {
            color: self.own_color(button, normal),
            background: self.background(button, usual),
            radius: self.radius(button, 30.),
            ..Style::default()
        };
        look.set(Part::Button, style);

        let button = self.find("main-button");
        let (color, accent) = (
            self.variable("text-on-accent"),
            self.variable("interactive-accent"),
        );
        let style = Style {
            color: self.own_color(button, color),
            background: self.background(button, accent),
            ..Style::default()
        };
        look.set(Part::MainButton, style);

        let checkbox = self.find("checkbox");
        let style = Style {
            background: self.background(checkbox, accent),
            radius: self.radius(checkbox, 16.),
            ..Style::default()
        };
        look.set(Part::Checkbox, style);

        let input = self.find("input");
        let usual = self.variable(raised_input);
        let style = Style {
            color: self.own_color(input, normal),
            background: self.background(input, usual),
            radius: self.radius(input, 30.),
            bottom: self.line(input, Side::Bottom, border),
            ..Style::default()
        };
        look.set(Part::Input, style);

        let (row, idle) = (self.find("open-row"), self.find("row"));
        for (token, property) in [
            (Token::NavItemBackgroundActive, Property::Background),
            (Token::NavItemColorActive, Property::Color),
        ] {
            let usual = self.variable(token.key());
            // Without a variable for it, the text is as that of any row.
            let usual = match property {
                Property::Color if usual.alpha == 0 => self.text_color(idle),
                _ => usual,
            };
            let is = match property {
                Property::Color => self.text_color(row),
                _ => self.color(row, property),
            };
            self.follow(token, usual, is);
        }

        // Posto's dialogs are as its page, so this is for what a menu is like.
        let (dialog, menu) = (self.find("dialog"), self.find("menu"));
        for (node, usual) in [(dialog, "modal-background"), (menu, "background-secondary")] {
            let usual = self.variable(usual);
            let is = self.color(node, Property::Background);
            self.follow(Token::ModalBackground, usual, is);
        }
        for (part, node, height) in [
            (Part::Row, idle, 28.),
            (Part::Menu, menu, 100.),
            (Part::Dialog, dialog, 300.),
        ] {
            let style = Style {
                radius: self.radius(node, height),
                ..Style::default()
            };
            look.set(part, style);
        }
    }
}

/// As many digits as matter.
fn short(number: f64) -> f32 {
    // One that has no end couldn't be kept.
    let number = if number.is_nan() { 0. } else { number };
    ((number.clamp(-9999., 9999.) * 1000.).round() / 1000.) as f32
}

fn aligned(align: Aligned) -> Align {
    match align {
        Aligned::Left => Align::Left,
        Aligned::Center => Align::Center,
        Aligned::Right => Align::Right,
    }
}

/// Its fonts without the placeholders that Obsidian has for what isn't chosen.
fn families(styles: &mut Styles, node: usize) -> Vec<String> {
    match styles.get(node, Property::FontFamily) {
        Computed::Families(families) => {
            let mut families = families;
            families.retain(|family| !family.is_empty() && family != "??");
            let mut seen = HashSet::new();
            families.retain(|family| seen.insert(family.to_lowercase()));
            families.truncate(MOST_FONTS);
            families
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::reader::{read_theme, Sides};
    use super::super::ThemeFile;
    use super::*;

    fn theme(css: &str) -> ThemeFile {
        let sides = Sides {
            light: true,
            dark: true,
        };
        read_theme(css, sides, "a/b", "B", "A")
    }

    fn style(css: &str, part: Part) -> Style {
        theme(css).light_look.get(part).clone()
    }

    #[test]
    fn a_theme_with_only_colors_changes_nothing_else() {
        let css = "body { --accent-h: 20; --blockquote-border-color: var(--interactive-accent) }
            .theme-light { --background-primary: #fafafa; --text-normal: #333;
                --background-modifier-border: #ccc }";
        let theme = theme(css);
        assert!(theme.light_look.is_empty(), "{:?}", theme.light_look);
        assert!(theme.dark_look.is_empty(), "{:?}", theme.dark_look);
        assert_eq!(theme.light.unwrap()["background-primary"], "#fafafa");
    }

    #[test]
    fn reads_the_text_of_a_page() {
        let css = "body { --font-text-theme: 'A B', serif; --font-text-size: 18px;
                --line-height-normal: 1.7; --file-line-width: 45rem; --p-spacing: 9px }
            strong { color: red }";
        let page = style(css, Part::Page);
        assert_eq!(page.font, ["A B", "serif", "sans-serif"]);
        assert_eq!((page.size, page.line_height), (Some(1.125), Some(1.7)));
        assert_eq!((page.width, page.gap), (Some(40.), Some(0.5)));
        assert_eq!(style(css, Part::Bold).color, Some(Color::rgba(0xff0000ff)));
        // Headings have the page's font, and their size goes along with its. In
        // Obsidian, the space before them depends on that between paragraphs.
        let only_gap = Style {
            gap: Some(1.25),
            ..Style::default()
        };
        assert_eq!(style(css, Part::H1), only_gap);
    }

    #[test]
    fn removes_what_a_theme_removes() {
        let css = ".markdown-rendered code { background: none }
            body { --blockquote-border-color: red }
            .markdown-rendered blockquote { border-left: 1e40px solid red }";
        let theme = theme(css);
        // It has to survive being kept.
        let text = serde_json::to_string(&theme).unwrap();
        let theme: ThemeFile = serde_json::from_str(&text).unwrap();
        let colors = theme.colors(false).unwrap();
        let look = theme.look(false, &colors);
        let code = look.get(Part::Code).background.unwrap();
        assert_eq!(code.alpha, 0);
        assert_eq!(look.get(Part::Quote).left.unwrap().width, 8.);
    }

    #[test]
    fn colors_of_a_filled_heading_go_together() {
        let css = ".markdown-rendered h1 { background: #5b21b6; color: #ffffff }
            .markdown-rendered h2 { background: red; background-clip: text; color: #800000 }";
        let theme = theme(css);
        let colors = theme.colors(false).unwrap();
        let look = theme.look(false, &colors);
        let white = Some(Color::rgba(0xffffffff));
        assert_eq!(look.get(Part::H1).color, white);
        assert!(look.get(Part::H1).background.is_some());
        assert_eq!(look.get(Part::H2).background, None);
        assert_eq!(theme.light.unwrap()["h2-color"], "#800000");
    }

    #[test]
    fn headings_change_together() {
        let css = ".markdown-rendered h2 { font-size: 2em; font-family: X; text-align: center;
                border-bottom: 2px dotted #abc }";
        let (h1, h2) = (style(css, Part::H1), style(css, Part::H2));
        assert_eq!((h1.size, h2.size), (Some(1.618), Some(2.)));
        assert_eq!((h1.weight, h2.weight), (None, None), "{css}");
        assert!(h1.font.is_empty() && h2.font == ["X"]);
        assert_eq!((h1.align, h2.align), (None, Some(Align::Center)));
        let line = Line {
            width: 2.,
            dashed: true,
            color: Color::rgba(0xaabbccff),
        };
        assert_eq!((h1.bottom, h2.bottom), (None, Some(line)));
    }

    #[test]
    fn colors_of_elements_reach_the_colors_there_are() {
        let css =
            ".markdown-rendered h3 { color: #123456 } button { background: #654321 !important }
            .external-link { color: #abcdef }";
        let colors = theme(css).light.unwrap();
        assert_eq!(colors["h3-color"], "#123456");
        assert_eq!(colors["interactive-normal"], "#654321");
        assert_eq!(colors["link-color"], "#abcdef");
    }

    #[test]
    fn reads_what_letters_are_filled_with() {
        let css = ".external-link { color: red; -webkit-text-fill-color: #123456;
                font-style: italic; font-family: X }
            em { color: #654321; -webkit-text-fill-color: transparent }
            blockquote { -webkit-text-fill-color: #abcdef }
            strong { -webkit-text-fill-color: currentcolor; color: #111111 }";
        let theme = theme(css);
        assert_eq!(theme.light.as_ref().unwrap()["link-color"], "#123456");
        let link = theme.light_look.get(Part::Link);
        assert_eq!(
            (link.italic, &link.font[..]),
            (Some(true), &["X".into()][..])
        );
        let color = |part| theme.light_look.get(part).color;
        assert_eq!(color(Part::Italic), Some(Color::rgba(0x654321ff)));
        assert_eq!(color(Part::Quote), Some(Color::rgba(0xabcdefff)));
        assert_eq!(color(Part::Bold), Some(Color::rgba(0x111111ff)));
    }

    #[test]
    fn reads_boxes_and_lines() {
        let css = ".markdown-rendered blockquote { border-left: none; background: #eee;
                border-radius: 8px } blockquote p { font-style: italic }
            hr { border: none !important; background: #f00 }
            tr:nth-child(even) { background-color: #ddd !important }
            body { --button-radius: 99px; --table-column-first-border-width: 0 }";
        let quote = style(css, Part::Quote);
        assert_eq!(quote.left.unwrap().width, 0.);
        assert_eq!(quote.background, Some(Color::rgba(0xeeeeeeff)));
        assert_eq!((quote.radius, quote.italic), (Some(8.), Some(true)));
        let rule = style(css, Part::Rule).top.unwrap();
        assert_eq!((rule.width, rule.color), (1., Color::rgba(0xff0000ff)));
        let row = |part| style(css, part).background;
        assert_eq!(row(Part::TableRow), None);
        assert_eq!(row(Part::TableRowAlt), Some(Color::rgba(0xddddddff)));
        assert_eq!(style(css, Part::Button).radius, Some(99.));
    }

    #[test]
    fn reads_controls() {
        let css = "body { --background-modifier-form-field: #eee; --interactive-normal: #ddd;
                --menu-background: #fafafa; --input-radius: 0 }
            button.mod-cta { background: #00f; color: #ff0 }
            input[type='checkbox'] { border-radius: 50% }";
        let theme = theme(css);
        let style = |part| theme.light_look.get(part);
        let background = |part| style(part).background;
        assert_eq!(background(Part::Input), Some(Color::rgba(0xeeeeeeff)));
        assert_eq!(background(Part::Button), Some(Color::rgba(0xddddddff)));
        assert_eq!(background(Part::MainButton), Some(Color::rgba(0x0000ffff)));
        assert_eq!(style(Part::MainButton).color, Some(Color::rgba(0xffff00ff)));
        assert_eq!(style(Part::Button).radius, Some(0.));
        assert_eq!(style(Part::Checkbox).radius, Some(9999.));
        assert_eq!(theme.light.as_ref().unwrap()["modal-background"], "#fafafa");
        let css = "body { --checkbox-radius: 25% } thead { background: #eee }
            .nav-file-title.is-active { color: #ff0000 }";
        let theme = self::theme(css);
        assert_eq!(theme.light_look.get(Part::Checkbox).radius, Some(4.));
        let header = theme.light_look.get(Part::TableHeader).background;
        assert_eq!(header, Some(Color::rgba(0xeeeeeeff)));
        assert_eq!(theme.light.unwrap()["nav-item-color-active"], "#ff0000");
    }
}
