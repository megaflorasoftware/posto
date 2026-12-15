//! A port of linkifyjs 4.3.3, the URL finder behind TipTap's Link extension
//! (autolink, the URL paste rule and link-on-paste). It keeps linkify's two
//! state machines as they are built in `linkify.mjs`: a character scanner
//! that knows every IANA top-level domain, and a token parser that groups
//! scanner tokens into URLs and email addresses. Building them the same way
//! matters because several states start as copies of others, so the order
//! of construction decides what they accept.
//!
//! Offsets are UTF-8 bytes into the input instead of UTF-16 units. No custom
//! schemes or plugins are registered, as in the editor.

use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;

type Tok = &'static str;
type Id = usize;

const WORD: Tok = "WORD";
const UWORD: Tok = "UWORD";
const ASCIINUMERICAL: Tok = "ASCIINUMERICAL";
const ALPHANUMERICAL: Tok = "ALPHANUMERICAL";
const LOCALHOST: Tok = "LOCALHOST";
const TLD: Tok = "TLD";
const UTLD: Tok = "UTLD";
const SCHEME: Tok = "SCHEME";
const SLASH_SCHEME: Tok = "SLASH_SCHEME";
const NUM: Tok = "NUM";
const WS: Tok = "WS";
const NL: Tok = "NL";
const OPENBRACE: Tok = "OPENBRACE";
const CLOSEBRACE: Tok = "CLOSEBRACE";
const OPENBRACKET: Tok = "OPENBRACKET";
const CLOSEBRACKET: Tok = "CLOSEBRACKET";
const OPENPAREN: Tok = "OPENPAREN";
const CLOSEPAREN: Tok = "CLOSEPAREN";
const OPENANGLEBRACKET: Tok = "OPENANGLEBRACKET";
const CLOSEANGLEBRACKET: Tok = "CLOSEANGLEBRACKET";
const FULLWIDTHLEFTPAREN: Tok = "FULLWIDTHLEFTPAREN";
const FULLWIDTHRIGHTPAREN: Tok = "FULLWIDTHRIGHTPAREN";
const LEFTCORNERBRACKET: Tok = "LEFTCORNERBRACKET";
const RIGHTCORNERBRACKET: Tok = "RIGHTCORNERBRACKET";
const LEFTWHITECORNERBRACKET: Tok = "LEFTWHITECORNERBRACKET";
const RIGHTWHITECORNERBRACKET: Tok = "RIGHTWHITECORNERBRACKET";
const FULLWIDTHLESSTHAN: Tok = "FULLWIDTHLESSTHAN";
const FULLWIDTHGREATERTHAN: Tok = "FULLWIDTHGREATERTHAN";
const AMPERSAND: Tok = "AMPERSAND";
const APOSTROPHE: Tok = "APOSTROPHE";
const ASTERISK: Tok = "ASTERISK";
const AT: Tok = "AT";
const BACKSLASH: Tok = "BACKSLASH";
const BACKTICK: Tok = "BACKTICK";
const CARET: Tok = "CARET";
const COLON: Tok = "COLON";
const COMMA: Tok = "COMMA";
const DOLLAR: Tok = "DOLLAR";
const DOT: Tok = "DOT";
const EQUALS: Tok = "EQUALS";
const EXCLAMATION: Tok = "EXCLAMATION";
const HYPHEN: Tok = "HYPHEN";
const PERCENT: Tok = "PERCENT";
const PIPE: Tok = "PIPE";
const PLUS: Tok = "PLUS";
const POUND: Tok = "POUND";
const QUERY: Tok = "QUERY";
const QUOTE: Tok = "QUOTE";
const FULLWIDTHMIDDLEDOT: Tok = "FULLWIDTHMIDDLEDOT";
const SEMI: Tok = "SEMI";
const SLASH: Tok = "SLASH";
const TILDE: Tok = "TILDE";
const UNDERSCORE: Tok = "UNDERSCORE";
const EMOJI: Tok = "EMOJI";
const SYM: Tok = "SYM";

// Scanner group names.
const G_NUMERIC: &str = "numeric";
const G_ASCII: &str = "ascii";
const G_ALPHA: &str = "alpha";
const G_ASCIINUMERIC: &str = "asciinumeric";
const G_ALPHANUMERIC: &str = "alphanumeric";
const G_DOMAIN: &str = "domain";
const G_EMOJI: &str = "emoji";
const G_SCHEME: &str = "scheme";
const G_SLASHSCHEME: &str = "slashscheme";
const G_WHITESPACE: &str = "whitespace";
const G_TLD: &str = "tld";
const G_UTLD: &str = "utld";

