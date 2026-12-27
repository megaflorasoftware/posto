//! Numbers, and the calculations of `calc()` and the like.

use super::lexer::{end_of, inside, parts, trim, Piece};

/// What a number is of. Only alike ones can be added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Plain,
    Percent,
    /// In degrees.
    Angle,
    /// In pixels.
    Length,
}

pub type Number = (f64, Kind);

/// What names stand for, such as `l` in a color made from another.
pub type Known<'a> = &'a [(&'a str, f64)];

/// What lengths are measured by.
#[derive(Clone, Copy, Debug)]
pub struct Lengths {
    /// The size of the text around it.
    pub em: f64,
    /// The size of the page's text.
    pub root: f64,
    /// What 100% is, where that's known.
    pub whole: Option<f64>,
}

#[derive(Clone, Copy, Default)]
struct Context<'a> {
    known: Known<'a>,
    lengths: Option<Lengths>,
}

/// Deeper than anyone writes, and not too deep for the stack.
const DEEPEST: usize = 24;
/// A window of ordinary size.
const WINDOW: (f64, f64) = (1280., 800.);

/// Reads one number, which may be a calculation.
pub fn read(pieces: &[Piece], known: Known) -> Option<Number> {
    let context = Context {
        known,
        lengths: None,
    };
    value(trim(pieces), &context, 0)
}

/// Reads a length, or a number where that's what it is.
pub fn read_length(pieces: &[Piece], lengths: Lengths) -> Option<Number> {
    let context = Context {
        known: &[],
        lengths: Some(lengths),
    };
    value(trim(pieces), &context, 0)
}

fn value(pieces: &[Piece], context: &Context, depth: usize) -> Option<Number> {
    if depth > DEEPEST {
        return None;
    }
    let plain = |number: f64| Some((number, Kind::Plain));
    match pieces {
        [Piece::Number(number)] => plain(*number),
        [Piece::Percent(number)] => Some(match context.lengths.and_then(|lengths| lengths.whole) {
            Some(whole) => (number / 100. * whole, Kind::Length),
            None => (*number, Kind::Percent),
        }),
        [Piece::Dimension(number, unit)] => {
            if let Some(size) = context.lengths.and_then(|lengths| unit_size(unit, lengths)) {
                return Some((number * size, Kind::Length));
            }
            let degrees = match unit.as_str() {
                "deg" => 1.,
                "grad" => 0.9,
                "rad" => 180. / std::f64::consts::PI,
                "turn" => 360.,
                _ => return None,
            };
            Some((number * degrees, Kind::Angle))
        }
        [Piece::Ident(name)] => {
            let name = name.to_ascii_lowercase();
            if let Some((_, number)) = context.known.iter().find(|(known, _)| *known == name) {
                return plain(*number);
            }
            match name.as_str() {
                "pi" if depth > 0 => plain(std::f64::consts::PI),
                "infinity" if depth > 0 => plain(f64::INFINITY),
                "e" if depth > 0 => plain(std::f64::consts::E),
                _ => None,
            }
        }
        [Piece::Symbol('('), ..] if depth > 0 && end_of(pieces, 0) == pieces.len() => {
            sum(inside(pieces, 0), context, depth + 1)
        }
        [Piece::Function(name), ..] if end_of(pieces, 0) == pieces.len() => function(
            &name.to_ascii_lowercase(),
            inside(pieces, 0),
            context,
            depth + 1,
        ),
        _ => None,
    }
}

fn unit_size(unit: &str, lengths: Lengths) -> Option<f64> {
    Some(match unit {
        "px" => 1.,
        "em" => lengths.em,
        "rem" => lengths.root,
        // About half of the text's size, in most fonts.
        "ex" | "ch" => lengths.em * 0.5,
        "lh" => lengths.em * 1.5,
        "rlh" => lengths.root * 1.5,
        "pt" => 4. / 3.,
        "pc" => 16.,
        "in" => 96.,
        "cm" => 96. / 2.54,
        "mm" => 9.6 / 2.54,
        "vw" | "dvw" | "svw" | "lvw" | "vi" => WINDOW.0 / 100.,
        "vh" | "dvh" | "svh" | "lvh" | "vb" => WINDOW.1 / 100.,
        "vmin" => WINDOW.1 / 100.,
        "vmax" => WINDOW.0 / 100.,
        _ => return None,
    })
}

fn function(name: &str, content: &[Piece], context: &Context, depth: usize) -> Option<Number> {
    if matches!(name, "calc" | "-webkit-calc") {
        return sum(content, context, depth);
    }
    let numbers: Vec<Number> = parts(content, ',')
        .into_iter()
        .map(|part| sum(part, context, depth))
        .collect::<Option<_>>()?;
    let kind = numbers.first()?.1;
    if numbers.iter().any(|(_, other)| *other != kind) {
        return None;
    }
    let numbers: Vec<f64> = numbers.into_iter().map(|(number, _)| number).collect();
    let result = match (name, &numbers[..]) {
        ("min", numbers) => numbers.iter().copied().reduce(f64::min)?,
        ("max", numbers) => numbers.iter().copied().reduce(f64::max)?,
        ("clamp", [least, number, most]) => number.min(*most).max(*least),
        ("abs", [number]) => number.abs(),
        ("sign", [number]) => {
            return Some((number.signum() * f64::from(*number != 0.), Kind::Plain))
        }
        ("mod", [number, by]) => number - by * (number / by).floor(),
        ("rem", [number, by]) => number % by,
        ("round", [number]) => (number + 0.5).floor(),
        ("round", [number, step]) => (number / step + 0.5).floor() * step,
        ("pow", [number, by]) if kind == Kind::Plain => number.powf(*by),
        ("sqrt", [number]) if kind == Kind::Plain => number.sqrt(),
        ("sin" | "cos" | "tan", [number]) => {
            let angle = match kind {
                Kind::Plain => *number,
                Kind::Angle => number.to_radians(),
                Kind::Percent | Kind::Length => return None,
            };
            let result = match name {
                "sin" => angle.sin(),
                "cos" => angle.cos(),
                _ => angle.tan(),
            };
            return Some((result, Kind::Plain));
        }
        _ => return None,
    };
    Some((result, kind))
}

/// Reads `a + b * c`. A sum's signs have spaces around them, or they would be
/// part of a number.
fn sum(pieces: &[Piece], context: &Context, depth: usize) -> Option<Number> {
    let mut total: Option<Number> = None;
    let mut sign = 1.;
    let (mut start, mut at) = (0, 0);
    let mut add = |part: &[Piece], sign: f64| {
        let (number, kind) = product(trim(part), context, depth)?;
        total = Some(match total {
            None => (number * sign, kind),
            Some((before, other)) if other == kind => (before + number * sign, kind),
            Some(_) => return None,
        });
        Some(())
    };
    while at < pieces.len() {
        let spaced =
            at > 0 && pieces[at - 1] == Piece::Space && pieces.get(at + 1) == Some(&Piece::Space);
        match pieces[at] {
            Piece::Symbol(symbol @ ('+' | '-')) if spaced => {
                add(&pieces[start..at], sign)?;
                sign = if symbol == '-' { -1. } else { 1. };
                start = at + 1;
                at += 1;
            }
            _ => at = end_of(pieces, at),
        }
    }
    add(&pieces[start..], sign)?;
    total
}

fn product(pieces: &[Piece], context: &Context, depth: usize) -> Option<Number> {
    let mut total: Option<Number> = None;
    let mut divide = false;
    let (mut start, mut at) = (0, 0);
    loop {
        let symbol = match pieces.get(at) {
            Some(Piece::Symbol(symbol @ ('*' | '/'))) => Some(*symbol),
            Some(_) => {
                at = end_of(pieces, at);
                continue;
            }
            None => None,
        };
        let (number, kind) = value(trim(&pieces[start..at.min(pieces.len())]), context, depth)?;
        total = Some(match total {
            None => (number, kind),
            Some((before, of)) if divide && kind == Kind::Plain => (before / number, of),
            Some((before, of)) if !divide && kind == Kind::Plain => (before * number, of),
            Some((before, Kind::Plain)) if !divide => (before * number, kind),
            Some(_) => return None,
        });
        let Some(symbol) = symbol else {
            return total.filter(|(number, _)| !number.is_nan());
        };
        divide = symbol == '/';
        start = at + 1;
        at += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::super::lexer::split;
    use super::Kind::*;
    use super::*;

    #[test]
    fn measures_lengths() {
        let lengths = Lengths {
            em: 20.,
            root: 16.,
            whole: None,
        };
        for (text, expected) in [
            ("3px", Some((3., Length))),
            ("1.5em", Some((30., Length))),
            ("calc(1rem + 2 * 0.5em)", Some((36., Length))),
            ("clamp(1px, 3em, 40px)", Some((40., Length))),
            ("50%", Some((50., Percent))),
            ("calc(1px + 1)", None),
            ("calc(1px + 1%)", None),
            ("0", Some((0., Plain))),
        ] {
            assert_eq!(read_length(&split(text), lengths), expected, "{text}");
        }
        let whole = Lengths {
            whole: Some(200.),
            ..lengths
        };
        let half = read_length(&split("calc(50% + 1px)"), whole);
        assert_eq!(half, Some((101., Length)));
    }

    #[test]
    fn calculates() {
        for (text, expected) in [
            ("3", Some((3., Plain))),
            ("calc(258 - 3)", Some((255., Plain))),
            ("calc(88% * 1.5)", Some((132., Percent))),
            ("calc(2 * (3 + 4) / 7)", Some((2., Plain))),
            ("calc(1turn - 90deg)", Some((270., Angle))),
            ("min(3, calc(1 + 1))", Some((2., Plain))),
            ("clamp(0%, 120%, 100%)", Some((100., Percent))),
            ("calc(l * 2)", Some((1., Plain))),
            ("calc(1 -1)", None),
            ("calc(1% + 1)", None),
            ("calc(2% * 2%)", None),
            ("calc()", None),
            ("(3)", None),
            ("3px", None),
        ] {
            assert_eq!(read(&split(text), &[("l", 0.5)]), expected, "{text}");
        }
    }
}
