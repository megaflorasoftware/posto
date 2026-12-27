//! Works out what a stylesheet makes of a page, as a browser would: which rule
//! wins, what variables refer to each other, and what colors, sizes and fonts the
//! page's elements get.
//!
//! It's for what themes write. The page is one to try them on, and only knows what
//! makes up the look of an element, not where it is or how large.

mod color;
mod conditions;
pub mod dom;
mod lexer;
mod names;
mod number;
pub mod property;
mod selector;

use super::Color;
use color::Around;
use conditions::{media, supports};
use dom::Dom;
use lexer::{end_of, inside, parts, split, trim, Piece};
use property::{part_of, properties_of, Computed, Context, LineStyle, Property};
use selector::{Matcher, Selectors, Weight};
use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::rc::Rc;

/// What all values together may come to, in letters and signs. Real themes stay
/// far below. Variables that hold each other several times over could otherwise
/// fill the memory.
const MOST_WORK: usize = 4_000_000;
/// How far variables may refer to others, and offer others in their place.
const LONGEST_CHAIN: usize = 200;
/// How often an element may be held against a part of a selector.
const MOST_TESTS: usize = 80_000_000;
/// How many values all rules together may set on elements. Real themes stay below a
/// fifth of it, and each takes some memory.
const MOST_SET: usize = 500_000;
/// How deep rules may be in others.
const DEEPEST: usize = 24;

/// Stylesheets for a page, the first of them the weakest.
pub struct Sheets {
    sheets: Vec<Vec<Piece>>,
}

impl Sheets {
    pub fn new(sheets: &[&str]) -> Self {
        Self {
            sheets: sheets.iter().map(|css| split(css)).collect(),
        }
    }

    /// What they make of a page, for people who like it light or dark.
    pub fn on<'a>(&self, dom: &'a Dom, dark: bool) -> Styles<'a> {
        let mut rules = Rules {
            matcher: Matcher {
                dom,
                tests_left: Cell::new(MOST_TESTS),
            },
            dark,
            declarations: Vec::new(),
            layers: Vec::new(),
            named: HashMap::new(),
            inside: HashMap::new(),
        };
        for sheet in &self.sheets {
            rules.read(sheet, &Place::default(), 0);
        }
        Styles::new(rules)
    }
}

/// Where in a stylesheet a rule is.
#[derive(Clone, Default)]
struct Place {
    around: Option<Selectors>,
    /// A place in [`Rules::layers`].
    layer: Option<usize>,
}

struct Declaration {
    name: String,
    value: Rc<[Piece]>,
    important: bool,
    layer: Option<usize>,
    selectors: Selectors,
    /// What it's about, or nothing for a variable.
    properties: Rc<[Property]>,
}

/// Where a layer is among all: its place among those beside it, after that of
/// the layer it's in, and so on.
type Path = Rc<[usize]>;

struct Rules<'a> {
    matcher: Matcher<'a>,
    declarations: Vec<Declaration>,
    layers: Vec<Path>,
    /// Layers by the one they're in and their name.
    named: HashMap<(Option<usize>, String), usize>,
    /// How many layers are in each.
    inside: HashMap<Option<usize>, usize>,
    dark: bool,
}

