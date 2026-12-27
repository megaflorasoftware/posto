//! Works out what the variables of a stylesheet come down to on a page's body,
//! as a browser would: which rule wins, what variables refer to each other, and
//! the colors computed from them.
//!
//! It's for what themes write. A rule about anything but the root and the body
//! has no say, and neither does one that depends on what's in the page.

mod color;
mod conditions;
mod lexer;
mod names;
mod number;
mod selector;

use super::Color;
use conditions::{media, supports};
use lexer::{end_of, inside, parts, split, trim, Piece};
use selector::{Element, Selectors, Weight};
use std::collections::HashMap;
use std::rc::Rc;

/// More than any theme has in one value. Variables that hold each other several
/// times over could otherwise fill the memory.
const LONGEST_VALUE: usize = 20_000;
/// How far variables may refer to others that refer to others.
const LONGEST_CHAIN: usize = 100;
/// How deep rules may be in others, and what's offered for want of a variable.
const DEEPEST: usize = 24;

/// Stylesheets for one page, the first of them the weakest.
pub struct Page {
    sheets: Vec<Vec<Piece>>,
}

impl Page {
    pub fn new(sheets: &[&str]) -> Self {
        Self {
            sheets: sheets.iter().map(|css| split(css)).collect(),
        }
    }

    /// The colors of variables, named without the dashes before them, while the
    /// body has these classes. One that isn't set, or isn't a color, is `None`.
    pub fn colors<'a>(
        &self,
        classes: &[&str],
        dark: bool,
        names: impl IntoIterator<Item = &'a str>,
    ) -> Vec<(&'a str, Option<Color>)> {
        let mut rules = Rules {
            dark,
            ..Rules::default()
        };
        for sheet in &self.sheets {
            rules.read(sheet, &Place::default(), 0);
        }
        let mut root = Values::new(&rules, Element::Root, &[], None);
        root.compute_all();
        let mut body = Values::new(&rules, Element::Body, classes, Some(&root));
        names
            .into_iter()
            .map(|name| {
                let value = body.get(&format!("--{name}"));
                (name, value.and_then(|value| color::read(&value, dark)))
            })
            .collect()
    }
}

/// Where in a stylesheet a rule is.
#[derive(Clone, Default)]
struct Place {
    around: Option<Rc<Selectors>>,
    layer: Option<String>,
}

struct Declaration {
    name: String,
    value: Rc<[Piece]>,
    important: bool,
    layer: Option<usize>,
    selectors: Rc<Selectors>,
}

#[derive(Default)]
struct Rules {
    declarations: Vec<Declaration>,
    /// The first named is the weakest.
    layers: Vec<String>,
    dark: bool,
}

impl Rules {
    /// Reads rules, and in a rule its declarations as well.
    fn read(&mut self, pieces: &[Piece], place: &Place, depth: usize) {
        if depth > DEEPEST {
            return;
        }
        let mut at = 0;
        while at < pieces.len() {
            match &pieces[at] {
                Piece::Space | Piece::Symbol(';') => at += 1,
                Piece::At(name) => {
                    let (prelude, block, next) = rule(pieces, at + 1, true);
                    self.read_at(name, prelude, block, place, depth);
                    at = next;
                }
                Piece::Ident(name) if place.around.is_some() => {
                    let end = declaration_end(pieces, at, name);
                    match end {
                        Some(end) => {
                            self.declare(name, &pieces[at + 1..end], place);
                            at = end;
                        }
                        None => at = self.read_rule(pieces, at, place, depth),
                    }
                }
                _ => at = self.read_rule(pieces, at, place, depth),
            }
        }
    }

    fn read_rule(&mut self, pieces: &[Piece], at: usize, place: &Place, depth: usize) -> usize {
        let (prelude, block, next) = rule(pieces, at, place.around.is_some());
        let selectors = Selectors::read(prelude, place.around.as_ref());
        if let (Some(block), Some(selectors)) = (block, selectors) {
            let place = Place {
                around: Some(Rc::new(selectors)),
                layer: place.layer.clone(),
            };
            self.read(block, &place, depth + 1);
        }
        next
    }

