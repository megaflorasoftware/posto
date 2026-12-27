//! Tells whether a rule is for the page's root or its body, which is where
//! themes set their variables. Nothing else is in the page.

use super::lexer::{end_of, inside, parts, trim, Piece};
use std::rc::Rc;

/// The two elements there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Element {
    Root,
    Body,
}

/// How much a selector counts for beside others: IDs, then classes, then types.
pub type Weight = (u32, u32, u32);

/// The selectors of a rule. Those of a rule inside of another know that one's.
#[derive(Clone, Debug, Default)]
pub struct Selectors {
    any: Vec<Selector>,
    around: Option<Rc<Selectors>>,
}

/// Parts with what's between them, the last one first.
type Selector = Vec<(Vec<Test>, Combinator)>;

/// How a part relates to the one before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Combinator {
    Inside,
    DirectlyInside,
    /// Beside another element, which there is none of.
    Beside,
}

#[derive(Clone, Debug)]
enum Test {
    Any,
    Type(String),
    Class(String),
    /// An ID, which neither element has.
    Id,
    /// About the class as a whole, which is the only attribute there is: a sign
    /// before the `=`, and what comes after. `None` if there only has to be one.
    Classes(Option<(char, String)>),
    /// Another attribute.
    Attribute,
    Root,
    /// `&`, the rule around this one.
    Around,
    Is(Vec<Selector>),
    Where(Vec<Selector>),
    Not(Vec<Selector>),
    /// A state or place that these elements aren't in, with what it weighs.
    Never(Weight),
    /// The same for a part of an element, such as `::before`.
    Part,
}

/// Those that can't be true of the body of a page that's just there.
const STATES: &[&str] = &[
    "active",
    "any-link",
    "autofill",
    "checked",
    "default",
    "defined",
    "disabled",
    "empty",
    "enabled",
    "first-child",
    "first-of-type",
    "focus",
    "focus-visible",
    "focus-within",
    "fullscreen",
    "hover",
    "in-range",
    "indeterminate",
    "invalid",
    "last-child",
    "last-of-type",
    "link",
    "modal",
    "only-child",
    "only-of-type",
    "open",
    "optional",
    "out-of-range",
    "placeholder-shown",
    "popover-open",
    "read-only",
    "read-write",
    "required",
    "target",
    "user-invalid",
    "user-valid",
    "valid",
    "visited",
    "-webkit-autofill",
    "-webkit-any-link",
    "host",
    "corner-present",
    "decrement",
    "double-button",
    "end",
    "horizontal",
    "increment",
    "no-button",
    "single-button",
    "start",
    "vertical",
    "window-inactive",
    "picture-in-picture",
    "playing",
    "paused",
    "future",
    "past",
    "current",
];
/// Of those, the ones that are true of it.
const ALWAYS: &[&str] = &["defined", "read-only"];
const STATES_OF: &[&str] = &[
    "nth-child",
    "nth-last-child",
    "nth-of-type",
    "nth-last-of-type",
    "lang",
    "dir",
    "has",
    "host",
    "host-context",
    "state",
    "-webkit-any",
    "active-view-transition-type",
];
/// Parts of an element that are written like a state.
const OLD_PARTS: &[&str] = &["before", "after", "first-line", "first-letter"];

impl Selectors {
    /// `None` if any of it isn't CSS, which makes the whole rule void.
    pub fn read(pieces: &[Piece], around: Option<&Rc<Selectors>>) -> Option<Self> {
        let any = parts(pieces, ',')
            .into_iter()
            .map(|part| read_selector(part, around.is_some(), 0))
            .collect::<Option<_>>()?;
        Some(Self {
            any,
            around: around.cloned(),
        })
    }

    /// What the rule weighs for an element, if it's for that one.
    pub fn matches(&self, element: Element, classes: &[&str]) -> Option<Weight> {
        let page = Page {
            classes,
            around: self.around.as_deref(),
        };
        self.any
            .iter()
            .filter(|selector| page.matches(selector, element))
            .map(|selector| page.weight(selector))
            .max()
    }
}