/// The character classes linkify's scanner transitions test with regexes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    AsciiLetter,
    Letter,
    Emoji,
    Digit,
    Space,
}

fn letter_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\p{L}").unwrap_or_else(|_| Regex::new("[a-zA-Z]").expect("ascii class"))
    })
}

fn emoji_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\p{Emoji}")
            .unwrap_or_else(|_| Regex::new("[\u{1F300}-\u{1FAFF}]").expect("emoji range"))
    })
}

/// JavaScript's `\s`.
pub(crate) fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{B}' | '\u{C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

impl Class {
    fn test(self, c: char) -> bool {
        match self {
            Class::AsciiLetter => c.is_ascii_lowercase(),
            Class::Digit => c.is_ascii_digit(),
            Class::Space => is_js_space(c),
            Class::Letter => {
                let mut buf = [0u8; 4];
                letter_regex().is_match(c.encode_utf8(&mut buf))
            }
            Class::Emoji => {
                let mut buf = [0u8; 4];
                emoji_regex().is_match(c.encode_utf8(&mut buf))
            }
        }
    }
}

/// One state of a linkify state machine: exact transitions, predicate
/// transitions tried in order (a `None` target is skipped), a default and
/// the token it accepts.
#[derive(Clone, Debug)]
struct State<K, P, T> {
    j: HashMap<K, Id>,
    jr: Vec<(P, Option<Id>)>,
    jd: Option<Id>,
    t: Option<T>,
}

impl<K, P, T> State<K, P, T> {
    fn new(t: Option<T>) -> Self {
        State {
            j: HashMap::new(),
            jr: Vec::new(),
            jd: None,
            t,
        }
    }
}

/// What a transition leads to: an existing state, or a new state that
/// accepts a token (or nothing).
enum Next<T> {
    State(Id),
    Token(Option<T>),
}

type Groups = HashMap<&'static str, Vec<Tok>>;

fn add_to_groups(t: Tok, flags: &[&'static str], groups: &mut Groups) {
    let mut flags: Vec<&'static str> = flags.to_vec();
    let has = |flags: &Vec<&'static str>, name: &str| flags.contains(&name);
    // The implications run in this order in linkify, each seeing the
    // previous ones.
    if has(&flags, G_NUMERIC) {
        flags.push(G_ASCIINUMERIC);
        flags.push(G_ALPHANUMERIC);
    }
    if has(&flags, G_ASCII) {
        flags.push(G_ASCIINUMERIC);
        flags.push(G_ALPHA);
    }
    if has(&flags, G_ASCIINUMERIC) {
        flags.push(G_ALPHANUMERIC);
    }
    if has(&flags, G_ALPHA) {
        flags.push(G_ALPHANUMERIC);
    }
    if has(&flags, G_ALPHANUMERIC) {
        flags.push(G_DOMAIN);
    }
    if has(&flags, G_EMOJI) {
        flags.push(G_DOMAIN);
    }
    for flag in flags {
        let group = groups.entry(flag).or_default();
        if !group.contains(&t) {
            group.push(t);
        }
    }
}

fn flags_for_token(t: Tok, groups: &Groups) -> Vec<&'static str> {
    groups
        .iter()
        .filter(|(_, members)| members.contains(&t))
        .map(|(name, _)| *name)
        .collect()
}

/// The scanner machine: states over characters.
struct Scanner {
    states: Vec<State<char, Class, Tok>>,
    groups: Groups,
}

impl Scanner {
    fn add(&mut self, t: Option<Tok>) -> Id {
        self.states.push(State::new(t));
        self.states.len() - 1
    }

    fn go(&self, state: Id, input: char) -> Option<Id> {
        let s = &self.states[state];
        if let Some(next) = s.j.get(&input) {
            return Some(*next);
        }
        for (class, next) in &s.jr {
            if let Some(next) = next {
                if class.test(input) {
                    return Some(*next);
                }
            }
        }
        s.jd
    }

    fn tt(&mut self, state: Id, input: char, next: Next<Tok>, flags: &[&'static str]) -> Id {
        let t = match next {
            Next::State(id) => {
                self.states[state].j.insert(input, id);
                return id;
            }
            Next::Token(t) => t,
        };
        let next_state = match self.go(state, input) {
            Some(template) => {
                let copy = self.states[template].clone();
                self.states.push(copy);
                self.states.len() - 1
            }
            None => self.add(None),
        };
        if let Some(t) = t {
            match self.states[next_state].t {
                Some(old) => {
                    let mut all = flags_for_token(old, &self.groups);
                    all.extend_from_slice(flags);
                    add_to_groups(t, &all, &mut self.groups);
                }
                None => {
                    if !flags.is_empty() {
                        add_to_groups(t, flags, &mut self.groups);
                    }
                }
            }
            self.states[next_state].t = Some(t);
        }
        self.states[state].j.insert(input, next_state);
        next_state
    }

    fn tr(&mut self, state: Id, class: Class, next: Next<Tok>, flags: &[&'static str]) -> Id {
        let next_state = match next {
            Next::State(id) => id,
            Next::Token(t) => {
                let id = self.add(t);
                if let Some(t) = t {
                    if !flags.is_empty() {
                        add_to_groups(t, flags, &mut self.groups);
                    }
                }
                id
            }
        };
        self.states[state].jr.push((class, Some(next_state)));
        next_state
    }

    fn ts(&mut self, state: Id, input: &str, next: Next<Tok>, flags: &[&'static str]) -> Id {
        let chars: Vec<char> = input.chars().collect();
        let Some((last, rest)) = chars.split_last() else {
            return state;
        };
        let mut state = state;
        for c in rest {
            state = self.tt(state, *c, Next::Token(None), &[]);
        }
        self.tt(state, *last, next, flags)
    }

    fn fastts(
        &mut self,
        state: Id,
        input: &str,
        t: Tok,
        defaultt: Tok,
        jr: &[(Class, Option<Id>)],
    ) {
        let chars: Vec<char> = input.chars().collect();
        let Some((last, rest)) = chars.split_last() else {
            return;
        };
        let mut state = state;
        for c in rest {
            let next = match self.states[state].j.get(c) {
                Some(next) => *next,
                None => {
                    let id = self.add(Some(defaultt));
                    self.states[id].jr = jr.to_vec();
                    self.states[state].j.insert(*c, id);
                    id
                }
            };
            state = next;
        }
        let id = self.add(Some(t));
        self.states[id].jr = jr.to_vec();
        self.states[state].j.insert(*last, id);
    }
}

fn decode_tlds(encoded: &str) -> Vec<String> {
    let chars: Vec<char> = encoded.chars().collect();
    let mut words = Vec::new();
    let mut stack: Vec<char> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let mut digits = 0;
        while chars.get(i + digits).is_some_and(char::is_ascii_digit) {
            digits += 1;
        }
        if digits > 0 {
            words.push(stack.iter().collect());
            let count: usize = chars[i..i + digits]
                .iter()
                .collect::<String>()
                .parse()
                .unwrap_or(0);
            for _ in 0..count {
                stack.pop();
            }
            i += digits;
        } else {
            stack.push(chars[i]);
            i += 1;
        }
    }
    words
}

const START: Id = 0;

fn build_scanner() -> Scanner {
    let mut s = Scanner {
        states: Vec::new(),
        groups: Groups::new(),
    };
    let start = s.add(None);
    let symbols: [(char, Tok); 41] = [
        ('\'', APOSTROPHE),
        ('{', OPENBRACE),
        ('}', CLOSEBRACE),
        ('[', OPENBRACKET),
        (']', CLOSEBRACKET),
        ('(', OPENPAREN),
        (')', CLOSEPAREN),
        ('<', OPENANGLEBRACKET),
        ('>', CLOSEANGLEBRACKET),
        ('（', FULLWIDTHLEFTPAREN),
        ('）', FULLWIDTHRIGHTPAREN),
        ('「', LEFTCORNERBRACKET),
        ('」', RIGHTCORNERBRACKET),
        ('『', LEFTWHITECORNERBRACKET),
        ('』', RIGHTWHITECORNERBRACKET),
        ('＜', FULLWIDTHLESSTHAN),
        ('＞', FULLWIDTHGREATERTHAN),
        ('&', AMPERSAND),
        ('*', ASTERISK),
        ('@', AT),
        ('`', BACKTICK),
        ('^', CARET),
        (':', COLON),
        (',', COMMA),
        ('$', DOLLAR),
        ('.', DOT),
        ('=', EQUALS),
        ('!', EXCLAMATION),
        ('-', HYPHEN),
        ('%', PERCENT),
        ('|', PIPE),
        ('+', PLUS),
        ('#', POUND),
        ('?', QUERY),
        ('"', QUOTE),
        ('/', SLASH),
        (';', SEMI),
        ('~', TILDE),
        ('_', UNDERSCORE),
        ('\\', BACKSLASH),
        ('・', FULLWIDTHMIDDLEDOT),
    ];
    for (c, t) in symbols {
        s.tt(start, c, Next::Token(Some(t)), &[]);
    }
    let num = s.tr(start, Class::Digit, Next::Token(Some(NUM)), &[G_NUMERIC]);
    s.tr(num, Class::Digit, Next::State(num), &[]);
    let asciinumeric = s.tr(
        num,
        Class::AsciiLetter,
        Next::Token(Some(ASCIINUMERICAL)),
        &[G_ASCIINUMERIC],
    );
    let alphanumeric = s.tr(
        num,
        Class::Letter,
        Next::Token(Some(ALPHANUMERICAL)),
        &[G_ALPHANUMERIC],
    );

    let word = s.tr(
        start,
        Class::AsciiLetter,
        Next::Token(Some(WORD)),
        &[G_ASCII],
    );
    s.tr(word, Class::Digit, Next::State(asciinumeric), &[]);
    s.tr(word, Class::AsciiLetter, Next::State(word), &[]);
    s.tr(asciinumeric, Class::Digit, Next::State(asciinumeric), &[]);
    s.tr(
        asciinumeric,
        Class::AsciiLetter,
        Next::State(asciinumeric),
        &[],
    );

    let uword = s.tr(start, Class::Letter, Next::Token(Some(UWORD)), &[G_ALPHA]);
    s.tr(uword, Class::AsciiLetter, Next::Token(None), &[]);
    s.tr(uword, Class::Digit, Next::State(alphanumeric), &[]);
    s.tr(uword, Class::Letter, Next::State(uword), &[]);
    s.tr(alphanumeric, Class::Digit, Next::State(alphanumeric), &[]);
    s.tr(alphanumeric, Class::AsciiLetter, Next::Token(None), &[]);
    s.tr(alphanumeric, Class::Letter, Next::Token(None), &[]);

    let nl = s.tt(start, '\n', Next::Token(Some(NL)), &[G_WHITESPACE]);
    let cr = s.tt(start, '\r', Next::Token(Some(WS)), &[G_WHITESPACE]);
    let ws = s.tr(start, Class::Space, Next::Token(Some(WS)), &[G_WHITESPACE]);
    s.tt(start, '\u{FFFC}', Next::State(ws), &[]);
    s.tt(cr, '\n', Next::State(nl), &[]);
    s.tt(cr, '\u{FFFC}', Next::State(ws), &[]);
    s.tr(cr, Class::Space, Next::State(ws), &[]);
    s.tt(ws, '\r', Next::Token(None), &[]);
    s.tt(ws, '\n', Next::Token(None), &[]);
    s.tr(ws, Class::Space, Next::State(ws), &[]);
    s.tt(ws, '\u{FFFC}', Next::State(ws), &[]);

    let emoji = s.tr(start, Class::Emoji, Next::Token(Some(EMOJI)), &[G_EMOJI]);
    s.tt(emoji, '#', Next::Token(None), &[]);
    s.tr(emoji, Class::Emoji, Next::State(emoji), &[]);
    s.tt(emoji, '\u{FE0F}', Next::State(emoji), &[]);
    let joiner = s.tt(emoji, '\u{200D}', Next::Token(None), &[]);
    s.tt(joiner, '#', Next::Token(None), &[]);
    s.tr(joiner, Class::Emoji, Next::State(emoji), &[]);

    let wordjr = [
        (Class::AsciiLetter, Some(word)),
        (Class::Digit, Some(asciinumeric)),
    ];
    let uwordjr = [
        (Class::AsciiLetter, None),
        (Class::Letter, Some(uword)),
        (Class::Digit, Some(alphanumeric)),
    ];
    for tld in decode_tlds(tlds::ENCODED_TLDS) {
        s.fastts(start, &tld, TLD, WORD, &wordjr);
    }
    for tld in decode_tlds(tlds::ENCODED_UTLDS) {
        s.fastts(start, &tld, UTLD, UWORD, &uwordjr);
    }
    add_to_groups(TLD, &[G_TLD, G_ASCII], &mut s.groups);
    add_to_groups(UTLD, &[G_UTLD, G_ALPHA], &mut s.groups);

    s.fastts(start, "file", SCHEME, WORD, &wordjr);
    s.fastts(start, "mailto", SCHEME, WORD, &wordjr);
    s.fastts(start, "http", SLASH_SCHEME, WORD, &wordjr);
    s.fastts(start, "https", SLASH_SCHEME, WORD, &wordjr);
    s.fastts(start, "ftp", SLASH_SCHEME, WORD, &wordjr);
    s.fastts(start, "ftps", SLASH_SCHEME, WORD, &wordjr);
    add_to_groups(SCHEME, &[G_SCHEME, G_ASCII], &mut s.groups);
    add_to_groups(SLASH_SCHEME, &[G_SLASHSCHEME, G_ASCII], &mut s.groups);

    s.ts(start, "localhost", Next::Token(Some(LOCALHOST)), &[G_ASCII]);

    let sym = s.add(Some(SYM));
    s.states[start].jd = Some(sym);
    debug_assert_eq!(start, START);
    s
}

/// A scanner token: its type and byte range in the input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Token {
    t: Tok,
    s: usize,
    e: usize,
}

fn scan(scanner: &Scanner, text: &str) -> Vec<Token> {
    // Only A-Z is lowered, as in linkify: full lowercasing would change
    // lengths for some scripts.
    let chars: Vec<(usize, char)> = text
        .char_indices()
        .map(|(i, c)| (i, c.to_ascii_lowercase()))
        .collect();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let mut state = START;
        let mut cursor = index;
        let mut latest: Option<(Tok, usize)> = None;
        while cursor < chars.len() {
            let Some(next) = scanner.go(state, chars[cursor].1) else {
                break;
            };
            state = next;
            cursor += 1;
            if let Some(t) = scanner.states[state].t {
                latest = Some((t, cursor));
            }
        }
        // Every first character reaches an accepting state in linkify's
        // machine; fall back to a one-character symbol all the same.
        let (t, end) = latest.unwrap_or((SYM, index + 1));
        let start = chars[index].0;
        let stop = chars.get(end).map_or(text.len(), |(offset, _)| *offset);
        tokens.push(Token {
            t,
            s: start,
            e: stop,
        });
        index = end;
    }
    tokens
}

/// What a run of tokens became.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Url,
    Email,
    Nl,
    Text,
}

