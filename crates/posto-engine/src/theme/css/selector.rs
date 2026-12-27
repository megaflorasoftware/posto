//! Tells which elements of a page a rule is for.

use super::dom::Dom;
use super::lexer::{end_of, inside, parts, trim, Piece};
use std::cell::Cell;
use std::rc::Rc;

/// How much a selector counts for beside others: IDs, then classes, then types.
pub type Weight = (u32, u32, u32);

/// What the selectors of a rule come to on a page. It's worked out once, as rules
/// inside of this one may ask for it many times over.
#[derive(Clone, Debug, Default)]
pub struct Selectors {
    /// The elements it's for, in their order, with what it weighs for each.
    matched: Rc<[(usize, Weight)]>,
    /// Of any of them, whether or not it matches.
    heaviest: Weight,
}

/// Parts with how each relates to the one before it, the last one first.
type Selector = Vec<(Vec<Test>, Combinator)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Combinator {
    Inside,
    DirectlyInside,
    /// Right after another element.
    Next,
    /// Somewhere after another element.
    After,
}

#[derive(Clone, Debug)]
enum Test {
    Any,
    Type(String),
    Class(String),
    Id(String),
    /// A sign before the `=`, what comes after, and whether case matters. `None` if
    /// there only has to be one.
    Attribute(String, Option<(char, String, bool)>),
    Root,
    /// `&`, the rule around this one.
    Around,
    Is(Vec<Selector>),
    Where(Vec<Selector>),
    Not(Vec<Selector>),
    /// What's to be in it, or after it. Each starts with [`Test::SeenFrom`].
    Has(Vec<(Combinator, Selector)>),
    /// The element that a `:has()` is about.
    SeenFrom,
    /// Its place is some multiple of the first number, and the second.
    Nth {
        every: i64,
        from: i64,
        last: bool,
        of_type: bool,
    },
    Empty,
    Checked,
    Link,
    /// A state that no element of a page that's just there is in.
    Never,
    Always,
    /// A part of an element, such as `::before`.
    Part,
}

/// Those that aren't true of any element of a page that's just there.
const NEVER: &[&str] = &[
    "active",
    "autofill",
    "corner-present",
    "current",
    "decrement",
    "default",
    "disabled",
    "double-button",
    "end",
    "focus",
    "focus-visible",
    "focus-within",
    "fullscreen",
    "future",
    "horizontal",
    "host",
    "hover",
    "in-range",
    "increment",
    "indeterminate",
    "invalid",
    "modal",
    "no-button",
    "open",
    "optional",
    "out-of-range",
    "past",
    "paused",
    "picture-in-picture",
    "placeholder-shown",
    "playing",
    "popover-open",
    "read-write",
    "required",
    "single-button",
    "start",
    "target",
    "user-invalid",
    "user-valid",
    "valid",
    "vertical",
    "visited",
    "-webkit-autofill",
    "window-inactive",
];
const ALWAYS: &[&str] = &["defined", "enabled", "read-only"];
const NEVER_OF: &[&str] = &[
    "active-view-transition-type",
    "host",
    "host-context",
    "lang",
    "state",
];
/// Parts of an element that are written like a state.
const OLD_PARTS: &[&str] = &["before", "after", "first-line", "first-letter"];
/// The others. Browsers also take any that start with `-webkit-`.
const PARTS: &[&str] = &[
    "backdrop",
    "checkmark",
    "column",
    "cue",
    "details-content",
    "file-selector-button",
    "grammar-error",
    "highlight",
    "marker",
    "part",
    "picker",
    "picker-icon",
    "placeholder",
    "scroll-button",
    "scroll-marker",
    "scroll-marker-group",
    "search-text",
    "selection",
    "slotted",
    "spelling-error",
    "target-text",
    "view-transition",
    "view-transition-group",
    "view-transition-image-pair",
    "view-transition-new",
    "view-transition-old",
];
/// Selectors in selectors in selectors.
const DEEPEST: usize = 24;

/// A page to match selectors on, and how many more tests that may take. Real
/// themes take a few million.
pub struct Matcher<'a> {
    pub dom: &'a Dom,
    pub tests_left: Cell<usize>,
}