    fn read_at(
        &mut self,
        name: &str,
        prelude: &[Piece],
        block: Option<&[Piece]>,
        place: &Place,
        depth: usize,
    ) {
        let applies = match name {
            "media" => media(prelude, self.dark),
            "supports" => supports(prelude),
            "layer" => {
                let named: Vec<_> = parts(prelude, ',')
                    .into_iter()
                    .filter(|name| !name.is_empty())
                    .map(|name| self.layer(name, place))
                    .collect();
                let Some(block) = block else {
                    return;
                };
                let layer = match named.into_iter().next() {
                    Some(name) => name,
                    // One without a name is like no other.
                    None => {
                        let name = format!(" {}", self.layers.len());
                        self.layers.push(name.clone());
                        name
                    }
                };
                let place = Place {
                    layer: Some(layer),
                    ..place.clone()
                };
                return self.read(block, &place, depth + 1);
            }
            _ => false,
        };
        if let (true, Some(block)) = (applies, block) {
            self.read(block, place, depth + 1);
        }
    }

    fn layer(&mut self, name: &[Piece], place: &Place) -> String {
        let mut full = place.layer.clone().unwrap_or_default();
        for piece in name {
            if let Piece::Ident(part) = piece {
                full = format!("{full}.{part}");
            }
        }
        if !self.layers.contains(&full) {
            self.layers.push(full.clone());
        }
        full
    }

    /// `rest` starts at the colon.
    fn declare(&mut self, name: &str, rest: &[Piece], place: &Place) {
        let Some(around) = place.around.as_ref().filter(|_| name.starts_with("--")) else {
            return;
        };
        let colon = rest.iter().position(|piece| *piece == Piece::Symbol(':'));
        let mut value = trim(&rest[colon.map_or(rest.len(), |at| at + 1)..]);
        let mut important = false;
        if let [before @ .., Piece::Ident(last)] = value {
            if let [before @ .., Piece::Symbol('!')] = trim(before) {
                if last.eq_ignore_ascii_case("important") {
                    important = true;
                    value = trim(before);
                }
            }
        }
        if !is_value(value) {
            return;
        }
        let layer = place.layer.as_ref().and_then(|layer| {
            let mut layers = self.layers.iter();
            layers.position(|known| known == layer)
        });
        self.declarations.push(Declaration {
            name: name.to_string(),
            value: value.into(),
            important,
            layer,
            selectors: around.clone(),
        });
    }
}

/// Whether it can be a variable's value at all. If not, it's as if it weren't
/// there, and one before it counts.
fn is_value(value: &[Piece]) -> bool {
    let loose = |piece: &Piece| matches!(piece, Piece::Symbol('!' | ')' | ']' | '}'));
    let mut at = 0;
    while at < value.len() {
        if loose(&value[at]) {
            return false;
        }
        at = end_of(value, at);
    }
    value.iter().enumerate().all(|(at, piece)| match piece {
        // What's left of a text that isn't closed.
        Piece::Symbol('"') => false,
        Piece::Function(name) if name.eq_ignore_ascii_case("var") => {
            match inside(value, at).split_first() {
                Some((Piece::Ident(name), rest)) => {
                    name.starts_with("--")
                        && matches!(trim(rest).first(), None | Some(Piece::Symbol(',')))
                }
                _ => false,
            }
        }
        _ => true,
    })
}

/// Splits a rule in what's before its block, the block, and where the next one
/// starts. `short` if a semicolon ends it.
fn rule(pieces: &[Piece], from: usize, short: bool) -> (&[Piece], Option<&[Piece]>, usize) {
    let mut at = from;
    while at < pieces.len() {
        match pieces[at] {
            Piece::Symbol('{') => {
                let prelude = trim(&pieces[from..at]);
                return (prelude, Some(inside(pieces, at)), end_of(pieces, at));
            }
            Piece::Symbol(';') if short => return (trim(&pieces[from..at]), None, at + 1),
            _ => at = end_of(pieces, at),
        }
    }
    (trim(&pieces[from..]), None, pieces.len())
}

/// Where a declaration ends that starts at `at`, or `None` if it's a rule: in
/// `a:hover {}`, what's before the colon could be a property.
fn declaration_end(pieces: &[Piece], at: usize, name: &str) -> Option<usize> {
    let mut next = at + 1;
    while pieces.get(next) == Some(&Piece::Space) {
        next += 1;
    }
    if pieces.get(next) != Some(&Piece::Symbol(':')) {
        return None;
    }
    while next < pieces.len() {
        match pieces[next] {
            Piece::Symbol(';') => return Some(next),
            Piece::Symbol('{') if !name.starts_with("--") => return None,
            _ => next = end_of(pieces, next),
        }
    }
    Some(pieces.len())
}