impl Rules<'_> {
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
        let selectors = Selectors::read(prelude, place.around.as_ref(), &self.matcher);
        if let (Some(block), Some(selectors)) = (block, selectors) {
            let place = Place {
                around: Some(selectors),
                layer: place.layer,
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
                let names = parts(prelude, ',').into_iter();
                let named: Vec<_> = names
                    .filter(|name| !name.is_empty())
                    .map(|name| self.layer(name, place.layer))
                    .collect();
                let Some(block) = block else {
                    return;
                };
                let layer = match named.first() {
                    Some(layer) => *layer,
                    // One without a name is like no other.
                    None => Some(self.add_layer(place.layer)),
                };
                let place = Place {
                    layer,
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

    /// Finds or adds a layer by its name, which may be of one in another: `a.b`.
    fn layer(&mut self, name: &[Piece], within: Option<usize>) -> Option<usize> {
        let mut layer = within;
        for piece in name {
            if let Piece::Ident(part) = piece {
                let key = (layer, part.clone());
                layer = Some(match self.named.get(&key) {
                    Some(known) => *known,
                    None => {
                        let added = self.add_layer(layer);
                        self.named.insert(key, added);
                        added
                    }
                });
            }
        }
        layer
    }

    fn add_layer(&mut self, within: Option<usize>) -> usize {
        let count = self.inside.entry(within).or_default();
        let place = *count;
        *count += 1;
        let around = within.map(|layer| self.layers[layer].clone());
        // Deeper than this, one is as good as the one around it.
        let around = around.as_deref().unwrap_or_default();
        let around = &around[..around.len().min(DEEPEST)];
        self.layers
            .push(around.iter().copied().chain([place]).collect());
        self.layers.len() - 1
    }

    /// `rest` starts at the colon.
    fn declare(&mut self, name: &str, rest: &[Piece], place: &Place) {
        let Some(around) = &place.around else {
            return;
        };
        if around.matched().is_empty() {
            return;
        }
        let (name, properties) = match name.starts_with("--") {
            true => (name.to_string(), Vec::new()),
            false => {
                let name = name.to_ascii_lowercase();
                let properties = properties_of(&name);
                if properties.is_empty() {
                    return;
                }
                (name, properties)
            }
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
        if !is_value(value) || !properties.is_empty() && !makes_sense(&name, &properties, value) {
            return;
        }
        self.declarations.push(Declaration {
            name,
            value: value.into(),
            important,
            layer: place.layer,
            selectors: around.clone(),
            properties: properties.into(),
        });
    }
}

/// Whether a property can have a value. One with variables may turn out to be
/// anything.
fn makes_sense(name: &str, properties: &[Property], value: &[Piece]) -> bool {
    let has_variables =
        |piece: &Piece| matches!(piece, Piece::Function(name) if name.eq_ignore_ascii_case("var"));
    if value.iter().any(has_variables) || word_for_all(value).is_some() {
        return !value.is_empty();
    }
    let context = Context {
        around: Around {
            dark: false,
            current: Some(Color::BLACK),
        },
        em: 16.,
        root: 16.,
        weight: 400.,
    };
    properties.iter().all(|property| {
        part_of(name, *property, value)
            .and_then(|part| property::compute(*property, &part, &context))
            .is_some()
    })
}

/// The words that any property can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ForAll {
    Inherit,
    Initial,
    Unset,
}

fn word_for_all(value: &[Piece]) -> Option<ForAll> {
    let [Piece::Ident(word)] = trim(value) else {
        return None;
    };
    match word.to_ascii_lowercase().as_str() {
        "inherit" => Some(ForAll::Inherit),
        "initial" => Some(ForAll::Initial),
        "unset" | "revert" | "revert-layer" => Some(ForAll::Unset),
        _ => None,
    }
}

/// Whether it can be a variable's value at all. If not, it's as if it weren't
/// there, and one before it counts.
fn is_value(value: &[Piece]) -> bool {
    // The brackets that are open, by what closes them.
    let mut open = Vec::new();
    for (at, piece) in value.iter().enumerate() {
        match piece {
            Piece::Symbol('!' | ')' | ']' | '}') if open.is_empty() => return false,
            Piece::Symbol(symbol) if open.last() == Some(symbol) => {
                open.pop();
            }
            // What's left of a text that isn't closed.
            Piece::Symbol('"') => return false,
            Piece::Symbol('[') => open.push(']'),
            Piece::Symbol('{') => open.push('}'),
            Piece::Symbol('(') => open.push(')'),
            Piece::Function(name) => {
                open.push(')');
                if name.eq_ignore_ascii_case("var") && !names_a_variable(&value[at + 1..]) {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

/// Whether what's in `var()` starts as it has to.
fn names_a_variable(content: &[Piece]) -> bool {
    let mut content = content.iter().filter(|piece| **piece != Piece::Space);
    matches!(content.next(), Some(Piece::Ident(name)) if name.starts_with("--"))
        && matches!(content.next(), None | Some(Piece::Symbol(',' | ')')))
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

/// What decides between two declarations of a variable.
#[derive(PartialEq, Eq)]
struct Strength<'a> {
    important: bool,
    /// `None` if it's in no layer, which beats those that are.
    layer: Option<&'a [usize]>,
    weight: Weight,
    order: usize,
}

impl Ord for Strength<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        let layers = match (self.layer, other.layer) {
            (None, None) => Ordering::Equal,
            (None, _) => Ordering::Greater,
            (_, None) => Ordering::Less,
            (Some(one), Some(two)) => {
                let same = one
                    .iter()
                    .zip(two)
                    .take_while(|(one, two)| one == two)
                    .count();
                match (one.get(same), two.get(same)) {
                    (Some(one), Some(two)) => one.cmp(two),
                    // What's in a layer itself beats the layers in it.
                    (one, two) => two.is_some().cmp(&one.is_some()),
                }
            }
        };
        // The first layer has the last word on what's important.
        let layers = match self.important {
            true => layers.reverse(),
            false => layers,
        };
        (self.important.cmp(&other.important))
            .then(layers)
            .then(self.weight.cmp(&other.weight))
            .then(self.order.cmp(&other.order))
    }
}

fn keep_stronger<'a, K>(
    entry: Entry<K, (Strength<'a>, &'a Declaration)>,
    strength: Strength<'a>,
    declaration: &'a Declaration,
) {
    match entry {
        Entry::Occupied(winner) if winner.get().0 > strength => {}
        Entry::Occupied(mut winner) => {
            winner.insert((strength, declaration));
        }
        Entry::Vacant(none) => {
            none.insert((strength, declaration));
        }
    }
}

impl PartialOrd for Strength<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

type Declared = (Rc<str>, Rc<[Piece]>);

/// What stylesheets make of a page, worked out as it's asked for.
pub struct Styles<'a> {
    dom: &'a Dom,
    dark: bool,
    /// The declarations that won, by the element and the variable.
    variables: HashMap<(usize, Rc<str>), Rc<[Piece]>>,
    /// The same for properties, with the name of the declaration.
    properties: HashMap<(usize, Property), Declared>,
    known: HashMap<(usize, Rc<str>), Value>,
    computed: HashMap<(usize, Property), Computed>,
    /// Those variables being worked out, each for the one before.
    open: Vec<(usize, Rc<str>)>,
    /// How far back in those one was found that's needed for itself.
    circle: Option<usize>,
    /// How deep the work is in variables, and in what's offered for them.
    depth: usize,
    work: usize,
}

impl<'a> Styles<'a> {
    fn new(rules: Rules<'a>) -> Self {
        let mut variables: HashMap<(usize, &str), (Strength, &Declaration)> = HashMap::new();
        let mut properties: HashMap<(usize, Property), (Strength, &Declaration)> = HashMap::new();
        let mut room = MOST_SET;
        for (order, declaration) in rules.declarations.iter().enumerate() {
            let sets = declaration.selectors.matched().len() * declaration.properties.len().max(1);
            let Some(left) = room.checked_sub(sets) else {
                break;
            };
            room = left;
            for (node, weight) in declaration.selectors.matched() {
                let strength = || Strength {
                    important: declaration.important,
                    layer: declaration.layer.map(|layer| &rules.layers[layer][..]),
                    weight: *weight,
                    order,
                };
                if declaration.properties.is_empty() {
                    let key = (*node, declaration.name.as_str());
                    keep_stronger(variables.entry(key), strength(), declaration);
                }
                for property in declaration.properties.iter() {
                    let key = (*node, *property);
                    keep_stronger(properties.entry(key), strength(), declaration);
                }
            }
        }
        // Elements share the names of their variables.
        let mut names: HashMap<&str, Rc<str>> = HashMap::new();
        Self {
            dom: rules.matcher.dom,
            dark: rules.dark,
            variables: variables
                .into_iter()
                .map(|((node, name), (_, declaration))| {
                    let name = names.entry(name).or_insert_with(|| name.into());
                    ((node, name.clone()), declaration.value.clone())
                })
                .collect(),
            properties: properties
                .into_iter()
                .map(|(key, (_, declaration))| {
                    (
                        key,
                        (declaration.name.as_str().into(), declaration.value.clone()),
                    )
                })
                .collect(),
            known: HashMap::new(),
            computed: HashMap::new(),
            open: Vec::new(),
            circle: None,
            depth: 0,
            work: 0,
        }
    }

    /// The color a variable has on an element, named without the dashes before it.
    /// `None` if it isn't set, or isn't a color.
    pub fn color(&mut self, node: usize, name: &str) -> Option<Color> {
        let value = self.variable(node, &format!("--{name}"))?;
        let around = Around {
            dark: self.dark,
            current: None,
        };
        color::read(&value, around)
    }

    /// What a property of an element comes to.
    pub fn get(&mut self, node: usize, property: Property) -> Computed {
        if let Some(computed) = self.computed.get(&(node, property)) {
            return computed.clone();
        }
        let set = self.set(node, property);
        let computed = match set {
            Some(computed) => computed,
            None => self.unset(node, property),
        };
        let computed = match property {
            // A line that isn't there has no width.
            Property::BorderWidth(side)
                if self.get(node, Property::BorderStyle(side))
                    == Computed::Line(LineStyle::None) =>
            {
                Computed::Number(0.)
            }
            _ => computed,
        };
        self.computed.insert((node, property), computed.clone());
        computed
    }

    /// What rules say of it. `None` if they don't, or make no sense.
    fn set(&mut self, node: usize, property: Property) -> Option<Computed> {
        let (name, value) = self.properties.get(&(node, property)).cloned()?;
        let mut whole = Vec::new();
        if !self.fill_in(node, &value, &mut whole) {
            return None;
        }
        match word_for_all(&whole) {
            Some(ForAll::Inherit) => return Some(self.of_parent(node, property)),
            Some(ForAll::Initial) => return Some(self.initial(node, property)),
            Some(ForAll::Unset) => return None,
            None => {}
        }
        let part = part_of(&name, property, trim(&whole))?;
        let around = Around {
            dark: self.dark,
            current: Some(match property {
                Property::Color => match self.of_parent(node, Property::Color) {
                    Computed::Color(color) => color,
                    _ => Color::BLACK,
                },
                // A color may ask for the size, so this can't ask for the color.
                Property::FontSize => Color::BLACK,
                _ => self.text_color(node),
            }),
        };
        let parent = self.dom.nodes[node].parent;
        let context = Context {
            around,
            em: match (property, parent) {
                (Property::FontSize, None) => 16.,
                (Property::FontSize, Some(parent)) => self.size(parent),
                _ => self.size(node),
            },
            root: match (property, node) {
                (Property::FontSize, 0) => 16.,
                _ => self.size(0),
            },
            weight: match property {
                Property::FontWeight => match self.of_parent(node, property) {
                    Computed::Number(weight) => weight,
                    _ => 400.,
                },
                _ => 400.,
            },
        };
        property::compute(property, &part, &context)
    }

    fn unset(&mut self, node: usize, property: Property) -> Computed {
        match property.is_inherited() {
            true => self.of_parent(node, property),
            false => self.initial(node, property),
        }
    }

    fn of_parent(&mut self, node: usize, property: Property) -> Computed {
        match self.dom.nodes[node].parent {
            Some(parent) => self.get(parent, property),
            None => property::initial(property, Color::BLACK, self.dark),
        }
    }

    fn initial(&mut self, node: usize, property: Property) -> Computed {
        let current = match property {
            Property::BorderColor(_) => self.text_color(node),
            _ => Color::BLACK,
        };
        property::initial(property, current, self.dark)
    }

    pub fn text_color(&mut self, node: usize) -> Color {
        match self.get(node, Property::Color) {
            Computed::Color(color) => color,
            _ => Color::BLACK,
        }
    }

    /// The size of an element's text, in pixels.
    pub fn size(&mut self, node: usize) -> f64 {
        match self.get(node, Property::FontSize) {
            Computed::Number(size) => size,
            _ => 16.,
        }
    }

    fn inherited(&mut self, node: usize, name: &str) -> Value {
        let parent = self.dom.nodes[node].parent?;
        self.variable(parent, name)
    }

    fn variable(&mut self, node: usize, name: &str) -> Value {
        let key: (usize, Rc<str>) = (node, name.into());
        if let Some(value) = self.known.get(&key) {
            return value.clone();
        }
        let Some(value) = self.variables.get(&key).cloned() else {
            return self.inherited(node, name);
        };
        if let Some(start) = self.open.iter().position(|open| *open == key) {
            let circle = self.circle.map_or(start, |circle| circle.min(start));
            self.circle = Some(circle);
            return None;
        }
        let place = self.open.len();
        self.open.push(key.clone());
        let mut whole = Vec::new();
        let valid = self.fill_in(node, &value, &mut whole);
        self.open.pop();
        let in_circle = self.circle.is_some_and(|start| start <= place);
        if self.circle.is_some_and(|start| start >= place) {
            self.circle = None;
        }
        let whole = trim(&whole);
        let value = match word_for_all(whole) {
            _ if !valid || in_circle => None,
            Some(ForAll::Initial) => None,
            Some(ForAll::Inherit | ForAll::Unset) => self.inherited(node, name),
            None => Some(whole.into()),
        };
        self.known.insert(key, value.clone());
        value
    }

    /// Copies a value with what its variables stand for. `false` if one stands
    /// for nothing, which makes nothing of the whole value.
    fn fill_in(&mut self, node: usize, value: &[Piece], whole: &mut Vec<Piece>) -> bool {
        if self.depth >= LONGEST_CHAIN {
            return false;
        }
        self.depth += 1;
        let filled = self.fill_in_all(node, value, whole);
        self.depth -= 1;
        filled
    }

    fn fill_in_all(&mut self, node: usize, value: &[Piece], whole: &mut Vec<Piece>) -> bool {
        let mut at = 0;
        while at < value.len() {
            let is_variable =
                matches!(&value[at], Piece::Function(name) if name.eq_ignore_ascii_case("var"));
            if !is_variable {
                if !self.copy(&value[at..=at], whole) {
                    return false;
                }
                at += 1;
                continue;
            }
            let content = inside(value, at);
            at = end_of(value, at);
            // Looking for where it ends is work as well.
            self.work += content.len();
            let Some((Piece::Ident(name), rest)) = content.split_first() else {
                return false;
            };
            let filled = match (self.variable(node, name), trim(rest)) {
                (Some(value), _) => self.copy(&value, whole),
                (None, [Piece::Symbol(','), otherwise @ ..]) => {
                    self.fill_in(node, trim(otherwise), whole)
                }
                _ => false,
            };
            if !filled {
                return false;
            }
        }
        true
    }

    /// `false` once there's been more to copy than any real theme has.
    fn copy(&mut self, pieces: &[Piece], whole: &mut Vec<Piece>) -> bool {
        let letters = |piece: &Piece| match piece {
            Piece::Ident(text)
            | Piece::Function(text)
            | Piece::At(text)
            | Piece::Hash(text)
            | Piece::Text(text)
            | Piece::Dimension(_, text) => text.len(),
            _ => 0,
        };
        self.work += pieces.iter().map(|piece| 1 + letters(piece)).sum::<usize>();
        if self.work > MOST_WORK {
            return false;
        }
        whole.extend(pieces.iter().cloned());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn color(css: &str) -> Option<String> {
        let dom = Dom::read("html\n  head\n  body.theme-dark");
        let mut styles = Sheets::new(&[css]).on(&dom, true);
        styles.color(2, "x").map(|color| color.to_string())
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
            ("\u{feff}body { --x: #111 }", "#111111"),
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
            ("@layer a { body { --x: #111 } @layer b { body { --x: #222 } } }", "#111111"),
            ("@layer a, b; @layer b { body { --x: #111 } } @layer a.c { body { --x: #222 } }", "#111111"),
            ("@layer a { @layer b { body { --x: #111 !important } } body { --x: #222 !important } }", "#111111"),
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

    /// A stylesheet comes from anyone, and there's one that's made to be too much
    /// for each of these. Threads of an app can have a small stack.
    #[test]
    fn does_not_run_away() {
        let many = |count: usize, part: &dyn Fn(usize) -> String| -> String {
            (0..count).map(part).collect()
        };
        let sheets = [
            // Doubles with every variable.
            many(60, &|n| {
                format!("body {{ --a{}: var(--a{n}) var(--a{n}) }}", n + 1)
            }) + "body { --a0: #111 #111; --x: var(--a60, #222) }",
            many(5000, &|n| format!("body {{ --a{}: var(--a{n}) }}", n + 1))
                + "body { --a0: #111; --x: var(--a5000) }",
            // Each asks for the rule around it several times.
            "body{".to_string() + &"&&,&&{".repeat(20) + "--x:#111" + &"}".repeat(21),
            format!(
                "{}body{{{}}}",
                "body,".repeat(5000),
                "&&{--y:0}".repeat(5000)
            ),
            // Much from little.
            format!(
                ":root{{--a:{}{}}}",
                " a".repeat(9000),
                many(12_000, &|n| format!(";--b{n}:var(--a)"))
            ) + &format!("body{{--x:{}}}", many(12_000, &|n| format!("var(--b{n})"))),
            format!(
                "body{{--a:'{}';--x:{}}}",
                "a".repeat(400_000),
                "var(--a)".repeat(12_000)
            ),
            format!(
                "body{{--a:{};--x:{}}}",
                "a".repeat(400_000),
                "var(--a)".repeat(12_000)
            ),
            format!("body{{--x:{}", "var(--a,".repeat(40_000)),
            many(80_000, &|n| format!("@layer a{n};")),
            format!("{}body{{--x:0}}", "@layer a{".repeat(20_000)),
            // Deep in one thing and in another.
            many(99, &|n| {
                let (open, close) = ("var(--m,".repeat(24), ")".repeat(24));
                format!("body{{--a{n}:{open}var(--a{}){close}}}", n + 1)
            }) + "body{--x:var(--a0)}",
            "a{".repeat(100_000),
            format!("body {{ --x: {} }}", "(".repeat(100_000)),
            format!("body {{ --x: calc{} }}", "(".repeat(100_000)),
            format!("body {{ --x: {} }}", "color-mix(in srgb,".repeat(50_000)),
            format!("{} {{}}", ":not(".repeat(100_000)),
            format!("{} {{}}", ":is(a,".repeat(50_000)),
        ];
        for sheet in sheets {
            let start = std::time::Instant::now();
            let begins: String = sheet.chars().take(60).collect();
            let small = std::thread::Builder::new().stack_size(1024 * 1024);
            let read = small.spawn(move || color(&sheet)).unwrap();
            assert!(read.join().is_ok(), "{begins}");
            // Slow computers test this, and without optimizing.
            assert!(start.elapsed().as_secs() < 20, "{begins}");
        }
    }

    /// The same on a page with many elements, all of which these are for.
    #[test]
    fn does_not_run_away_on_a_real_page() {
        let many = |count: usize, part: &dyn Fn(usize) -> String| -> String {
            (0..count).map(part).collect()
        };
        let long = "a".repeat(1_000_000);
        let sheets = [
            format!("*{{{}}}", many(200_000, &|n| format!("--{n}:0;"))),
            format!("*{{{}}}", many(50_000, &|_| "font:1px a;".to_string())),
            format!("[class={long}] * * * * *{{--x:0}}"),
            format!("[class*={long} i],[class~={long}] * * *{{--x:0}}"),
            many(5000, &|n| {
                format!("div:has(div > p:not(.a{n})) *{{color:red}}")
            }),
        ];
        for sheet in sheets {
            let start = std::time::Instant::now();
            let begins: String = sheet.chars().take(60).collect();
            let dom = crate::theme::reader::page(true);
            let mut styles = Sheets::new(&[&sheet]).on(&dom, true);
            styles.text_color(dom.nodes.len() - 1);
            assert!(start.elapsed().as_secs() < 20, "{begins}");
            assert!(styles.variables.len() + styles.properties.len() <= MOST_SET);
        }
    }

    #[test]
    fn says_the_same_every_time() {
        let mut css = ":root { --a0: #111;".to_string();
        for index in 1..250 {
            css.push_str(&format!("--a{index}: var(--a{});", index - 1));
        }
        css.push_str("--x: var(--a249, #222) }");
        let first = color(&css);
        assert!((0..8).all(|_| color(&css) == first));
    }
}
