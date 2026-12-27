//! Reads colors in all the ways CSS has to write them. Follows CSS Color 4, and
//! 5 for `color-mix()` and colors made from others.

use super::super::Color;
use super::lexer::{end_of, inside, parts, trim, Piece};
use super::names::named;
use super::number::{self, Kind, Known, Number};

/// Colors within colors within colors.
const DEEPEST: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Space {
    /// From 0 to 1.
    Srgb,
    LinearSrgb,
    DisplayP3,
    /// Degrees, then percent.
    Hsl,
    Hwb,
    Lab,
    Lch,
    Oklab,
    Oklch,
    XyzD50,
    XyzD65,
}

/// A color in a space. A part that's `None` is missing, and takes after the
/// other color when mixed.
#[derive(Clone, Copy, Debug)]
struct Value {
    space: Space,
    parts: [Option<f64>; 3],
    alpha: Option<f64>,
}

/// What a color can depend on.
#[derive(Clone, Copy, Debug)]
pub struct Around {
    pub dark: bool,
    /// The color of the text it's for, where that's known.
    pub current: Option<Color>,
}

pub fn read(pieces: &[Piece], around: Around) -> Option<Color> {
    read_value(pieces, around, 0).map(to_color)
}

fn to_color(value: Value) -> Color {
    let value = value.to(Space::Srgb);
    let byte = |part: Option<f64>| (part.unwrap_or(0.).clamp(0., 1.) * 255.).round() as u8;
    let [red, green, blue] = value.parts.map(byte);
    Color {
        red,
        green,
        blue,
        alpha: byte(value.alpha),
    }
}

fn read_value(pieces: &[Piece], around: Around, depth: usize) -> Option<Value> {
    if depth > DEEPEST {
        return None;
    }
    match trim(pieces) {
        [Piece::Hash(hex)] => Color::parse(&format!("#{hex}")).map(solid),
        [Piece::Ident(name)] => {
            let name = name.to_ascii_lowercase();
            match name.as_str() {
                "transparent" => return Some(solid(Color::rgba(0))),
                "currentcolor" => return around.current.map(solid),
                _ => {}
            }
            named(&name).map(|hex| solid(Color::rgba(hex << 8 | 0xff)))
        }
        pieces @ [Piece::Function(name), ..] if end_of(pieces, 0) == pieces.len() => {
            let content = inside(pieces, 0);
            match name.to_ascii_lowercase().as_str() {
                "rgb" | "rgba" => read_parts(Space::Srgb, content, around, depth),
                "hsl" | "hsla" => read_parts(Space::Hsl, content, around, depth),
                "hwb" => read_parts(Space::Hwb, content, around, depth),
                "lab" => read_parts(Space::Lab, content, around, depth),
                "lch" => read_parts(Space::Lch, content, around, depth),
                "oklab" => read_parts(Space::Oklab, content, around, depth),
                "oklch" => read_parts(Space::Oklch, content, around, depth),
                "color" => read_in_space(content, around, depth),
                "color-mix" => mix(content, around, depth),
                "contrast-color" => {
                    let below = to_color(read_value(content, around, depth + 1)?);
                    let below = below.over(Color::WHITE);
                    Some(solid(
                        match Color::WHITE.contrast(below) >= Color::BLACK.contrast(below) {
                            true => Color::WHITE,
                            false => Color::BLACK,
                        },
                    ))
                }
                "light-dark" => match parts(content, ',')[..] {
                    [light, other] => {
                        // Both have to be colors.
                        let light = read_value(light, around, depth + 1)?;
                        let other = read_value(other, around, depth + 1)?;
                        Some(if around.dark { other } else { light })
                    }
                    _ => None,
                },
                _ => None,
            }
        }
        _ => None,
    }
}

fn solid(color: Color) -> Value {
    let part = |part: u8| Some(f64::from(part) / 255.);
    Value {
        space: Space::Srgb,
        parts: [part(color.red), part(color.green), part(color.blue)],
        alpha: part(color.alpha),
    }
}

/// Reads what's in `rgb()`, `hsl()` and so on.
fn read_parts(space: Space, content: &[Piece], around: Around, depth: usize) -> Option<Value> {
    let (origin, content) = read_origin(content, around, depth)?;
    let by_commas = parts(content, ',');
    if by_commas.len() > 1 {
        let old = matches!(space, Space::Srgb | Space::Hsl) && origin.is_none();
        return old.then(|| read_old(space, &by_commas)).flatten();
    }
    let origin = origin.map(|origin| origin.to(space));
    read_new(space, content, origin, false)
}

