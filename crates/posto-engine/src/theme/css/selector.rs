//! Tells whether a rule is for the page's root or its body, which is where
//! themes set their variables. Nothing else is in the page.

use super::lexer::{end_of, inside, parts, trim, Piece};
/// The elements there are. Nothing is set on the head, but the body comes after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Element {
    Root,
    Head,
    Body,
}

/// How much a selector counts for beside others: IDs, then classes, then types.
pub type Weight = (u32, u32, u32);

/// What the selectors of a rule come to. It's worked out once, as rules inside
/// of this one may ask for it many times over.
#[derive(Clone, Copy, Debug, Default)]
pub struct Selectors {
    root: Option<Weight>,
    head: Option<Weight>,
    body: Option<Weight>,
    /// Of any of them, whether or not it matches.
    heaviest: Weight,
}

/// Parts with what's between them, the last one first.
type Selector = Vec<(Vec<Test>, Combinator)>;

/// How a part relates to the one before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Combinator {
    Inside,
    DirectlyInside,
    /// After another element. For the body, that's the head.
    After,
}

#[derive(Clone, Debug)]
enum Test {
    Any,
    Type(String),
    Class(String),
    /// An ID, which neither element has.
    Id,
    /// About the class as a whole, which is the only attribute there is: a sign
    /// before the `=`, what comes after, and whether case matters. `None` if there
    /// only has to be one.
    Classes(Option<(char, String, bool)>),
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
    /// One that all of them are in, or only the root, or only the body.
    Always,
    OnlyRoot,
    OnlyBody,
    /// The same for a part of an element, such as `::before`.
    Part,
}

/// Those that aren't true of any element of a page that's just there.
const NEVER: &[&str] = &[
    "active",
    "any-link",
    "autofill",
    "checked",
    "corner-present",
    "current",
    "decrement",
    "default",
    "disabled",
    "double-button",
    "empty",
    "enabled",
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
    "link",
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
    "-webkit-any-link",
    "-webkit-autofill",
    "window-inactive",
];
const ALWAYS: &[&str] = &[
    "defined",
    "first-of-type",
    "last-of-type",
    "only-of-type",
    "read-only",
];
const NEVER_OF: &[&str] = &[
    "active-view-transition-type",
    "host",
    "host-context",
    "lang",
    "nth-child",
    "nth-last-child",
    "nth-last-of-type",
    "nth-of-type",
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

impl Selectors {
    /// `None` if any of it isn't CSS, which makes the whole rule void.
    pub fn read(pieces: &[Piece], around: Option<&Selectors>, classes: &[&str]) -> Option<Self> {
        let any: Vec<Selector> = parts(pieces, ',')
            .into_iter()
            .map(|part| read_selector(part, around.is_some(), 0))
            .collect::<Option<_>>()?;
        let page = Page { classes, around };
        let weights: Vec<_> = any.iter().map(|selector| page.weight(selector)).collect();
        let of = |element: Element| {
            let mut found = None;
            for (selector, weight) in any.iter().zip(&weights) {
                if found < Some(*weight) && page.matches(selector, element) {
                    found = Some(*weight);
                }
            }
            found
        };
        Some(Self {
            root: of(Element::Root),
            head: of(Element::Head),
            body: of(Element::Body),
            heaviest: weights.iter().copied().max().unwrap_or_default(),
        })
    }

    /// What the rule weighs for an element, if it's for that one.
    pub fn matches(&self, element: Element) -> Option<Weight> {
        match element {
            Element::Root => self.root,
            Element::Head => self.head,
            Element::Body => self.body,
        }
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
            (Combinator::Inside | Combinator::DirectlyInside, Element::Head | Element::Body) => {
                self.matches(rest, Element::Root)
            }
            (Combinator::After, Element::Body) => self.matches(rest, Element::Head),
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
                Element::Head => name == "head",
                Element::Body => name == "body",
            },
            Test::Class(name) => element == Element::Body && self.classes.contains(&name.as_str()),
            Test::Classes(wanted) => {
                element == Element::Body
                    && !self.classes.is_empty()
                    && wanted
                        .as_ref()
                        .is_none_or(|(sign, text, exactly)| self.classes_are(*sign, text, *exactly))
            }
            Test::Root => element == Element::Root,
            Test::Around => match self.around {
                Some(around) => around.matches(element).is_some(),
                None => element == Element::Root,
            },
            Test::Is(selectors) | Test::Where(selectors) => any(selectors),
            Test::Not(selectors) => !any(selectors),
            Test::Always => true,
            Test::OnlyRoot => element == Element::Root,
            Test::OnlyBody => element != Element::Head,
            Test::Never(_) | Test::Id | Test::Attribute | Test::Part => false,
        }
    }

    fn classes_are(&self, sign: char, text: &str, exactly: bool) -> bool {
        let mut all = self.classes.join(" ");
        let mut text = text.to_string();
        if !exactly {
            all.make_ascii_lowercase();
            text.make_ascii_lowercase();
        }
        let text = text.as_str();
        match sign {
            '=' => all == text,
            '~' => all.split(' ').any(|class| class == text),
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
                Test::Always | Test::OnlyRoot | Test::OnlyBody => (0, 1, 0),
                Test::Id => (1, 0, 0),
                Test::Is(selectors) | Test::Not(selectors) => heaviest(selectors),
                Test::Never(weight) => *weight,
                Test::Around => self.around.map_or((0, 0, 0), |around| around.heaviest),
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
            (Piece::Symbol('+' | '~'), None | Some(Combinator::Inside)) => Some(Combinator::After),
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
                "root" | "scope" => Test::Root,
                "only-child" => Test::OnlyRoot,
                "first-child" => Test::Not(vec![vec![(
                    vec![Test::Type("body".to_string())],
                    Combinator::Inside,
                )]]),
                "last-child" => Test::OnlyBody,
                _ if OLD_PARTS.contains(&name) => Test::Part,
                _ if ALWAYS.contains(&name) => Test::Always,
                _ if NEVER.contains(&name) => Test::Never((0, 1, 0)),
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
                "dir" if matches!(content, [Piece::Ident(way)] if way.eq_ignore_ascii_case("ltr")) => {
                    Test::Always
                }
                "dir" => Test::Never((0, 1, 0)),
                name if NEVER_OF.contains(&name) => Test::Never((0, 1, 0)),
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
        Selectors::read(&split(selector), None, &["theme-dark"])?.matches(element)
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
            ("head + body", Some((0, 0, 2))),
            ("html + body", None),
            ("body:last-child:first-of-type", Some((0, 2, 1))),
            ("body:first-child", None),
            ("[class*='DARK' i]", Some((0, 1, 0))),
            ("[class*='DARK']", None),
            ("body, ::nonsense", None),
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
            let classes = &["theme-dark"];
            let around = Selectors::read(&split(around), None, classes)?;
            Selectors::read(&split(selector), Some(&around), classes)?.matches(Element::Body)
        };
        assert_eq!(nested("body", "&.theme-dark"), Some((0, 1, 1)));
        assert_eq!(nested(".theme-dark", "body&"), Some((0, 1, 1)));
        assert_eq!(nested(":root", "body"), Some((0, 1, 1)));
        assert_eq!(nested(":root", "> body"), Some((0, 1, 1)));
        assert_eq!(nested("body", ".theme-dark"), None);
        assert_eq!(nested(".x", "&.theme-dark"), None);
    }
}