struct Parser {
    states: Vec<State<Tok, (), Kind>>,
}

impl Parser {
    fn add(&mut self, t: Option<Kind>) -> Id {
        self.states.push(State::new(t));
        self.states.len() - 1
    }

    fn go(&self, state: Id, input: Tok) -> Option<Id> {
        let s = &self.states[state];
        s.j.get(input).copied().or(s.jd)
    }

    /// `tt` with an existing target, or (`None`) a fresh state copied from
    /// wherever `input` led before.
    fn tt(&mut self, state: Id, input: Tok, next: Option<Id>) -> Id {
        if let Some(next) = next {
            self.states[state].j.insert(input, next);
            return next;
        }
        let next_state = match self.go(state, input) {
            Some(template) => {
                let copy = self.states[template].clone();
                self.states.push(copy);
                self.states.len() - 1
            }
            None => self.add(None),
        };
        self.states[state].j.insert(input, next_state);
        next_state
    }

    fn ta(&mut self, state: Id, inputs: &[Tok], next: Id) {
        for input in inputs {
            self.tt(state, input, Some(next));
        }
    }
}

fn build_parser(groups: &Groups) -> Parser {
    let group = |name: &str| groups.get(name).cloned().unwrap_or_default();
    let domain = group(G_DOMAIN);
    let mut qs_accepting = domain.clone();
    qs_accepting.extend_from_slice(&[
        AMPERSAND, ASTERISK, AT, BACKSLASH, BACKTICK, CARET, DOLLAR, EQUALS, HYPHEN, NUM, PERCENT,
        PIPE, PLUS, POUND, SLASH, SYM, TILDE, UNDERSCORE,
    ]);
    let qs_non_accepting = [
        APOSTROPHE,
        COLON,
        COMMA,
        DOT,
        EXCLAMATION,
        PERCENT,
        QUERY,
        QUOTE,
        SEMI,
        OPENANGLEBRACKET,
        CLOSEANGLEBRACKET,
        OPENBRACE,
        CLOSEBRACE,
        CLOSEBRACKET,
        OPENBRACKET,
        OPENPAREN,
        CLOSEPAREN,
        FULLWIDTHLEFTPAREN,
        FULLWIDTHRIGHTPAREN,
        LEFTCORNERBRACKET,
        RIGHTCORNERBRACKET,
        LEFTWHITECORNERBRACKET,
        RIGHTWHITECORNERBRACKET,
        FULLWIDTHLESSTHAN,
        FULLWIDTHGREATERTHAN,
    ];
    let localpart_accepting = [
        AMPERSAND, APOSTROPHE, ASTERISK, BACKSLASH, BACKTICK, CARET, DOLLAR, EQUALS, HYPHEN,
        OPENBRACE, CLOSEBRACE, PERCENT, PIPE, PLUS, POUND, QUERY, SLASH, SYM, TILDE, UNDERSCORE,
    ];
    let tld = group(G_TLD);
    let utld = group(G_UTLD);
    let scheme = group(G_SCHEME);
    let slashscheme = group(G_SLASHSCHEME);
    let numeric = group(G_NUMERIC);

    let mut p = Parser { states: Vec::new() };
    let start = p.add(None);
    let localpart = p.tt(start, TILDE, None);
    p.ta(localpart, &localpart_accepting, localpart);
    p.ta(localpart, &domain, localpart);
    let domain_state = p.add(None);
    let scheme_state = p.add(None);
    let slash_scheme = p.add(None);
    p.ta(start, &domain, domain_state);
    p.ta(start, &scheme, scheme_state);
    p.ta(start, &slashscheme, slash_scheme);

    p.ta(domain_state, &localpart_accepting, localpart);
    p.ta(domain_state, &domain, domain_state);
    let localpart_at = p.tt(domain_state, AT, None);
    p.tt(localpart, AT, Some(localpart_at));
    p.tt(scheme_state, AT, Some(localpart_at));
    p.tt(slash_scheme, AT, Some(localpart_at));
    let localpart_dot = p.tt(localpart, DOT, None);
    p.ta(localpart_dot, &localpart_accepting, localpart);
    p.ta(localpart_dot, &domain, localpart);
    let email_domain = p.add(None);
    p.ta(localpart_at, &domain, email_domain);
    p.ta(email_domain, &domain, email_domain);
    let email_domain_dot = p.tt(email_domain, DOT, None);
    p.ta(email_domain_dot, &domain, email_domain);
    let email = p.add(Some(Kind::Email));
    p.ta(email_domain_dot, &tld, email);
    p.ta(email_domain_dot, &utld, email);
    p.tt(localpart_at, LOCALHOST, Some(email));

    let email_domain_hyphen = p.tt(email_domain, HYPHEN, None);
    p.tt(email_domain_hyphen, HYPHEN, Some(email_domain_hyphen));
    p.ta(email_domain_hyphen, &domain, email_domain);
    p.ta(email, &domain, email_domain);
    p.tt(email, DOT, Some(email_domain_dot));
    p.tt(email, HYPHEN, Some(email_domain_hyphen));

    let domain_hyphen = p.tt(domain_state, HYPHEN, None);
    let domain_dot = p.tt(domain_state, DOT, None);
    p.tt(domain_hyphen, HYPHEN, Some(domain_hyphen));
    p.ta(domain_hyphen, &domain, domain_state);
    p.ta(domain_dot, &localpart_accepting, localpart);
    p.ta(domain_dot, &domain, domain_state);
    let domain_dot_tld = p.add(Some(Kind::Url));
    p.ta(domain_dot, &tld, domain_dot_tld);
    p.ta(domain_dot, &utld, domain_dot_tld);
    p.ta(domain_dot_tld, &domain, domain_state);
    p.ta(domain_dot_tld, &localpart_accepting, localpart);
    p.tt(domain_dot_tld, DOT, Some(domain_dot));
    p.tt(domain_dot_tld, HYPHEN, Some(domain_hyphen));
    p.tt(domain_dot_tld, AT, Some(localpart_at));
    let domain_dot_tld_colon = p.tt(domain_dot_tld, COLON, None);
    let domain_dot_tld_colon_port = p.add(Some(Kind::Url));
    p.ta(domain_dot_tld_colon, &numeric, domain_dot_tld_colon_port);

    let url = p.add(Some(Kind::Url));
    let url_nonaccept = p.add(None);
    p.ta(url, &qs_accepting, url);
    p.ta(url, &qs_non_accepting, url_nonaccept);
    p.ta(url_nonaccept, &qs_accepting, url);
    p.ta(url_nonaccept, &qs_non_accepting, url_nonaccept);

    p.tt(domain_dot_tld, SLASH, Some(url));
    p.tt(domain_dot_tld_colon_port, SLASH, Some(url));

    let scheme_colon = p.tt(scheme_state, COLON, None);
    let slash_scheme_colon = p.tt(slash_scheme, COLON, None);
    let slash_scheme_colon_slash = p.tt(slash_scheme_colon, SLASH, None);
    let uri_prefix = p.tt(slash_scheme_colon_slash, SLASH, None);

    p.ta(scheme_state, &domain, domain_state);
    p.tt(scheme_state, DOT, Some(domain_dot));
    p.tt(scheme_state, HYPHEN, Some(domain_hyphen));
    p.ta(slash_scheme, &domain, domain_state);
    p.tt(slash_scheme, DOT, Some(domain_dot));
    p.tt(slash_scheme, HYPHEN, Some(domain_hyphen));

    p.ta(scheme_colon, &domain, url);
    p.tt(scheme_colon, SLASH, Some(url));
    p.tt(scheme_colon, QUERY, Some(url));
    p.ta(uri_prefix, &domain, url);
    p.ta(uri_prefix, &qs_accepting, url);
    p.tt(uri_prefix, SLASH, Some(url));

    let bracket_pairs = [
        (OPENBRACE, CLOSEBRACE),
        (OPENBRACKET, CLOSEBRACKET),
        (OPENPAREN, CLOSEPAREN),
        (OPENANGLEBRACKET, CLOSEANGLEBRACKET),
        (FULLWIDTHLEFTPAREN, FULLWIDTHRIGHTPAREN),
        (LEFTCORNERBRACKET, RIGHTCORNERBRACKET),
        (LEFTWHITECORNERBRACKET, RIGHTWHITECORNERBRACKET),
        (FULLWIDTHLESSTHAN, FULLWIDTHGREATERTHAN),
    ];
    for (open, close) in bracket_pairs {
        let url_open = p.tt(url, open, None);
        p.tt(url_nonaccept, open, Some(url_open));
        let url_open_q = p.add(Some(Kind::Url));
        p.ta(url_open, &qs_accepting, url_open_q);
        let url_open_syms = p.add(None);
        p.ta(url_open, &qs_non_accepting, url_open_syms);
        p.tt(url_open, close, Some(url));
        p.ta(url_open_q, &qs_accepting, url_open_q);
        p.ta(url_open_q, &qs_non_accepting, url_open_syms);
        p.ta(url_open_syms, &qs_accepting, url_open_q);
        p.ta(url_open_syms, &qs_non_accepting, url_open_syms);
        p.tt(url_open_q, close, Some(url));
        p.tt(url_open_syms, close, Some(url));
    }
    p.tt(start, LOCALHOST, Some(domain_dot_tld));
    let nl = p.add(Some(Kind::Nl));
    p.tt(start, NL, Some(nl));
    debug_assert_eq!(start, START);
    p
}