impl Selectors {
    /// `None` if any of it isn't CSS, which makes the whole rule void.
    pub fn read(pieces: &[Piece], around: Option<&Selectors>, matcher: &Matcher) -> Option<Self> {
        let any: Vec<Selector> = parts(pieces, ',')
            .into_iter()
            .map(|part| read_selector(part, around.is_some(), 0))
            .collect::<Option<_>>()?;
        let page = Page {
            dom: matcher.dom,
            tests_left: &matcher.tests_left,
            seen_from: Cell::new(None),
            around,
        };
        let weights: Vec<_> = any.iter().map(|selector| page.weight(selector)).collect();
        let mut matched = Vec::new();
        for node in 0..page.dom.nodes.len() {
            let mut found = None;
            for (selector, weight) in any.iter().zip(&weights) {
                if found < Some(*weight) && page.matches(selector, node) {
                    found = Some(*weight);
                }
            }
            matched.extend(found.map(|weight| (node, weight)));
        }
        Some(Self {
            matched: matched.into(),
            heaviest: weights.iter().copied().max().unwrap_or_default(),
        })
    }

    pub fn matched(&self) -> &[(usize, Weight)] {
        &self.matched
    }

    fn is_for(&self, node: usize) -> bool {
        self.matched
            .binary_search_by_key(&node, |(node, _)| *node)
            .is_ok()
    }
}

struct Page<'a> {
    dom: &'a Dom,
    tests_left: &'a Cell<usize>,
    seen_from: Cell<Option<usize>>,
    around: Option<&'a Selectors>,
}

impl Page<'_> {
    fn matches(&self, selector: &[(Vec<Test>, Combinator)], node: usize) -> bool {
        let Some(((tests, before), rest)) = selector.split_first() else {
            return true;
        };
        if !tests.iter().all(|test| self.passes(test, node)) {
            return false;
        }
        if rest.is_empty() {
            return true;
        }
        let here = &self.dom.nodes[node];
        let earlier = || self.dom.beside(node)[..here.place].iter().rev();
        match before {
            Combinator::DirectlyInside => {
                here.parent.is_some_and(|parent| self.matches(rest, parent))
            }
            Combinator::Inside => {
                let mut around = here.parent;
                while let Some(parent) = around {
                    if self.matches(rest, parent) {
                        return true;
                    }
                    around = self.dom.nodes[parent].parent;
                }
                false
            }
            Combinator::Next => earlier()
                .next()
                .is_some_and(|node| self.matches(rest, *node)),
            Combinator::After => earlier().any(|node| self.matches(rest, *node)),
        }
    }

    fn passes(&self, test: &Test, node: usize) -> bool {
        let Some(left) = self.tests_left.get().checked_sub(1) else {
            return false;
        };
        self.tests_left.set(left);
        let any = |selectors: &[Selector]| {
            let mut selectors = selectors.iter();
            selectors.any(|selector| self.matches(selector, node))
        };
        let here = &self.dom.nodes[node];
        let attribute = |wanted: &str| {
            let mut attributes = here.attributes.iter();
            attributes.find(|(name, _)| name == wanted)
        };
        match test {
            Test::Any | Test::Always => true,
            Test::Type(name) => here.tag == *name,
            Test::Class(name) => here.classes.contains(name),
            Test::Id(name) => attribute("id").is_some_and(|(_, id)| id == name),
            Test::Attribute(name, wanted) => {
                let classes =
                    (name == "class" && !here.classes.is_empty()).then(|| here.classes.join(" "));
                let value = classes.or_else(|| Some(attribute(name)?.1.clone()));
                value.is_some_and(|value| {
                    wanted
                        .as_ref()
                        .is_none_or(|(sign, text, exactly)| is(&value, *sign, text, *exactly))
                })
            }
            Test::Root => node == 0,
            Test::SeenFrom => self.seen_from.get() == Some(node),
            Test::Around => match self.around {
                Some(around) => around.is_for(node),
                None => node == 0,
            },
            Test::Is(selectors) | Test::Where(selectors) => any(selectors),
            Test::Not(selectors) => !any(selectors),
            Test::Has(selectors) => selectors
                .iter()
                .any(|(how, selector)| self.has(node, *how, selector)),
            Test::Nth {
                every,
                from,
                last,
                of_type,
            } => {
                let beside = self.dom.beside(node);
                let alike = |other: &&usize| !of_type || self.dom.nodes[**other].tag == here.tag;
                let place = match last {
                    false => beside[..=here.place].iter().filter(alike).count(),
                    true => beside[here.place..].iter().filter(alike).count(),
                };
                let Some(more) = (place as i64).checked_sub(*from) else {
                    return false;
                };
                match every {
                    0 => more == 0,
                    every => {
                        more.checked_rem(*every) == Some(0)
                            && more.checked_div(*every).is_some_and(|times| times >= 0)
                    }
                }
            }
            Test::Empty => here.children.is_empty(),
            Test::Checked => attribute("checked").is_some(),
            Test::Link => here.tag == "a" && attribute("href").is_some(),
            Test::Never | Test::Part => false,
        }
    }

    /// Whether there's an element that a selector is for, seen from this one. The
    /// selector itself starts with it.
    fn has(&self, node: usize, how: Combinator, selector: &Selector) -> bool {
        let here = &self.dom.nodes[node];
        let around = self.seen_from.replace(Some(node));
        let found = match how {
            Combinator::Inside | Combinator::DirectlyInside => {
                (here.children.iter()).any(|child| self.has_within(*child, selector))
            }
            Combinator::Next | Combinator::After => {
                let later = &self.dom.beside(node)[here.place + 1..];
                later.iter().any(|other| self.has_within(*other, selector))
            }
        };
        self.seen_from.set(around);
        found
    }

    fn has_within(&self, node: usize, selector: &Selector) -> bool {
        let mut children = self.dom.nodes[node].children.iter();
        self.matches(selector, node) || children.any(|child| self.has_within(*child, selector))
    }

    fn weight(&self, selector: &[(Vec<Test>, Combinator)]) -> Weight {
        let heaviest = |selectors: &[Selector]| {
            let weights = selectors.iter().map(|selector| self.weight(selector));
            weights.max().unwrap_or_default()
        };
        let tests = selector.iter().flat_map(|(tests, _)| tests);
        tests.fold((0, 0, 0), |sum, test| {
            let (ids, classes, types) = match test {
                Test::Any | Test::Where(_) | Test::SeenFrom => (0, 0, 0),
                Test::Type(_) | Test::Part => (0, 0, 1),
                Test::Id(_) => (1, 0, 0),
                Test::Is(selectors) | Test::Not(selectors) => heaviest(selectors),
                Test::Has(selectors) => {
                    let weights = selectors.iter().map(|(_, selector)| self.weight(selector));
                    weights.max().unwrap_or_default()
                }
                Test::Around => self.around.map_or((0, 0, 0), |around| around.heaviest),
                _ => (0, 1, 0),
            };
            // Rules in rules can come to more than there are numbers for.
            (
                sum.0.saturating_add(ids),
                sum.1.saturating_add(classes),
                sum.2.saturating_add(types),
            )
        })
    }
}

