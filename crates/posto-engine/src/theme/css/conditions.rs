//! Which of the rules for some browsers and screens count. Posto is as a desktop
//! browser with a window of ordinary size.

use super::lexer::{end_of, inside, parts, trim, Piece};

const WIDTH: f64 = 1280.;
const HEIGHT: f64 = 800.;
const DOTS: f64 = 1.;

pub fn media(query: &[Piece], dark: bool) -> bool {
    query.is_empty()
        || parts(query, ',')
            .into_iter()
            .any(|query| media_query(query, dark).unwrap_or(false))
}

/// `None` if it's about something that isn't known, which is neither true nor
/// not: a rule for that never counts, however it's asked.
fn media_query(query: &[Piece], dark: bool) -> Option<bool> {
    let test = |test: &[Piece]| media_test(test, dark);
    let word = |piece: Option<&Piece>| match piece {
        Some(Piece::Ident(word)) => Some(word.to_ascii_lowercase()),
        _ => None,
    };
    let after = |pieces: &[Piece]| pieces.iter().skip(1).cloned().collect::<Vec<_>>();
    let Some(first) = word(query.first()) else {
        return combined(query, &test, 0);
    };
    // `not` and `only` before a kind of screen are about all of the query.
    let rest = after(query);
    let (negate, kind, rest) = match first.as_str() {
        "not" | "only" => match word(trim(&rest).first()) {
            Some(kind) => (first == "not", kind, after(trim(&rest))),
            None => return combined(query, &test, 0),
        },
        _ => (false, first, rest),
    };
    let on_screen = matches!(kind.as_str(), "all" | "screen");
    let holds = match trim(&rest) {
        [] => Some(on_screen),
        [Piece::Ident(and), conditions @ ..] if and.eq_ignore_ascii_case("and") => {
            all_of([Some(on_screen), combined(conditions, &test, 0)])
        }
        _ => return None,
    };
    holds.map(|holds| holds != negate)
}

/// Browsers know nearly everything that themes ask about.
pub fn supports(condition: &[Piece]) -> bool {
    combined(condition, &supports_test, 0).unwrap_or(false)
}

fn all_of(tests: [Option<bool>; 2]) -> Option<bool> {
    match tests {
        [Some(false), _] | [_, Some(false)] => Some(false),
        [Some(true), Some(true)] => Some(true),
        _ => None,
    }
}

/// Goes through `not`, `and` and `or`. `None` if it depends on what isn't known,
/// or can't be read.
fn combined(
    pieces: &[Piece],
    test: &dyn Fn(&[Piece]) -> Option<bool>,
    depth: usize,
) -> Option<bool> {
    if depth > 24 {
        return None;
    }
    let mut result: Option<Option<bool>> = None;
    let (mut negate, mut either) = (false, false);
    let mut at = 0;
    while at < pieces.len() {
        let end = end_of(pieces, at);
        let found = match &pieces[at] {
            Piece::Space => {
                at = end;
                continue;
            }
            Piece::Ident(word) => {
                match word.to_ascii_lowercase().as_str() {
                    "not" => negate = !negate,
                    "and" => either = false,
                    "or" => either = true,
                    _ => return None,
                }
                at = end;
                continue;
            }
            Piece::Symbol('(') => {
                let content = inside(pieces, at);
                let nested = match content.first() {
                    Some(Piece::Symbol('(') | Piece::Function(_)) => true,
                    Some(Piece::Ident(word)) => word.eq_ignore_ascii_case("not"),
                    _ => false,
                };
                match nested {
                    true => combined(content, test, depth + 1),
                    false => test(content),
                }
            }
            Piece::Function(_) => test(&pieces[at..end]),
            _ => return None,
        };
        let found = found.map(|found| found != negate);
        negate = false;
        result = Some(match result {
            None => found,
            Some(before) if either => {
                let neither = all_of([before.map(|before| !before), found.map(|found| !found)]);
                neither.map(|neither| !neither)
            }
            Some(before) => all_of([before, found]),
        });
        at = end;
    }
    result.flatten()
}

fn media_test(test: &[Piece], dark: bool) -> Option<bool> {
    let name = |piece: &Piece| match piece {
        Piece::Ident(name) => Some(name.to_ascii_lowercase()),
        _ => None,
    };
    let of = |feature: &str| match feature {
        "width" | "device-width" => Some(WIDTH),
        "height" | "device-height" => Some(HEIGHT),
        "resolution" => Some(DOTS),
        "aspect-ratio" | "device-aspect-ratio" => Some(WIDTH / HEIGHT),
        _ => None,
    };
    if let [first, rest @ ..] = test {
        if let (Some(feature), [Piece::Symbol(':'), value @ ..]) = (name(first), trim(rest)) {
            let value = trim(value);
            if let Some(size) = feature.strip_prefix("min-").and_then(of) {
                return Some(size >= size_of(value)?);
            }
            if let Some(size) = feature.strip_prefix("max-").and_then(of) {
                return Some(size <= size_of(value)?);
            }
            if let Some(size) = of(&feature) {
                return Some(size == size_of(value)?);
            }
            let value = value.first().and_then(name)?;
            return Some(match feature.as_str() {
                "prefers-color-scheme" => value == if dark { "dark" } else { "light" },
                "prefers-reduced-motion"
                | "prefers-contrast"
                | "prefers-reduced-transparency"
                | "prefers-reduced-data" => value == "no-preference",
                "hover" | "any-hover" => value == "hover",
                "pointer" | "any-pointer" => value == "fine",
                "orientation" => value == "landscape",
                "forced-colors" | "inverted-colors" => value == "none",
                "display-mode" => value == "browser",
                "color-gamut" => value == "srgb",
                "scripting" => value == "enabled",
                "update" => value == "fast",
                _ => return None,
            });
        }
        if trim(rest).is_empty() {
            let feature = name(first)?;
            return match feature.as_str() {
                "color"
                | "hover"
                | "any-hover"
                | "pointer"
                | "any-pointer"
                | "update"
                | "scripting"
                | "prefers-color-scheme"
                | "orientation"
                | "display-mode"
                | "color-gamut" => Some(true),
                "prefers-reduced-motion"
                | "prefers-contrast"
                | "prefers-reduced-transparency"
                | "prefers-reduced-data"
                | "forced-colors"
                | "inverted-colors"
                | "monochrome"
                | "grid" => Some(false),
                feature => of(feature).map(|size| size > 0.),
            };
        }
    }
    compared(test, &of)
}