type Value = Option<Rc<[Piece]>>;

/// The variables of one element.
struct Values<'a> {
    declared: HashMap<&'a str, &'a Rc<[Piece]>>,
    inherited: Option<&'a Values<'a>>,
    known: HashMap<String, Value>,
    /// Those being worked out, each for the one before.
    open: Vec<String>,
    /// How far back in those one was found that's needed for itself.
    circle: Option<usize>,
}

impl<'a> Values<'a> {
    fn new(
        rules: &'a Rules,
        element: Element,
        classes: &[&str],
        inherited: Option<&'a Values<'a>>,
    ) -> Self {
        type Strength = (bool, isize, Weight, usize);
        let mut winners: HashMap<&str, (Strength, &Rc<[Piece]>)> = HashMap::new();
        // Rules mostly set many variables.
        let mut last: Option<(*const Selectors, Option<Weight>)> = None;
        for (order, declaration) in rules.declarations.iter().enumerate() {
            let rule = Rc::as_ptr(&declaration.selectors);
            let weight = match last {
                Some((known, weight)) if known == rule => weight,
                _ => declaration.selectors.matches(element, classes),
            };
            last = Some((rule, weight));
            let Some(weight) = weight else {
                continue;
            };
            let layer = declaration.layer.map_or(isize::MAX, |layer| layer as isize);
            let layer = if declaration.important { -layer } else { layer };
            let strength = (declaration.important, layer, weight, order);
            let entry = winners.entry(&declaration.name);
            let winner = entry.or_insert((strength, &declaration.value));
            if strength > winner.0 {
                *winner = (strength, &declaration.value);
            }
        }
        Self {
            declared: winners
                .into_iter()
                .map(|(name, (_, value))| (name, value))
                .collect(),
            inherited,
            known: HashMap::new(),
            open: Vec::new(),
            circle: None,
        }
    }

    fn compute_all(&mut self) {
        let names: Vec<_> = self.declared.keys().copied().collect();
        for name in names {
            self.get(name);
        }
    }

    fn parents(&self, name: &str) -> Value {
        self.inherited?.known.get(name).cloned().flatten()
    }

    fn get(&mut self, name: &str) -> Value {
        if let Some(value) = self.known.get(name) {
            return value.clone();
        }
        let Some(value) = self.declared.get(name).copied().cloned() else {
            return self.parents(name);
        };
        if let Some(start) = self.open.iter().position(|open| open == name) {
            let circle = self.circle.map_or(start, |circle| circle.min(start));
            self.circle = Some(circle);
            return None;
        }
        if self.open.len() >= LONGEST_CHAIN {
            return None;
        }
        let depth = self.open.len();
        self.open.push(name.to_string());
        let mut whole = Vec::new();
        let valid = self.fill_in(&value, &mut whole, 0);
        self.open.pop();
        let in_circle = self.circle.is_some_and(|start| start <= depth);
        if self.circle.is_some_and(|start| start >= depth) {
            self.circle = None;
        }
        let value = match trim(&whole) {
            _ if !valid || in_circle => None,
            [Piece::Ident(word)] => match word.to_ascii_lowercase().as_str() {
                "initial" => None,
                "inherit" | "unset" | "revert" | "revert-layer" => self.parents(name),
                _ => Some(whole.into()),
            },
            whole => Some(whole.into()),
        };
        self.known.insert(name.to_string(), value.clone());
        value
    }