struct Machines {
    scanner: Scanner,
    parser: Parser,
}

fn machines() -> &'static Machines {
    static MACHINES: OnceLock<Machines> = OnceLock::new();
    MACHINES.get_or_init(|| {
        let scanner = build_scanner();
        let parser = build_parser(&scanner.groups);
        Machines { scanner, parser }
    })
}

/// A run of text that linkify recognised, `toObject` in linkify.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub kind: Kind,
    pub value: String,
    pub href: String,
    /// Byte offsets into the input.
    pub start: usize,
    pub end: usize,
}

impl Found {
    pub fn is_link(&self) -> bool {
        matches!(self.kind, Kind::Url | Kind::Email)
    }
}

fn multi(kind: Kind, input: &str, tokens: &[Token], protocol: &str) -> Found {
    let start = tokens.first().map_or(0, |t| t.s);
    let end = tokens.last().map_or(start, |t| t.e);
    let value = input.get(start..end).unwrap_or("").to_string();
    let href = match kind {
        Kind::Email => format!("mailto:{value}"),
        Kind::Url => {
            let has_protocol =
                tokens.len() >= 2 && tokens[0].t != LOCALHOST && tokens[1].t == COLON;
            if has_protocol {
                value.clone()
            } else {
                format!("{protocol}://{value}")
            }
        }
        _ => value.clone(),
    };
    Found {
        kind,
        value,
        href,
        start,
        end,
    }
}