struct Page<'a> {
    classes: &'a [&'a str],
    around: Option<&'a Selectors>,
}

impl Page<'_> {
    fn matches(&self, selector: &[(Vec<Test>, Combinator)], element: Element) -> bool {
        let Some(((tests, before), rest)) = selector.split_first() else {
            return true;
        };
        if !tests.iter().all(|test| self.passes(test, element)) {
            return false;
        }
        if rest.is_empty() {
            return true;
        }
        match (before, element) {
            (Combinator::Inside | Combinator::DirectlyInside, Element::Body) => {
                self.matches(rest, Element::Root)
            }
            _ => false,
        }
    }

    fn passes(&self, test: &Test, element: Element) -> bool {
        let any = |selectors: &[Selector]| {
            let mut selectors = selectors.iter();
            selectors.any(|selector| self.matches(selector, element))
        };
        match test {
            Test::Any => true,
            Test::Type(name) => match element {
                Element::Root => name == "html",
                Element::Body => name == "body",
            },
            Test::Class(name) => element == Element::Body && self.classes.contains(&name.as_str()),
            Test::Classes(wanted) => {
                element == Element::Body
                    && !self.classes.is_empty()
                    && wanted
                        .as_ref()
                        .is_none_or(|(sign, text)| self.classes_are(*sign, text))
            }
            Test::Root => element == Element::Root,
            Test::Around => match self.around {
                Some(around) => around.matches(element, self.classes).is_some(),
                None => element == Element::Root,
            },
            Test::Is(selectors) | Test::Where(selectors) => any(selectors),
            Test::Not(selectors) => !any(selectors),
            Test::Never(_) | Test::Id | Test::Attribute | Test::Part => false,
        }
    }

    fn classes_are(&self, sign: char, text: &str) -> bool {
        let all = self.classes.join(" ");
        match sign {
            '=' => all == text,
            '~' => self.classes.contains(&text),
            '|' => all == text || all.starts_with(&format!("{text}-")),
            _ if text.is_empty() => false,
            '^' => all.starts_with(text),
            '$' => all.ends_with(text),
            _ => all.contains(text),
        }
    }

    fn weight(&self, selector: &[(Vec<Test>, Combinator)]) -> Weight {
        let heaviest = |selectors: &[Selector]| {
            let weights = selectors.iter().map(|selector| self.weight(selector));
            weights.max().unwrap_or_default()
        };
        let tests = selector.iter().flat_map(|(tests, _)| tests);
        tests.fold((0, 0, 0), |sum, test| {
            let (ids, classes, types) = match test {
                Test::Any | Test::Where(_) => (0, 0, 0),
                Test::Type(_) | Test::Part => (0, 0, 1),
                Test::Class(_) | Test::Classes(_) | Test::Attribute | Test::Root => (0, 1, 0),
                Test::Id => (1, 0, 0),
                Test::Is(selectors) | Test::Not(selectors) => heaviest(selectors),
                Test::Never(weight) => *weight,
                Test::Around => self.around.map_or((0, 0, 0), |around| {
                    let page = Page {
                        classes: self.classes,
                        around: around.around.as_deref(),
                    };
                    let weights = around.any.iter().map(|selector| page.weight(selector));
                    weights.max().unwrap_or_default()
                }),
            };
            (sum.0 + ids, sum.1 + classes, sum.2 + types)
        })
    }
}