/// Reads `from` and the color after it, if it starts with that.
fn read_origin(
    content: &[Piece],
    around: Around,
    depth: usize,
) -> Option<(Option<Value>, &[Piece])> {
    match content {
        [Piece::Ident(from), rest @ ..] if from.eq_ignore_ascii_case("from") => {
            let rest = trim(rest);
            let end = end_of(rest, 0).min(rest.len());
            let origin = read_value(&rest[..end], around, depth + 1)?;
            Some((Some(origin), trim(&rest[end..])))
        }
        _ => Some((None, content)),
    }
}

/// `color(display-p3 1 0 0)`
fn read_in_space(content: &[Piece], around: Around, depth: usize) -> Option<Value> {
    let (origin, content) = read_origin(content, around, depth)?;
    let [Piece::Ident(name), rest @ ..] = content else {
        return None;
    };
    let space = match name.to_ascii_lowercase().as_str() {
        "srgb" => Space::Srgb,
        "srgb-linear" => Space::LinearSrgb,
        "display-p3" => Space::DisplayP3,
        "xyz" | "xyz-d65" => Space::XyzD65,
        "xyz-d50" => Space::XyzD50,
        _ => return None,
    };
    let origin = origin.map(|origin| origin.to(space));
    read_new(space, trim(rest), origin, true)
}

/// The old way, with commas: `rgba(1, 2, 3, .5)`.
fn read_old(space: Space, content: &[&[Piece]]) -> Option<Value> {
    let (three, alpha) = match content {
        [one, two, three] => ([one, two, three], None),
        [one, two, three, alpha] => ([one, two, three], Some(alpha)),
        _ => return None,
    };
    let numbers = three.map(|part| number::read(part, &[]));
    let [Some(one), Some(two), Some(three)] = numbers else {
        return None;
    };
    let fits = match space {
        Space::Srgb => one.1 != Kind::Angle && one.1 == two.1 && two.1 == three.1,
        _ => one.1 != Kind::Percent && two.1 == Kind::Percent && three.1 == Kind::Percent,
    };
    if !fits {
        return None;
    }
    let alpha = match alpha {
        Some(alpha) => read_alpha(number::read(alpha, &[])?)?,
        None => 1.,
    };
    let parts = [one, two, three];
    let mut read = [None; 3];
    for (index, part) in parts.into_iter().enumerate() {
        read[index] = Some(scaled(space, index, within(space, index, part), false)?);
    }
    Some(plain(space, read, Some(alpha)))
}

/// The new way, with spaces: `rgb(1 2 3 / 50%)`.
fn read_new(
    space: Space,
    content: &[Piece],
    origin: Option<Value>,
    in_color: bool,
) -> Option<Value> {
    let by_slash = split_alpha(content);
    let known = origin.map(|origin| origin.known(in_color));
    let known: Known = known.as_ref().map_or(&[], |known| &known[..]);
    let read = |piece: &[Piece]| -> Option<Option<Number>> {
        match piece {
            [Piece::Ident(none)] if none.eq_ignore_ascii_case("none") => Some(None),
            piece => number::read(piece, known).map(Some),
        }
    };
    let mut parts = [None; 3];
    let mut count = 0;
    let mut at = 0;
    let three = by_slash.0;
    while at < three.len() {
        let end = end_of(three, at);
        if three[at] != Piece::Space {
            let number = read(&three[at..end])?;
            *parts.get_mut(count)? = match number {
                Some(number) => {
                    let number = match origin {
                        Some(_) => number,
                        None => within(space, count, number),
                    };
                    Some(scaled(space, count, number, in_color)?)
                }
                None => None,
            };
            count += 1;
        }
        at = end;
    }
    if count != 3 {
        return None;
    }
    let alpha = match by_slash.1 {
        Some(alpha) => match read(trim(alpha))? {
            Some(alpha) => Some(read_alpha(alpha)?),
            None => None,
        },
        None => origin.map_or(Some(1.), |origin| origin.alpha),
    };
    Some(plain(space, parts, alpha))
}

fn split_alpha(content: &[Piece]) -> (&[Piece], Option<&[Piece]>) {
    let mut at = 0;
    while at < content.len() {
        if content[at] == Piece::Symbol('/') {
            return (&content[..at], Some(&content[at + 1..]));
        }
        at = end_of(content, at);
    }
    (content, None)
}