/// Reads `width >= 600px` and `400px < width < 800px`.
fn compared(test: &[Piece], of: &dyn Fn(&str) -> Option<f64>) -> Option<bool> {
    let mut sides = vec![Vec::new()];
    let mut signs = Vec::new();
    let mut pieces = test.iter().peekable();
    while let Some(piece) = pieces.next() {
        match piece {
            Piece::Symbol(sign @ ('<' | '>' | '=')) => {
                let equal = *sign == '=' || pieces.next_if_eq(&&Piece::Symbol('=')).is_some();
                signs.push((*sign, equal));
                sides.push(Vec::new());
            }
            piece => sides.last_mut()?.push(piece.clone()),
        }
    }
    let sides: Vec<f64> = sides
        .iter()
        .map(|side| match trim(side) {
            [Piece::Ident(name)] => of(&name.to_ascii_lowercase()),
            side => size_of(side),
        })
        .collect::<Option<_>>()?;
    if signs.is_empty() {
        return None;
    }
    let holds = |(index, (sign, equal)): (usize, &(char, bool))| {
        let (one, other) = (sides[index], sides[index + 1]);
        (*equal && one == other)
            || match sign {
                '<' => one < other,
                '>' => one > other,
                _ => false,
            }
    };
    Some(signs.iter().enumerate().all(holds))
}

/// A length in pixels, a resolution in dots per pixel, or a ratio.
fn size_of(value: &[Piece]) -> Option<f64> {
    match value {
        [Piece::Number(number)] => Some(*number),
        [Piece::Number(wide), rest @ ..] => match trim(rest) {
            [Piece::Symbol('/'), high @ ..] => match trim(high) {
                [Piece::Number(high)] => Some(wide / high),
                _ => None,
            },
            _ => None,
        },
        [Piece::Dimension(number, unit)] => Some(match unit.as_str() {
            "px" | "dppx" | "x" => *number,
            "em" | "rem" => number * 16.,
            "pt" => number * 4. / 3.,
            "cm" => number * 96. / 2.54,
            "mm" => number * 9.6 / 2.54,
            "in" => number * 96.,
            "dpi" => number / 96.,
            "dpcm" => number * 2.54 / 96.,
            _ => return None,
        }),
        _ => None,
    }
}

/// What only other browsers have, and themes ask for to tell them apart.
const UNSUPPORTED: &[&str] = &["-apple-", "-moz-", "-ms-", "-webkit-touch-callout"];

fn supports_test(test: &[Piece]) -> Option<bool> {
    let known = |name: &str| {
        let name = name.to_ascii_lowercase();
        !UNSUPPORTED.iter().any(|other| name.starts_with(other))
    };
    let all_known = |pieces: &[Piece]| {
        pieces.iter().all(|piece| match piece {
            Piece::Ident(name) => known(name),
            _ => true,
        })
    };
    match test {
        [Piece::Ident(_), rest @ ..] if trim(rest).first() == Some(&Piece::Symbol(':')) => {
            Some(all_known(test))
        }
        [Piece::Function(name), content @ ..] => {
            Some(name.eq_ignore_ascii_case("selector") && all_known(content))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::lexer::split;
    use super::*;

    #[test]
    fn asks_about_the_screen() {
        for (query, expected) in [
            ("screen", true),
            ("print", false),
            ("not print", true),
            ("only screen and (min-width: 600px)", true),
            ("(max-width: 40em)", false),
            ("print, (hover: hover)", true),
            ("(prefers-color-scheme: dark)", true),
            ("(prefers-color-scheme: light)", false),
            ("(400px < width <= 1280px)", true),
            ("(width < 400px)", false),
            ("not (width < 400px)", true),
            ("(width < 400px) or (height > 1px)", true),
            ("(nonsense: 3)", false),
            ("not (nonsense: 3)", false),
            ("(nonsense: 3) or (color)", true),
            ("not screen and (max-width: 500px)", true),
            ("not screen and (min-width: 500px)", false),
            ("(min-resolution: 1dppx) and (min-aspect-ratio: 1/1)", true),
            ("(width: 1280px)", true),
        ] {
            assert_eq!(media(&split(query), true), expected, "{query}");
        }
    }

    #[test]
    fn asks_about_the_browser() {
        for (condition, expected) in [
            ("(color: red)", true),
            ("(-moz-appearance: none)", false),
            ("not (-moz-appearance: none)", true),
            ("selector(:has(a))", true),
            ("(display: grid) and (not (display: grid))", false),
            ("not selector(::-moz-range-thumb)", true),
            ("(-webkit-touch-callout: none)", false),
        ] {
            assert_eq!(supports(&split(condition)), expected, "{condition}");
        }
    }
}