/// Whether an attribute's value is what a selector asks for. The text may be very
/// long, so this never goes through more of it than the value has.
fn is(value: &str, sign: char, text: &str, exactly: bool) -> bool {
    let (value, text) = (value.as_bytes(), text.as_bytes());
    let alike = |one: &[u8]| match exactly {
        true => one == text,
        false => one.eq_ignore_ascii_case(text),
    };
    let start = value.get(..text.len());
    match sign {
        '=' => alike(value),
        '~' => value.split(u8::is_ascii_whitespace).any(alike) && !text.is_empty(),
        '|' => start.is_some_and(alike) && matches!(value.get(text.len()), None | Some(b'-')),
        _ if text.is_empty() || text.len() > value.len() => false,
        '^' => start.is_some_and(alike),
        '$' => alike(&value[value.len() - text.len()..]),
        _ => value.windows(text.len()).any(alike),
    }
}

fn read_selector(pieces: &[Piece], nested: bool, depth: usize) -> Option<Selector> {
    let mut parts: Selector = Vec::new();
    let mut tests = Vec::new();
    let mut before = None;
    let mut at = 0;
    if pieces.is_empty() || depth > DEEPEST {
        return None;
    }
    while at < pieces.len() {
        let (combinator, next) = read_combinator(pieces, at);
        if let Some(combinator) = combinator {
            match tests.is_empty() {
                // One may start with it only inside of another rule.
                true if parts.is_empty() && before.is_none() && nested => {
                    parts.push((vec![Test::Around], Combinator::Inside));
                    before = Some(combinator);
                }
                true => return None,
                false => {
                    let link = before.unwrap_or(Combinator::Inside);
                    parts.push((std::mem::take(&mut tests), link));
                    before = Some(combinator);
                }
            }
            at = next;
            continue;
        }
        let end = end_of(pieces, at);
        at = read_test(pieces, at, end, &mut tests, depth)?;
    }
    if tests.is_empty() {
        return None;
    }
    parts.push((tests, before.unwrap_or(Combinator::Inside)));
    let mentions_around = |tests: &Vec<Test>| tests.iter().any(mentions_around);
    if nested && !parts.iter().any(|(tests, _)| mentions_around(tests)) {
        parts.insert(0, (vec![Test::Around], Combinator::Inside));
    }
    parts.reverse();
    Some(parts)
}