    /// Copies a value with what its variables stand for. `false` if one stands
    /// for nothing, which makes nothing of the whole value.
    fn fill_in(&mut self, value: &[Piece], whole: &mut Vec<Piece>, depth: usize) -> bool {
        let mut at = 0;
        while at < value.len() {
            let is_variable =
                matches!(&value[at], Piece::Function(name) if name.eq_ignore_ascii_case("var"));
            if !is_variable {
                whole.push(value[at].clone());
                at += 1;
                continue;
            }
            let content = inside(value, at);
            at = end_of(value, at);
            let Some((Piece::Ident(name), rest)) = content.split_first() else {
                return false;
            };
            match self.get(name) {
                Some(value) => whole.extend(value.iter().cloned()),
                None => match trim(rest) {
                    [Piece::Symbol(','), otherwise @ ..] => {
                        if depth >= DEEPEST || !self.fill_in(trim(otherwise), whole, depth + 1) {
                            return false;
                        }
                    }
                    _ => return false,
                },
            }
            if whole.len() > LONGEST_VALUE {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn color(css: &str) -> Option<String> {
        let colors = Page::new(&[css]).colors(&["theme-dark"], true, ["x"]);
        colors[0].1.map(|color| color.to_string())
    }

    #[test]
    fn the_strongest_rule_wins() {
        for (css, expected) in [
            ("body { --x: #111 }", "#111111"),
            (".theme-dark { --x: #222 } body { --x: #111 }", "#222222"),
            ("body { --x: #111; --x: #222 }", "#222222"),
            (
                "body { --x: #111 !important } .theme-dark { --x: #222 }",
                "#111111",
            ),
            (":root { --x: #111 } * { --x: #222 }", "#222222"),
            (
                "body { --x: #111 } @layer a { body { --x: #222 } }",
                "#111111",
            ),
            (
                "@layer b, a; @layer a { body { --x: #111 } } @layer b { body { --x: #222 } }",
                "#111111",
            ),
            (
                "@layer a { body { --x: #111 !important } } body { --x: #222 !important }",
                "#111111",
            ),
            (
                "body { --x: #111 } @media print { body { --x: #222 } }",
                "#111111",
            ),
            ("body { &.theme-dark { --x: #222 } --x: #111 }", "#222222"),
            (
                "body { a:hover { --x: #222 } color:red; --x: #111 }",
                "#111111",
            ),
            // Broken rules only take themselves along.
            (
                "body { --x: #111 } } .theme-dark { --x: #222 } body { --y: 1 }",
                "#111111",
            ),
            ("body { --x: #111 } :nope { --x: #222 }", "#111111"),
            ("body { --x: #111", "#111111"),
            ("body { --x: #111; --x: var(-y) }", "#111111"),
            ("body { --x: #111; --x: f(var(var(--y))) }", "#111111"),
            ("body { --x: #111; --x: #222) }", "#111111"),
            ("body { --x: #111; --x: 'a\n; }", "#111111"),
        ] {
            assert_eq!(color(css).as_deref(), Some(expected), "{css}");
        }
    }

    #[test]
    fn variables_stand_for_others() {
        for (css, expected) in [
            ("body { --x: var(--y); --y: #111 }", Some("#111111")),
            ("body { --x: var(--y, #222) }", Some("#222222")),
            ("body { --x: var(--y, var(--z, #333)) }", Some("#333333")),
            ("body { --x: var(--y) }", None),
            ("body { --x: rgb(var(--y), 4); --y: 2, 3 }", Some("#020304")),
            // Around in a circle, whatever else is offered.
            ("body { --x: var(--y, #111); --y: var(--x) }", None),
            (
                "body { --x: var(--y, #111); --y: var(--y) }",
                Some("#111111"),
            ),
            // What the root makes of a variable is what the body gets.
            (
                ":root { --x: var(--y); --y: #111 } body { --y: #222 }",
                Some("#111111"),
            ),
            (":root { --x: var(--y) } body { --y: #222 }", None),
            (":root { --x: #111 } body { --x: inherit }", Some("#111111")),
            (":root { --x: #111 } body { --x: initial }", None),
        ] {
            assert_eq!(color(css).as_deref(), expected, "{css}");
        }
    }

    #[test]
    fn does_not_run_away() {
        let mut css = "body { --a0: #111 #111;".to_string();
        for index in 1..60 {
            let before = format!("var(--a{})", index - 1);
            css.push_str(&format!("--a{index}: {before} {before};"));
        }
        css.push_str("--x: var(--a59, #222) }");
        assert_eq!(color(&css).as_deref(), Some("#222222"));

        let mut css = "body { --a0: #111;".to_string();
        for index in 1..5000 {
            css.push_str(&format!("--a{index}: var(--a{});", index - 1));
        }
        css.push_str("--x: var(--a4999) }");
        color(&css);
        color(&"a{".repeat(100_000));
        color(&format!("body {{ --x: {} }}", "(".repeat(100_000)));
        color(&format!("body {{ --x: calc{} }}", "(".repeat(100_000)));
        color(&format!("{} {{}}", ":not(".repeat(100_000)));
    }
}