fn read_alpha((number, kind): Number) -> Option<f64> {
    match kind {
        Kind::Plain => Some(number.clamp(0., 1.)),
        Kind::Percent => Some((number / 100.).clamp(0., 1.)),
        Kind::Angle | Kind::Length => None,
    }
}

/// Browsers keep these as sRGB, unless something in them is missing.
fn plain(space: Space, parts: [Option<f64>; 3], alpha: Option<f64>) -> Value {
    let value = Value {
        space,
        parts,
        alpha,
    };
    match matches!(space, Space::Hsl | Space::Hwb) && parts.iter().all(Option::is_some) {
        true => value.to(Space::Srgb),
        false => value,
    }
}

/// No more than all of it. Browsers do this unless a color is made from another.
fn within(space: Space, index: usize, (number, kind): Number) -> Number {
    match space == Space::Hsl && index > 0 {
        true => (number.min(100.), kind),
        false => (number, kind),
    }
}

/// A number as the space has it, in place of what a percentage stands for.
fn scaled(space: Space, index: usize, (number, kind): Number, in_color: bool) -> Option<f64> {
    let hue = match space {
        Space::Hsl | Space::Hwb => index == 0,
        Space::Lch | Space::Oklch => index == 2,
        _ => false,
    };
    if hue {
        return (kind != Kind::Percent).then(|| number.rem_euclid(360.));
    }
    // What 100% is, and what a plain number is to be divided by.
    let (whole, unit) = match (space, index) {
        (Space::Srgb, _) if !in_color => (1., 255.),
        (Space::Hsl | Space::Hwb, _) => (100., 1.),
        (Space::Lab | Space::Lch, 0) => (100., 1.),
        (Space::Lab, _) => (125., 1.),
        (Space::Lch, _) => (150., 1.),
        (Space::Oklab | Space::Oklch, 0) => (1., 1.),
        (Space::Oklab | Space::Oklch, _) => (0.4, 1.),
        _ => (1., 1.),
    };
    let number = match kind {
        Kind::Percent => number / 100. * whole,
        Kind::Plain => number / unit,
        Kind::Angle | Kind::Length => return None,
    };
    Some(match (space, index) {
        (Space::Srgb, _) if !in_color => number.clamp(0., 1.),
        (Space::Hsl, 1) => number.max(0.),
        (Space::Hwb, _) => number.clamp(0., 100.),
        (Space::Lab | Space::Lch, 0) => number.clamp(0., 100.),
        (Space::Oklab | Space::Oklch, 0) => number.clamp(0., 1.),
        (Space::Lch | Space::Oklch, 1) => number.max(0.),
        _ => number,
    })
}

/// `color-mix(in oklch, red 20%, blue)`
fn mix(content: &[Piece], around: Around, depth: usize) -> Option<Value> {
    let all = parts(content, ',');
    let (how, colors) = match &all[..] {
        [[Piece::Ident(word), how @ ..], colors @ ..] if word.eq_ignore_ascii_case("in") => {
            (trim(how), colors)
        }
        colors => (&[][..], colors),
    };
    let [one, two] = colors else {
        return None;
    };
    let words: Vec<String> = how
        .iter()
        .filter_map(|piece| match piece {
            Piece::Ident(word) => Some(word.to_ascii_lowercase()),
            _ => None,
        })
        .collect();
    let space = match words.first().map(String::as_str) {
        None | Some("oklab") => Space::Oklab,
        Some("srgb") => Space::Srgb,
        Some("srgb-linear") => Space::LinearSrgb,
        Some("display-p3") => Space::DisplayP3,
        Some("hsl") => Space::Hsl,
        Some("hwb") => Space::Hwb,
        Some("lab") => Space::Lab,
        Some("lch") => Space::Lch,
        Some("oklch") => Space::Oklch,
        Some("xyz" | "xyz-d65") => Space::XyzD65,
        Some("xyz-d50") => Space::XyzD50,
        Some(_) => return None,
    };
    let (one, first) = read_share(one, around, depth)?;
    let (two, second) = read_share(two, around, depth)?;
    let (first, second) = match (first, second) {
        (None, None) => (50., 50.),
        (Some(first), None) => (first, 100. - first),
        (None, Some(second)) => (100. - second, second),
        (Some(first), Some(second)) => (first, second),
    };
    let sum = first + second;
    if sum <= 0. {
        return None;
    }
    let mut mixed = blend(
        one.to_mix(space),
        two.to_mix(space),
        second / sum,
        words.get(1).map_or("shorter", String::as_str),
    );
    if sum < 100. {
        mixed.alpha = mixed.alpha.map(|alpha| alpha * sum / 100.);
    }
    Some(mixed)
}