fn mentions_around(test: &Test) -> bool {
    match test {
        Test::Around => true,
        Test::Is(selectors) | Test::Where(selectors) | Test::Not(selectors) => selectors
            .iter()
            .flatten()
            .any(|(tests, _)| tests.iter().any(mentions_around)),
        _ => false,
    }
}

fn read_combinator(pieces: &[Piece], at: usize) -> (Option<Combinator>, usize) {
    let mut next = at;
    let mut found = None;
    while let Some(piece) = pieces.get(next) {
        found = match (piece, found) {
            (Piece::Space, found) => found.or(Some(Combinator::Inside)),
            (Piece::Symbol(symbol), None | Some(Combinator::Inside)) => match symbol {
                '>' => Some(Combinator::DirectlyInside),
                '+' => Some(Combinator::Next),
                '~' => Some(Combinator::After),
                _ => break,
            },
            _ => break,
        };
        next += 1;
    }
    (found, next)
}

/// Reads one test, and returns where the next starts.
fn read_test(
    pieces: &[Piece],
    at: usize,
    end: usize,
    tests: &mut Vec<Test>,
    depth: usize,
) -> Option<usize> {
    let test = match &pieces[at] {
        Piece::Symbol('*') => Test::Any,
        Piece::Symbol('&') => Test::Around,
        Piece::Ident(name) if tests.is_empty() => Test::Type(name.to_ascii_lowercase()),
        Piece::Hash(name) => Test::Id(name.clone()),
        Piece::Symbol('[') => read_attribute(inside(pieces, at))?,
        Piece::Symbol('.') => match pieces.get(at + 1)? {
            Piece::Ident(name) => {
                tests.push(Test::Class(name.clone()));
                return Some(at + 2);
            }
            _ => return None,
        },
        Piece::Symbol(':') if pieces.get(at + 1) == Some(&Piece::Symbol(':')) => {
            tests.push(Test::Part);
            return match pieces.get(at + 2)? {
                Piece::Ident(name) if is_part(name) => Some(at + 3),
                Piece::Function(name) if is_part(name) => Some(end_of(pieces, at + 2)),
                _ => None,
            };
        }
        Piece::Symbol(':') => {
            let (test, next) = read_state(pieces, at + 1, depth)?;
            tests.push(test);
            return Some(next);
        }
        _ => return None,
    };
    tests.push(test);
    Some(end)
}

fn is_part(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let known = |list: &[&str]| list.contains(&name.as_str());
    name.starts_with("-webkit-") || known(PARTS) || known(OLD_PARTS)
}

/// Reads what's in `[class*="theme"]`.
fn read_attribute(content: &[Piece]) -> Option<Test> {
    let (Piece::Ident(name), rest) = content.split_first()? else {
        return None;
    };
    let wanted = match trim(rest) {
        [] => None,
        [Piece::Symbol('='), value @ ..] => Some(('=', value)),
        [Piece::Symbol(sign @ ('~' | '|' | '^' | '$' | '*')), Piece::Symbol('='), value @ ..] => {
            Some((*sign, value))
        }
        _ => return None,
    };
    let wanted = match wanted {
        Some((sign, value)) => match trim(value) {
            [Piece::Ident(text) | Piece::Text(text), flag @ ..] => {
                let exactly = match trim(flag) {
                    [] => true,
                    [Piece::Ident(flag)] if flag.eq_ignore_ascii_case("s") => true,
                    [Piece::Ident(flag)] if flag.eq_ignore_ascii_case("i") => false,
                    _ => return None,
                };
                Some((sign, text.clone(), exactly))
            }
            _ => return None,
        },
        None => None,
    };
    Some(Test::Attribute(name.to_ascii_lowercase(), wanted))
}