/// linkify's `tokenize(text).map(t => t.toObject(protocol))`: the whole
/// text split into text, newline, URL and email runs.
pub fn tokenize(text: &str, protocol: &str) -> Vec<Found> {
    let m = machines();
    let tokens = scan(&m.scanner, text);
    let parser = &m.parser;
    let len = tokens.len();
    let mut cursor = 0;
    let mut multis = Vec::new();
    let mut text_start: Option<usize> = None;
    let mut text_end = 0;
    let flush = |multis: &mut Vec<Found>, text_start: &mut Option<usize>, text_end: usize| {
        if let Some(start) = text_start.take() {
            multis.push(multi(Kind::Text, text, &tokens[start..text_end], protocol));
        }
    };
    while cursor < len {
        let mut state = START;
        let mut second: Option<Id> = None;
        while cursor < len {
            second = parser.go(state, tokens[cursor].t);
            if second.is_some() {
                break;
            }
            text_start.get_or_insert(cursor);
            cursor += 1;
            text_end = cursor;
        }
        let mut multi_length = 0;
        let mut latest: Option<Kind> = None;
        let mut since_accepts: isize = -1;
        while cursor < len {
            let next = match second.take() {
                Some(next) => next,
                None => match parser.go(state, tokens[cursor].t) {
                    Some(next) => next,
                    None => break,
                },
            };
            state = next;
            if let Some(kind) = parser.states[state].t {
                since_accepts = 0;
                latest = Some(kind);
            } else if since_accepts >= 0 {
                since_accepts += 1;
            }
            cursor += 1;
            multi_length += 1;
        }
        match latest {
            Some(kind) if since_accepts >= 0 => {
                flush(&mut multis, &mut text_start, text_end);
                cursor -= since_accepts as usize;
                multi_length -= since_accepts as usize;
                multis.push(multi(
                    kind,
                    text,
                    &tokens[cursor - multi_length..cursor],
                    protocol,
                ));
            }
            _ => {
                cursor -= multi_length;
                if cursor < len {
                    text_start.get_or_insert(cursor);
                    cursor += 1;
                    text_end = cursor;
                }
            }
        }
    }
    flush(&mut multis, &mut text_start, text_end);
    multis
}

