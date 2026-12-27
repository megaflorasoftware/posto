//! Numbers, and the calculations of `calc()` and the like.

use super::lexer::{end_of, inside, parts, trim, Piece};

/// What a number is of. Only alike ones can be added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Plain,
    Percent,
    /// In degrees.
    Angle,
}

pub type Number = (f64, Kind);

/// What names stand for, such as `l` in a color made from another.
pub type Known<'a> = &'a [(&'a str, f64)];

/// Deeper than anyone writes, and not too deep for the stack.
const DEEPEST: usize = 24;

/// Reads one number, which may be a calculation.
pub fn read(pieces: &[Piece], known: Known) -> Option<Number> {
    value(trim(pieces), known, 0)
}

fn value(pieces: &[Piece], known: Known, depth: usize) -> Option<Number> {
    if depth > DEEPEST {
        return None;
    }
    let plain = |number: f64| Some((number, Kind::Plain));
    match pieces {
        [Piece::Number(number)] => plain(*number),
        [Piece::Percent(number)] => Some((*number, Kind::Percent)),
        [Piece::Dimension(number, unit)] => {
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
            if let Some((_, number)) = known.iter().find(|(known, _)| *known == name) {
                return plain(*number);
            }
            match name.as_str() {
                "pi" if depth > 0 => plain(std::f64::consts::PI),
                "e" if depth > 0 => plain(std::f64::consts::E),
                _ => None,
            }
        }
        [Piece::Symbol('('), ..] if depth > 0 && end_of(pieces, 0) == pieces.len() => {
            sum(inside(pieces, 0), known, depth + 1)
        }
        [Piece::Function(name), ..] if end_of(pieces, 0) == pieces.len() => function(
            &name.to_ascii_lowercase(),
            inside(pieces, 0),
            known,
            depth + 1,
        ),
        _ => None,
    }
}

fn function(name: &str, content: &[Piece], known: Known, depth: usize) -> Option<Number> {
    if matches!(name, "calc" | "-webkit-calc") {
        return sum(content, known, depth);
    }
    let numbers: Vec<Number> = parts(content, ',')
        .into_iter()
        .map(|part| sum(part, known, depth))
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
                Kind::Percent => return None,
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
fn sum(pieces: &[Piece], known: Known, depth: usize) -> Option<Number> {
    let mut total: Option<Number> = None;
    let mut sign = 1.;
    let (mut start, mut at) = (0, 0);
    let mut add = |part: &[Piece], sign: f64| {
        let (number, kind) = product(trim(part), known, depth)?;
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

fn product(pieces: &[Piece], known: Known, depth: usize) -> Option<Number> {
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
        let (number, kind) = value(trim(&pieces[start..at.min(pieces.len())]), known, depth)?;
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
