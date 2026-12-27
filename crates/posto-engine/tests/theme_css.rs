//! Holds `theme::css` to what Chromium says, as `scripts/golden/theme-css.mjs`
//! recorded it.

use posto_engine::theme::css::dom::Dom;
use posto_engine::theme::css::property::{Align, Computed, LineHeight, Property, Side};
use posto_engine::theme::css::Sheets;
use posto_engine::theme::{reader, Color};
use serde::Deserialize;

#[derive(Deserialize)]
struct Case {
    css: String,
    /// Red, green, blue and opacity, up to 255.
    color: Option<[u8; 4]>,
}

/// A browser's canvas rounds colors that are see-through once more, the more so
/// the less there is of them.
fn alike(one: [u8; 4], other: [u8; 4]) -> bool {
    let [one, other] = [one, other].map(|color| color.map(i32::from));
    let rounding = 1 + 255 / one[3].max(1);
    let near = |part: usize| (one[part] - other[part]).abs() <= rounding;
    let invisible = one[3] == 0 && other[3] == 0;
    invisible || (one[3] - other[3]).abs() <= 1 && (0..3).all(near)
}

#[test]
fn reads_what_chromium_reads() {
    let cases: Vec<Case> = serde_json::from_str(include_str!("golden/theme_css.json")).unwrap();
    assert!(cases.len() > 100);
    let dom = Dom::read("html\n  head\n  body.theme-dark");
    let mut wrong = Vec::new();
    for Case { css, color } in cases {
        let mut styles = Sheets::new(&[&css]).on(&dom, true);
        let read = styles.color(2, "x");
        let read = read.map(|color| [color.red, color.green, color.blue, color.alpha]);
        let same = match (read, color) {
            (Some(read), Some(color)) => alike(read, color),
            (read, color) => read == color,
        };
        if !same {
            wrong.push(format!("{css}\n  Chromium {color:?}, Posto {read:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[derive(Deserialize)]
struct ElementCase {
    css: String,
    /// Its name in the sample page.
    element: String,
    property: String,
    value: String,
}

fn property(name: &str) -> Property {
    match name {
        "color" => Property::Color,
        "-webkit-text-fill-color" => Property::Fill,
        "background-color" => Property::Background,
        "font-family" => Property::FontFamily,
        "font-size" => Property::FontSize,
        "font-weight" => Property::FontWeight,
        "font-style" => Property::FontStyle,
        "line-height" => Property::LineHeight,
        "text-align" => Property::TextAlign,
        "text-decoration-line" => Property::Decoration,
        "border-top-left-radius" => Property::Radius,
        "border-top-width" => Property::BorderWidth(Side::Top),
        "border-top-color" => Property::BorderColor(Side::Top),
        "border-bottom-width" => Property::BorderWidth(Side::Bottom),
        "border-bottom-color" => Property::BorderColor(Side::Bottom),
        "border-left-width" => Property::BorderWidth(Side::Left),
        "border-left-color" => Property::BorderColor(Side::Left),
        "padding-left" => Property::Padding(Side::Left),
        "margin-top" => Property::Margin(Side::Top),
        "margin-bottom" => Property::Margin(Side::Bottom),
        "max-width" => Property::MaxWidth,
        name => panic!("{name}"),
    }
}

#[test]
fn makes_of_elements_what_chromium_makes() {
    let cases: Vec<ElementCase> =
        serde_json::from_str(include_str!("golden/theme_elements.json")).unwrap();
    assert!(cases.len() > 60);
    let base = include_str!("../src/theme/reader.css");
    let dom = reader::page(true);
    let mut wrong = Vec::new();
    for case in cases {
        let mut styles = Sheets::new(&[base, &case.css]).on(&dom, true);
        let node = dom.named(&case.element).unwrap();
        let read = match styles.get(node, property(&case.property)) {
            Computed::TextColor => styles.get(node, Property::Color),
            read => read,
        };
        let value = case.value.as_str();
        let is = |number: f64| {
            let pixels = value.trim_end_matches("px").parse::<f64>();
            pixels.is_ok_and(|pixels| (pixels - number).abs() < 0.05)
        };
        let same = match &read {
            Computed::Color(color) => {
                let parts = |color: Color| [color.red, color.green, color.blue, color.alpha];
                alike(parts(*color), parts(Color::parse(value).unwrap()))
            }
            Computed::Families(families) => {
                let names: Vec<_> = value
                    .split(", ")
                    .map(|name| name.trim_matches('"'))
                    .collect();
                *families == names
            }
            Computed::Number(number) => is(*number),
            Computed::Italic(italic) => *italic == (value == "italic"),
            Computed::LineHeight(LineHeight::Fixed(height)) => is(*height),
            Computed::LineHeight(LineHeight::Times(times)) => is(times * styles.size(node)),
            Computed::Align(align) => (*align == Align::Center) == (value == "center"),
            Computed::Share(_) | Computed::Yes(_) => false,
            Computed::Decoration(line) => line.underline == (value == "underline"),
            Computed::Line(_) | Computed::Unlimited | Computed::TextColor => value == "none",
        };
        if !same {
            wrong.push(format!(
                "{}\n  {} {}: Chromium {value}, Posto {read:?}",
                case.css, case.element, case.property
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