/// linkify's `find(text, {defaultProtocol})`: the links in `text`.
pub fn find(text: &str, protocol: &str) -> Vec<Found> {
    tokenize(text, protocol)
        .into_iter()
        .filter(Found::is_link)
        .collect()
}

mod tlds {
    // Copied verbatim from linkifyjs 4.3.3 (`encodedTlds`, `encodedUtlds`),
    // which encodes the IANA list as a trie: letters push, digits pop.
    pub const ENCODED_TLDS: &str = include_str!("tlds.txt");
    pub const ENCODED_UTLDS: &str = include_str!("utlds.txt");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn links(text: &str) -> Vec<(String, String)> {
        find(text, "http")
            .into_iter()
            .map(|f| (f.value, f.href))
            .collect()
    }

    #[test]
    fn finds_urls_with_and_without_scheme() {
        assert_eq!(
            links("see https://a.example and www.b.example, or mail c@d.example."),
            vec![(
                "https://a.example".to_string(),
                "https://a.example".to_string()
            )]
        );
        assert_eq!(
            links("go to example.com now"),
            vec![("example.com".into(), "http://example.com".into())]
        );
        assert_eq!(
            links("foo@bar.com"),
            vec![("foo@bar.com".into(), "mailto:foo@bar.com".into())]
        );
    }

    #[test]
    fn trailing_punctuation_is_not_part_of_the_url() {
        assert_eq!(
            links("visit https://example.com/path."),
            vec![(
                "https://example.com/path".into(),
                "https://example.com/path".into()
            )]
        );
        assert_eq!(
            links("(https://example.com/a_(b))"),
            vec![(
                "https://example.com/a_(b)".into(),
                "https://example.com/a_(b)".into()
            )]
        );
    }

    #[test]
    fn offsets_are_bytes() {
        let found = find("ü https://b.example/ü", "http");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].start, 3);
        assert_eq!(found[0].value, "https://b.example/ü");
    }

    #[test]
    fn tokenize_covers_the_whole_text() {
        let tokens = tokenize("(example.com)", "http");
        let kinds: Vec<Kind> = tokens.iter().map(|t| t.kind).collect();
        assert_eq!(kinds, vec![Kind::Text, Kind::Url, Kind::Text]);
        assert_eq!(tokens[1].href, "http://example.com");
    }

    #[test]
    fn decodes_the_tld_trie() {
        let tlds = decode_tlds(tlds::ENCODED_TLDS);
        assert!(tlds.iter().any(|t| t == "com"));
        assert!(!tlds.iter().any(|t| t == "example"));
    }
}