fn read_state(pieces: &[Piece], at: usize, depth: usize) -> Option<(Test, usize)> {
    let nth = |every: i64, from: i64, last: bool, of_type: bool| Test::Nth {
        every,
        from,
        last,
        of_type,
    };
    match pieces.get(at)? {
        Piece::Ident(name) => {
            let name = name.to_ascii_lowercase();
            let name = name.as_str();
            let test = match name {
                "root" | "scope" => Test::Root,
                "first-child" => nth(0, 1, false, false),
                "last-child" => nth(0, 1, true, false),
                "first-of-type" => nth(0, 1, false, true),
                "last-of-type" => nth(0, 1, true, true),
                "only-child" | "only-of-type" => {
                    let of_type = name == "only-of-type";
                    Test::Not(vec![only_not(of_type, false), only_not(of_type, true)])
                }
                "empty" => Test::Empty,
                "checked" => Test::Checked,
                "link" | "any-link" | "-webkit-any-link" => Test::Link,
                _ if OLD_PARTS.contains(&name) => Test::Part,
                _ if ALWAYS.contains(&name) => Test::Always,
                _ if NEVER.contains(&name) => Test::Never,
                _ => return None,
            };
            Some((test, at + 1))
        }
        Piece::Function(name) => {
            let name = name.to_ascii_lowercase();
            let content = inside(pieces, at);
            // What can't be read is left out of these two, and not of others.
            let lenient = || {
                let selectors = parts(content, ',').into_iter();
                selectors
                    .filter_map(|part| read_selector(part, false, depth + 1))
                    .collect()
            };
            let test = match name.as_str() {
                "is" | "-webkit-any" => Test::Is(lenient()),
                "where" => Test::Where(lenient()),
                "not" => Test::Not(
                    parts(content, ',')
                        .into_iter()
                        .map(|part| read_selector(part, false, depth + 1))
                        .collect::<Option<_>>()?,
                ),
                "has" => Test::Has(
                    parts(content, ',')
                        .into_iter()
                        .map(|part| {
                            let (how, next) = read_combinator(part, 0);
                            let how = how.unwrap_or(Combinator::Inside);
                            let mut selector = read_selector(&part[next..], false, depth + 1)?;
                            selector.last_mut()?.1 = how;
                            selector.push((vec![Test::SeenFrom], Combinator::Inside));
                            Some((how, selector))
                        })
                        .collect::<Option<_>>()?,
                ),
                "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
                    let (every, from) = read_nth(content)?;
                    nth(every, from, name.contains("last"), name.ends_with("type"))
                }
                "dir" if matches!(content, [Piece::Ident(way)] if way.eq_ignore_ascii_case("ltr")) => {
                    Test::Always
                }
                "dir" => Test::Never,
                name if NEVER_OF.contains(&name) => Test::Never,
                _ => return None,
            };
            Some((test, end_of(pieces, at)))
        }
        _ => None,
    }
}

/// True of one that has another before it, or after it.
fn only_not(of_type: bool, last: bool) -> Selector {
    let first = Test::Nth {
        every: 0,
        from: 1,
        last,
        of_type,
    };
    let first = vec![vec![(vec![first], Combinator::Inside)]];
    vec![(vec![Test::Not(first)], Combinator::Inside)]
}

/// Reads `odd`, `3` and `2n + 1`. The pieces come apart in odd ways: `2n-1` is a
/// number with the unit `n-1`.
fn read_nth(content: &[Piece]) -> Option<(i64, i64)> {
    let mut text = String::new();
    for piece in content {
        match piece {
            Piece::Space => {}
            Piece::Ident(word) => text.push_str(word),
            Piece::Number(number) => {
                if !text.is_empty() && *number >= 0. && !text.ends_with(['+', '-']) {
                    text.push('+');
                }
                text.push_str(&number.to_string());
            }
            Piece::Dimension(number, unit) => text.push_str(&format!("{number}{unit}")),
            Piece::Symbol(sign @ ('+' | '-')) => text.push(*sign),
            _ => return None,
        }
    }
    let text = text.to_ascii_lowercase();
    match text.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    let Some((every, from)) = text.split_once('n') else {
        return Some((0, text.parse().ok()?));
    };
    let every = match every {
        "" | "+" => 1,
        "-" => -1,
        every => every.parse().ok()?,
    };
    let from = match from {
        "" => 0,
        from => from.trim_start_matches('+').parse().ok()?,
    };
    Some((every, from))
}

#[cfg(test)]
mod tests {
    use super::super::lexer::split;
    use super::*;