/// Selectors in selectors in selectors.
const DEEPEST: usize = 24;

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
            (Piece::Symbol('>'), None | Some(Combinator::Inside)) => {
                Some(Combinator::DirectlyInside)
            }
            (Piece::Symbol('+' | '~'), None | Some(Combinator::Inside)) => Some(Combinator::Beside),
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
        Piece::Hash(_) => Test::Id,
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
                Piece::Ident(_) => Some(at + 3),
                Piece::Function(_) => Some(end_of(pieces, at + 2)),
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
        Some((sign, value)) => match trim(value).first()? {
            Piece::Ident(text) | Piece::Text(text) => Some((sign, text.clone())),
            _ => return None,
        },
        None => None,
    };
    Some(match name.eq_ignore_ascii_case("class") {
        true => Test::Classes(wanted),
        false => Test::Attribute,
    })
}

fn read_state(pieces: &[Piece], at: usize, depth: usize) -> Option<(Test, usize)> {
    match pieces.get(at)? {
        Piece::Ident(name) => {
            let name = name.to_ascii_lowercase();
            let name = name.as_str();
            let test = match name {
                "root" => Test::Root,
                _ if OLD_PARTS.contains(&name) => Test::Part,
                // It weighs as much, and is always true.
                _ if ALWAYS.contains(&name) => Test::Not(vec![vec![(
                    vec![Test::Never((0, 1, 0))],
                    Combinator::Inside,
                )]]),
                _ if STATES.contains(&name) => Test::Never((0, 1, 0)),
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
                "is" | "matches" | "-webkit-any" => Test::Is(lenient()),
                "where" => Test::Where(lenient()),
                "not" => Test::Not(
                    parts(content, ',')
                        .into_iter()
                        .map(|part| read_selector(part, false, depth + 1))
                        .collect::<Option<_>>()?,
                ),
                "has" => {
                    let weigh = |part: &[Piece]| {
                        let part = match trim(part) {
                            [Piece::Symbol('>' | '+' | '~'), rest @ ..] => trim(rest),
                            part => part,
                        };
                        let page = Page {
                            classes: &[],
                            around: None,
                        };
                        Some(page.weight(&read_selector(part, false, depth + 1)?))
                    };
                    let weights: Option<Vec<_>> =
                        parts(content, ',').into_iter().map(weigh).collect();
                    Test::Never(weights?.into_iter().max_by(Ord::cmp)?)
                }
                name if STATES_OF.contains(&name) => Test::Never((0, 1, 0)),
                _ => return None,
            };
            Some((test, end_of(pieces, at)))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::lexer::split;
    use super::*;

    fn weight(selector: &str, element: Element) -> Option<Weight> {
        Selectors::read(&split(selector), None)?.matches(element, &["theme-dark"])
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
            ("body:has(.x)", None),
            ("body::before", None),
            ("body:hover", None),
            (".theme-dark .workspace", None),
            ("head + body", None),
            ("body[class]", Some((0, 1, 1))),
            ("[class*=dark]", Some((0, 1, 0))),
            ("[class ^= 'theme-l']", None),
            ("body[data-x]", None),
            ("body[3]", None),
            // One that isn't CSS spoils the others.
            ("body, :nonsense", None),
            ("body,", None),
            ("body >", None),
        ] {
            assert_eq!(weight(selector, Element::Body), expected, "{selector}");
        }
        assert_eq!(weight(":root", Element::Root), Some((0, 1, 0)));
        assert_eq!(weight(":root", Element::Body), None);
    }

    #[test]
    fn matches_rules_inside_of_others() {
        let nested = |around: &str, selector: &str| {
            let around = Rc::new(Selectors::read(&split(around), None)?);
            let inner = Selectors::read(&split(selector), Some(&around))?;
            inner.matches(Element::Body, &["theme-dark"])
        };
        assert_eq!(nested("body", "&.theme-dark"), Some((0, 1, 1)));
        assert_eq!(nested(".theme-dark", "body&"), Some((0, 1, 1)));
        assert_eq!(nested(":root", "body"), Some((0, 1, 1)));
        assert_eq!(nested(":root", "> body"), Some((0, 1, 1)));
        assert_eq!(nested("body", ".theme-dark"), None);
        assert_eq!(nested(".x", "&.theme-dark"), None);
    }
}