/// A color with how much of it to take, which may be on either side.
fn read_share(pieces: &[Piece], around: Around, depth: usize) -> Option<(Value, Option<f64>)> {
    let share = |pieces: &[Piece]| match number::read(pieces, &[]) {
        Some((share, Kind::Percent)) if (0. ..=100.).contains(&share) => Some(share),
        _ => None,
    };
    if let Some(color) = read_value(pieces, around, depth + 1) {
        return Some((color, None));
    }
    let mut ends = Vec::new();
    let mut at = 0;
    while at < pieces.len() {
        at = end_of(pieces, at).min(pieces.len());
        ends.push(at);
    }
    let first = *ends.first()?;
    if let Some(share) = share(&pieces[..first]) {
        return Some((
            read_value(&pieces[first..], around, depth + 1)?,
            Some(share),
        ));
    }
    let last = ends.len().checked_sub(2).map(|index| ends[index])?;
    let color = read_value(&pieces[..last], around, depth + 1)?;
    Some((color, Some(share(&pieces[last..])?)))
}

/// Goes `way` from 0 to 1 from one color to another in the same space.
fn blend(one: Value, two: Value, way: f64, around: &str) -> Value {
    let hue = match one.space {
        Space::Hsl | Space::Hwb => Some(0),
        Space::Lch | Space::Oklch => Some(2),
        _ => None,
    };
    let alphas = (one.alpha.or(two.alpha), two.alpha.or(one.alpha));
    let alpha = match alphas {
        (Some(first), Some(second)) => Some(first + (second - first) * way),
        _ => None,
    };
    let mut parts = [None; 3];
    for (index, part) in parts.iter_mut().enumerate() {
        let (first, second) = (
            one.parts[index].or(two.parts[index]),
            two.parts[index].or(one.parts[index]),
        );
        let (Some(first), Some(second)) = (first, second) else {
            continue;
        };
        *part = Some(if hue == Some(index) {
            let apart = (second - first).rem_euclid(360.);
            let apart = match around {
                "longer" if apart > 0. && apart < 180. => apart - 360.,
                "longer" if apart == 0. => 360.,
                "longer" | "increasing" => apart,
                "decreasing" if apart > 0. => apart - 360.,
                "decreasing" => apart,
                _ if apart > 180. => apart - 360.,
                _ => apart,
            };
            (first + apart * way).rem_euclid(360.)
        } else {
            // A color counts for less the more it's see-through.
            let (one, two) = (alphas.0.unwrap_or(1.), alphas.1.unwrap_or(1.));
            let mixed = first * one * (1. - way) + second * two * way;
            match alpha {
                Some(alpha) if alpha > 0. => mixed / alpha,
                Some(_) => first * (1. - way) + second * way,
                None => mixed,
            }
        });
    }
    Value {
        space: one.space,
        parts,
        alpha,
    }
}

/// The colorfulness below which a color's hue doesn't count in a mix. The
/// standard has it much lower; this is what Chromium does, which is what theme
/// authors saw.
const GRAY: f64 = 0.02;

type Triple = [f64; 3];
type Matrix = [Triple; 3];

const SRGB_TO_XYZ: Matrix = [
    [506752. / 1228815., 87881. / 245763., 12673. / 70218.],
    [87098. / 409605., 175762. / 245763., 12673. / 175545.],
    [7918. / 409605., 87881. / 737289., 1001167. / 1053270.],
];
const P3_TO_XYZ: Matrix = [
    [608311. / 1250200., 189793. / 714400., 198249. / 1000160.],
    [35783. / 156275., 247089. / 357200., 198249. / 2500400.],
    [0., 32229. / 714400., 5220557. / 5000800.],
];
const D65_TO_D50: Matrix = [
    [
        1.0479297925449969,
        0.022946870601609652,
        -0.05019226628920524,
    ],
    [
        0.02962780877005599,
        0.9904344267538799,
        -0.017073799063418826,
    ],
    [
        -0.009243040646204504,
        0.015055191490298152,
        0.7518742814281371,
    ],
];
const XYZ_TO_LMS: Matrix = [
    [0.819022437996703, 0.3619062600528904, -0.1288737815209879],
    [0.0329836539323885, 0.9292868615863434, 0.0361446663506424],
    [0.0481771893596242, 0.2642395317527308, 0.6335478284694309],
];
const LMS_TO_OKLAB: Matrix = [
    [0.210454268309314, 0.7936177747023054, -0.0040720430116193],
    [1.9779985324311684, -2.42859224204858, 0.450593709617411],
    [0.0259040424655478, 0.7827717124575296, -0.8086757549230774],
];
const D50: Triple = [0.3457 / 0.3585, 1., (1. - 0.3457 - 0.3585) / 0.3585];