    const PAGE: &str = "html\n  head\n  body.theme-dark = body\n    ul\n      li = one\n      li.x = two\n      li = three\n    a[href=#] = link\n";

    fn weight_of(selector: &str, around: Option<&str>, name: &str) -> Option<Weight> {
        let dom = Dom::read(PAGE);
        let matcher = Matcher {
            dom: &dom,
            tests_left: Cell::new(100_000),
        };
        let around = match around {
            Some(around) => Some(Selectors::read(&split(around), None, &matcher)?),
            None => None,
        };
        let selectors = Selectors::read(&split(selector), around.as_ref(), &matcher)?;
        let node = if name == "root" { 0 } else { dom.named(name)? };
        let mut matched = selectors.matched().iter();
        matched
            .find(|(other, _)| *other == node)
            .map(|(_, weight)| *weight)
    }

    #[test]
    fn matches_the_body() {
        for (selector, expected) in [
            ("body", Some((0, 0, 1))),
            (".theme-dark", Some((0, 1, 0))),
            ("body.theme-dark, .theme-dark", Some((0, 1, 1))),
            (":root .theme-dark", Some((0, 2, 0))),
            ("html > body", Some((0, 0, 2))),
            ("body body", None),
            (".theme-light", None),
            ("*", Some((0, 0, 0))),
            ("body:not(.is-mobile)", Some((0, 1, 1))),
            ("body:not(.a, .theme-dark)", None),
            (":is(#x, body)", Some((1, 0, 0))),
            (":where(body)", Some((0, 0, 0))),
            ("body:has(.y)", None),
            ("body:has(.x)", Some((0, 1, 1))),
            ("body:has(> .x)", None),
            ("body::before", None),
            ("body:hover", None),
            ("head + body", Some((0, 0, 2))),
            ("html + body", None),
            ("body:last-child:first-of-type", Some((0, 2, 1))),
            ("body:first-child", None),
            ("body:only-of-type", Some((0, 1, 1))),
            ("body:only-child", None),
            ("[class*='DARK' i]", Some((0, 1, 0))),
            ("[class*='DARK']", None),
            ("body[class]", Some((0, 1, 1))),
            ("[class ^= 'theme-l']", None),
            ("body[data-x]", None),
            ("body[3]", None),
            // One that isn't CSS spoils the others.
            ("body, ::nonsense", None),
            ("body, :nonsense", None),
            ("body,", None),
            ("body >", None),
        ] {
            assert_eq!(weight_of(selector, None, "body"), expected, "{selector}");
        }
        assert_eq!(weight_of(":root", None, "root"), Some((0, 1, 0)));
        assert_eq!(weight_of(":root", None, "body"), None);
    }

    #[test]
    fn matches_by_place() {
        let names = |selector: &str| -> Vec<&str> {
            let all = ["one", "two", "three", "link"];
            all.into_iter()
                .filter(|name| weight_of(selector, None, name).is_some())
                .collect()
        };
        for (selector, expected) in [
            ("li:nth-child(odd)", &["one", "three"][..]),
            ("li:nth-child(2n)", &["two"]),
            ("li:nth-child(2n + 1)", &["one", "three"]),
            ("li:nth-child(2n-1)", &["one", "three"]),
            ("li:nth-child(n+2)", &["two", "three"]),
            ("li:nth-child(-n + 2)", &["one", "two"]),
            ("li:nth-last-child(1)", &["three"]),
            (".x + li", &["three"]),
            ("li ~ li", &["two", "three"]),
            ("li:has(+ .x)", &["one"]),
            ("a:any-link", &["link"]),
            ("ul ~ a[href^='#']", &["link"]),
            ("li:nth-child(x)", &[]),
        ] {
            assert_eq!(names(selector), expected, "{selector}");
        }
    }

    #[test]
    fn matches_rules_inside_of_others() {
        let nested = |around: &str, selector: &str| weight_of(selector, Some(around), "body");
        assert_eq!(nested("body", "&.theme-dark"), Some((0, 1, 1)));
        assert_eq!(nested(".theme-dark", "body&"), Some((0, 1, 1)));
        assert_eq!(nested(":root", "body"), Some((0, 1, 1)));
        assert_eq!(nested(":root", "> body"), Some((0, 1, 1)));
        assert_eq!(nested("body", ".theme-dark"), None);
        assert_eq!(nested(".x", "&.theme-dark"), None);
        assert_eq!(weight_of("li", Some("body"), "two"), Some((0, 0, 2)));
    }
}
