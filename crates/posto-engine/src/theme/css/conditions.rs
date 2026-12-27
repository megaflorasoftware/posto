//! Which of the rules for some browsers and screens count. Posto is as a desktop
//! browser with a window of ordinary size.

use super::lexer::{end_of, inside, parts, trim, Piece};

const WIDTH: f64 = 1280.;
const HEIGHT: f64 = 800.;

pub fn media(query: &[Piece], dark: bool) -> bool {
    query.is_empty()
        || parts(query, ',')
            .into_iter()
            .any(|query| combined(query, &|test| media_test(test, dark), 0).unwrap_or(false))
}

/// Browsers know nearly everything that themes ask about.
pub fn supports(condition: &[Piece]) -> bool {
    combined(condition, &supports_test, 0).unwrap_or(false)
}

/// Goes through `not`, `and` and `or`. `None` if it can't be read.
fn combined(
    pieces: &[Piece],
    test: &dyn Fn(&[Piece]) -> Option<bool>,
    depth: usize,
) -> Option<bool> {
    if depth > 32 {
        return None;
    }
    let mut result: Option<bool> = None;
    let (mut negate, mut either) = (false, false);
    let mut at = 0;
    while at < pieces.len() {
        let end = end_of(pieces, at);
        let found = match &pieces[at] {
            Piece::Space => None,
            Piece::Ident(word) => match word.to_ascii_lowercase().as_str() {
                "not" => {
                    negate = !negate;
                    None
                }
                "and" => {
                    either = false;
                    None
                }
                "or" => {
                    either = true;
                    None
                }
                "only" => None,
                "all" | "screen" => Some(true),
                _ => Some(false),
            },
            Piece::Symbol('(') => {
                let content = inside(pieces, at);
                let nested = matches!(content.first(), Some(Piece::Symbol('(')))
                    || matches!(content.first(), Some(Piece::Ident(word)) if word.eq_ignore_ascii_case("not"));
                Some(match nested {
                    true => combined(content, test, depth + 1)?,
                    false => test(content)?,
                })
            }
            Piece::Function(_) => Some(test(&pieces[at..end])?),
            _ => return None,
        };
        if let Some(found) = found {
            let found = found != negate;
            negate = false;
            result = Some(match result {
                None => found,
                Some(before) if either => before || found,
                Some(before) => before && found,
            });
        }
        at = end;
    }
    result
}

fn media_test(test: &[Piece], dark: bool) -> Option<bool> {
    let name = |piece: &Piece| match piece {
        Piece::Ident(name) => Some(name.to_ascii_lowercase()),
        _ => None,
    };
    let of = |feature: &str| match feature {
        "width" | "device-width" => Some(WIDTH),
        "height" | "device-height" => Some(HEIGHT),
        _ => None,
    };
    if let [first, rest @ ..] = test {
        if let (Some(feature), [Piece::Symbol(':'), value @ ..]) = (name(first), trim(rest)) {
            let value = trim(value);
            if let Some(size) = feature.strip_prefix("min-").and_then(of) {
                return Some(size >= pixels(value)?);
            }
            if let Some(size) = feature.strip_prefix("max-").and_then(of) {
                return Some(size <= pixels(value)?);
            }
            let value = value.first().and_then(name).unwrap_or_default();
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
                _ => false,
            });
        }
        if trim(rest).is_empty() {
            let feature = name(first)?;
            let known = ["width", "height", "color", "hover", "pointer", "any-hover"];
            return Some(known.contains(&feature.as_str()));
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
            side => pixels(side),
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

fn pixels(value: &[Piece]) -> Option<f64> {
    match value {
        [Piece::Number(number)] if *number == 0. => Some(0.),
        [Piece::Dimension(number, unit)] => Some(match unit.as_str() {
            "px" => *number,
            "em" | "rem" => number * 16.,
            "pt" => number * 4. / 3.,
            "cm" => number * 96. / 2.54,
            "mm" => number * 9.6 / 2.54,
            "in" => number * 96.,
            _ => return None,
        }),
        _ => None,
    }
}

fn supports_test(test: &[Piece]) -> Option<bool> {
    Some(match test {
        // Of the browsers with names of their own for things, it's not Firefox.
        [Piece::Ident(name), ..] => {
            !name.to_ascii_lowercase().starts_with("-moz-") && !name.starts_with("-ms-")
        }
        [Piece::Function(name), content @ ..] => {
            name.eq_ignore_ascii_case("selector")
                && !content
                    .iter()
                    .any(|piece| matches!(piece, Piece::Ident(name) if name.starts_with("-moz-")))
        }
        _ => false,
    })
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
        ] {
            assert_eq!(supports(&split(condition)), expected, "{condition}");
        }
    }
}