fn times(matrix: &Matrix, [x, y, z]: Triple) -> Triple {
    matrix.map(|[a, b, c]| a * x + b * y + c * z)
}

fn undo(matrix: &Matrix, triple: Triple) -> Triple {
    let [[a, b, c], [d, e, f], [g, h, i]] = *matrix;
    let determinant = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    let inverse = [
        [e * i - f * h, c * h - b * i, b * f - c * e],
        [f * g - d * i, a * i - c * g, c * d - a * f],
        [d * h - e * g, b * g - a * h, a * e - b * d],
    ];
    times(&inverse, triple).map(|part| part / determinant)
}

fn to_linear(part: f64) -> f64 {
    let size = part.abs();
    match size <= 0.04045 {
        true => part / 12.92,
        false => part.signum() * ((size + 0.055) / 1.055).powf(2.4),
    }
}

fn from_linear(part: f64) -> f64 {
    let size = part.abs();
    match size <= 0.0031308 {
        true => part * 12.92,
        false => part.signum() * (1.055 * size.powf(1. / 2.4) - 0.055),
    }
}

fn polar([lightness, a, b]: Triple) -> Triple {
    [
        lightness,
        a.hypot(b),
        b.atan2(a).to_degrees().rem_euclid(360.),
    ]
}

fn from_polar([lightness, chroma, hue]: Triple) -> Triple {
    let (sin, cos) = hue.to_radians().sin_cos();
    [lightness, chroma * cos, chroma * sin]
}

/// Hue, then the most and the least of the three.
fn hue_of([red, green, blue]: Triple) -> Triple {
    let (most, least) = (red.max(green).max(blue), red.min(green).min(blue));
    let apart = most - least;
    let hue = if apart == 0. {
        0.
    } else if most == red {
        60. * ((green - blue) / apart).rem_euclid(6.)
    } else if most == green {
        60. * ((blue - red) / apart + 2.)
    } else {
        60. * ((red - green) / apart + 4.)
    };
    [hue, most, least]
}

fn hsl_to_srgb([hue, saturation, lightness]: Triple) -> Triple {
    let (saturation, lightness) = (saturation / 100., lightness / 100.);
    let part = |offset: f64| {
        let place = (offset + hue / 30.).rem_euclid(12.);
        let reach = saturation * lightness.min(1. - lightness);
        lightness - reach * (place - 3.).min(9. - place).clamp(-1., 1.)
    };
    [part(0.), part(8.), part(4.)]
}

impl Value {
    fn to(self, space: Space) -> Self {
        if self.space == space {
            return self;
        }
        let parts = self.parts.map(|part| part.unwrap_or(0.));
        let from_rgb = matches!(self.space, Space::Srgb | Space::Hsl | Space::Hwb);
        let to_rgb = matches!(space, Space::Srgb | Space::Hsl | Space::Hwb);
        // Straight from one to the other, without what rounding would leave.
        let parts = match from_rgb && to_rgb {
            true => from_srgb(space, to_srgb(self.space, parts)),
            false => from_xyz(space, to_xyz(self.space, parts)),
        };
        // A gray has no hue.
        let colorless = match space {
            Space::Hsl => parts[1] < 1e-3,
            Space::Hwb => parts[1] + parts[2] > 100. - 1e-3,
            Space::Lch | Space::Oklch => parts[1] < 4e-6,
            _ => false,
        };
        let mut parts = parts.map(Some);
        match space {
            Space::Hsl | Space::Hwb if colorless => parts[0] = None,
            Space::Lch | Space::Oklch if colorless => parts[2] = None,
            _ => {}
        }
        Self {
            space,
            parts,
            alpha: self.alpha,
        }
    }

    /// The same for mixing, where a color that's nearly gray has no hue either.
    fn to_mix(self, space: Space) -> Self {
        let mut value = self.to(space);
        let polar = matches!(space, Space::Lch | Space::Oklch) && self.space != space;
        if polar && value.parts[1].is_some_and(|chroma| chroma < GRAY) {
            value.parts[2] = None;
        }
        value
    }

    /// What its parts are called in a color made from it.
    fn known(self, in_color: bool) -> [(&'static str, f64); 4] {
        let names = match self.space {
            Space::Hsl => ["h", "s", "l"],
            Space::Hwb => ["h", "w", "b"],
            Space::Lab | Space::Oklab => ["l", "a", "b"],
            Space::Lch | Space::Oklch => ["l", "c", "h"],
            Space::XyzD50 | Space::XyzD65 => ["x", "y", "z"],
            _ => ["r", "g", "b"],
        };
        let unit = match self.space == Space::Srgb && !in_color {
            true => 255.,
            false => 1.,
        };
        let part = |index: usize| (names[index], self.parts[index].unwrap_or(0.) * unit);
        let alpha = ("alpha", self.alpha.unwrap_or(0.));
        [part(0), part(1), part(2), alpha]
    }
}

fn to_srgb(space: Space, parts: Triple) -> Triple {
    match space {
        Space::Hsl => hsl_to_srgb(parts),
        Space::Hwb => {
            let [hue, white, black] = parts;
            let (white, black) = (white / 100., black / 100.);
            if white + black >= 1. {
                return [white / (white + black); 3];
            }
            hsl_to_srgb([hue, 100., 50.]).map(|part| part * (1. - white - black) + white)
        }
        _ => parts,
    }
}

fn from_srgb(space: Space, srgb: Triple) -> Triple {
    let [hue, most, least] = hue_of(srgb);
    match space {
        Space::Hsl => {
            let lightness = (most + least) / 2.;
            let room = lightness.min(1. - lightness);
            let saturation = match room > 0. {
                true => (most - lightness) / room,
                false => 0.,
            };
            [hue, saturation * 100., lightness * 100.]
        }
        Space::Hwb => [hue, least * 100., (1. - most) * 100.],
        _ => srgb,
    }
}

fn to_xyz(space: Space, parts: Triple) -> Triple {
    match space {
        Space::Srgb | Space::Hsl | Space::Hwb => {
            times(&SRGB_TO_XYZ, to_srgb(space, parts).map(to_linear))
        }
        Space::LinearSrgb => times(&SRGB_TO_XYZ, parts),
        Space::DisplayP3 => times(&P3_TO_XYZ, parts.map(to_linear)),
        Space::Lab => {
            let [lightness, a, b] = parts;
            let middle = (lightness + 16.) / 116.;
            let part = |value: f64| match value.powi(3) > 216. / 24389. {
                true => value.powi(3),
                false => (116. * value - 16.) / (24389. / 27.),
            };
            let xyz = [
                part(a / 500. + middle),
                part(middle),
                part(middle - b / 200.),
            ];
            let [x, y, z] = xyz;
            undo(&D65_TO_D50, [x * D50[0], y * D50[1], z * D50[2]])
        }
        Space::Lch => to_xyz(Space::Lab, from_polar(parts)),
        Space::Oklab => {
            let lms = undo(&LMS_TO_OKLAB, parts).map(|part| part.powi(3));
            undo(&XYZ_TO_LMS, lms)
        }
        Space::Oklch => to_xyz(Space::Oklab, from_polar(parts)),
        Space::XyzD50 => undo(&D65_TO_D50, parts),
        Space::XyzD65 => parts,
    }
}

fn from_xyz(space: Space, xyz: Triple) -> Triple {
    match space {
        Space::Srgb | Space::Hsl | Space::Hwb => {
            from_srgb(space, undo(&SRGB_TO_XYZ, xyz).map(from_linear))
        }
        Space::LinearSrgb => undo(&SRGB_TO_XYZ, xyz),
        Space::DisplayP3 => undo(&P3_TO_XYZ, xyz).map(from_linear),
        Space::Lab => {
            let [x, y, z] = times(&D65_TO_D50, xyz);
            let part = |value: f64| match value > 216. / 24389. {
                true => value.cbrt(),
                false => (24389. / 27. * value + 16.) / 116.,
            };
            let [x, y, z] = [part(x / D50[0]), part(y / D50[1]), part(z / D50[2])];
            [116. * y - 16., 500. * (x - y), 200. * (y - z)]
        }
        Space::Lch => polar(from_xyz(Space::Lab, xyz)),
        Space::Oklab => times(&LMS_TO_OKLAB, times(&XYZ_TO_LMS, xyz).map(f64::cbrt)),
        Space::Oklch => polar(from_xyz(Space::Oklab, xyz)),
        Space::XyzD50 => times(&D65_TO_D50, xyz),
        Space::XyzD65 => xyz,
    }
}
