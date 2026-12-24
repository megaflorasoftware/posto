//! A line-by-line port of picomatch 4.0.4's `lib/parse.js` for the options
//! Posto uses: `{ dot: false, windows: false }`, everything else default.
//! The goal is the exact regex source picomatch builds, quirks included,
//! so the structure follows the JavaScript rather than tidier Rust.
//!
//! Tokens live in an arena and are referred to by index, because the
//! JavaScript keeps references to tokens it has already removed from the
//! token list (`prev`, open braces) and keeps mutating them.

use super::chars::*;
use super::extglob::analyze_repeated;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Bos,
    Text,
    Star,
    Globstar,
    Slash,
    Dot,
    Dots,
    Qmark,
    Negate,
    Plus,
    At,
    Paren,
    Bracket,
    Brace,
    Comma,
    MaybeSlash,
}

#[derive(Debug, Clone)]
struct Token {
    kind: Kind,
    value: String,
    /// JavaScript tells an absent `output` from an empty one.
    output: Option<String>,
    extglob: bool,
    star: bool,
    posix: bool,
    dots: bool,
    comma: bool,
    output_index: usize,
    tokens_index: usize,
    prev: Option<usize>,
}

impl Token {
    fn new(kind: Kind, value: impl Into<String>, output: Option<String>) -> Self {
        Token {
            kind,
            value: value.into(),
            output,
            extglob: false,
            star: false,
            posix: false,
            dots: false,
            comma: false,
            output_index: 0,
            tokens_index: 0,
            prev: None,
        }
    }

    /// `token.output != null ? token.output : token.value`.
    fn rendered(&self) -> &str {
        self.output.as_deref().unwrap_or(&self.value)
    }
}

/// An open extglob, as `extglobOpen` records it.
struct Extglob {
    kind: Kind,
    close: String,
    inner: String,
    parens: isize,
    output: String,
    start_index: usize,
    tokens_index: usize,
}

#[derive(Clone, Copy)]
enum Counter {
    Parens,
    Brackets,
    Braces,
}

/// What `parse` returns that `makeRe` needs.
pub struct Parsed {
    pub output: String,
    pub negated: bool,
}

/// `parse(input, { dot: false, windows: false, fastpaths })`. `None` where
/// picomatch throws (the input is too long).
pub fn parse(input: &str, fastpaths: bool) -> Option<Parsed> {
    let input = replacement(input).unwrap_or(input);
    if units(input) > MAX_LENGTH {
        return None;
    }
    let mut parser = Parser::new(input, fastpaths);
    parser.run()?;
    Some(Parsed {
        output: parser.output,
        negated: parser.negated,
    })
}

struct Parser {
    input: Vec<char>,
    fastpaths: bool,
    index: isize,
    start: isize,
    output: String,
    backtrack: bool,
    negated: bool,
    brackets: isize,
    braces: isize,
    parens: isize,
    quoted: bool,
    arena: Vec<Token>,
    /// The live token list, as arena indices.
    tokens: Vec<usize>,
    prev: usize,
    extglobs: Vec<Extglob>,
    open_braces: Vec<usize>,
    stack: Vec<Counter>,
}

const BOS: usize = 0;

impl Parser {
    fn new(input: &str, fastpaths: bool) -> Self {
        // `utils.removePrefix`.
        let input = input.strip_prefix("./").unwrap_or(input);
        Parser {
            input: input.chars().collect(),
            fastpaths,
            index: -1,
            start: 0,
            output: String::new(),
            backtrack: false,
            negated: false,
            brackets: 0,
            braces: 0,
            parens: 0,
            quoted: false,
            arena: vec![Token::new(Kind::Bos, "", Some(String::new()))],
            tokens: vec![BOS],
            prev: BOS,
            extglobs: Vec::new(),
            open_braces: Vec::new(),
            stack: Vec::new(),
        }
    }

    fn len(&self) -> isize {
        self.input.len() as isize
    }

    fn eos(&self) -> bool {
        self.index == self.len() - 1
    }

    fn char_at(&self, at: isize) -> Option<char> {
        usize::try_from(at)
            .ok()
            .and_then(|at| self.input.get(at).copied())
    }

    fn peek(&self, n: isize) -> Option<char> {
        self.char_at(self.index + n)
    }

    fn advance(&mut self) -> String {
        self.index += 1;
        self.char_at(self.index)
            .map(String::from)
            .unwrap_or_default()
    }

    fn remaining(&self) -> Vec<char> {
        let from = usize::try_from(self.index + 1).unwrap_or(0);
        self.input
            .get(from..)
            .map(<[char]>::to_vec)
            .unwrap_or_default()
    }

    fn slice(&self, from: usize, to: usize) -> String {
        let to = to.min(self.input.len());
        self.input
            .get(from.min(to)..to)
            .map(|s| s.iter().collect())
            .unwrap_or_default()
    }

    fn tok(&self, id: usize) -> &Token {
        &self.arena[id]
    }

    fn tok_mut(&mut self, id: usize) -> &mut Token {
        &mut self.arena[id]
    }

    fn counter(&mut self, counter: Counter) -> &mut isize {
        match counter {
            Counter::Parens => &mut self.parens,
            Counter::Brackets => &mut self.brackets,
            Counter::Braces => &mut self.braces,
        }
    }

    fn increment(&mut self, counter: Counter) {
        *self.counter(counter) += 1;
        self.stack.push(counter);
    }

    fn decrement(&mut self, counter: Counter) {
        *self.counter(counter) -= 1;
        self.stack.pop();
    }

    fn append(&mut self, token: &Token) {
        self.output.push_str(token.rendered());
    }

    fn push(&mut self, mut tok: Token) -> usize {
        let prev = self.prev;
        if self.tok(prev).kind == Kind::Globstar {
            let is_brace = self.braces > 0 && matches!(tok.kind, Kind::Comma | Kind::Brace);
            let is_extglob = tok.extglob || (!self.extglobs.is_empty() && tok.kind == Kind::Paren);
            if tok.kind != Kind::Slash && tok.kind != Kind::Paren && !is_brace && !is_extglob {
                let old_len = self.tok(prev).output.as_deref().map_or(0, units);
                drop_suffix(&mut self.output, old_len);
                let p = self.tok_mut(prev);
                p.kind = Kind::Star;
                p.value = "*".to_owned();
                p.output = Some(STAR.to_owned());
                self.output.push_str(STAR);
            }
        }

        if tok.kind != Kind::Paren {
            if let Some(extglob) = self.extglobs.last_mut() {
                extglob.inner.push_str(&tok.value);
            }
        }

        if !tok.value.is_empty() || tok.output.as_deref().is_some_and(|o| !o.is_empty()) {
            self.append(&tok);
        }
        if self.tok(prev).kind == Kind::Text && tok.kind == Kind::Text {
            let p = self.tok_mut(prev);
            let base = match p.output.as_deref() {
                Some(output) if !output.is_empty() => output.to_owned(),
                _ => p.value.clone(),
            };
            p.output = Some(base + &tok.value);
            p.value.push_str(&tok.value);
            return prev;
        }

        tok.prev = Some(prev);
        let id = self.arena.len();
        self.arena.push(tok);
        self.tokens.push(id);
        self.prev = id;
        id
    }

    fn negate(&mut self) {
        let mut count = 1;
        while self.peek(1) == Some('!') && (self.peek(2) != Some('(') || self.peek(3) == Some('?'))
        {
            self.advance();
            self.start += 1;
            count += 1;
        }
        if count % 2 == 0 {
            return;
        }
        self.negated = true;
        self.start += 1;
    }

    fn extglob_open(&mut self, kind: Kind, value: &str) {
        let close = match value {
            "!" => format!(")){STAR})"),
            "?" => ")?".to_owned(),
            "+" => ")+".to_owned(),
            "*" => ")*".to_owned(),
            _ => ")".to_owned(),
        };
        let open = if value == "!" { "(?:(?!(?:" } else { "(?:" };
        let extglob = Extglob {
            kind,
            close,
            inner: String::new(),
            parens: self.parens,
            output: self.output.clone(),
            start_index: usize::try_from(self.index).unwrap_or(0),
            tokens_index: self.tokens.len(),
        };

        self.increment(Counter::Parens);
        let lead = if self.output.is_empty() { ONE_CHAR } else { "" };
        self.push(Token::new(kind, value, Some(lead.to_owned())));
        let paren = self.advance();
        let mut tok = Token::new(Kind::Paren, paren, Some(open.to_owned()));
        tok.extglob = true;
        self.push(tok);
        self.extglobs.push(extglob);
    }

    fn extglob_close(&mut self, mut extglob: Extglob, value: &str) -> Option<()> {
        let end = usize::try_from(self.index).unwrap_or(0);
        let literal = self.slice(extglob.start_index, end + 1);
        let body = self.slice(extglob.start_index + 2, end);

        if matches!(extglob.kind, Kind::Plus | Kind::Star) {
            let analysis = analyze_repeated(&body);
            if analysis.risky {
                let safe_output = analysis.safe_output.map(|safe| {
                    let lead = if extglob.output.is_empty() {
                        ONE_CHAR
                    } else {
                        ""
                    };
                    format!("{lead}{safe}")
                });
                let open_id = *self.tokens.get(extglob.tokens_index)?;
                let open_output = safe_output.unwrap_or_else(|| escape_regex(&literal));
                {
                    let open = self.tok_mut(open_id);
                    open.kind = Kind::Text;
                    open.value = literal;
                    open.output = Some(open_output.clone());
                }
                for i in extglob.tokens_index + 1..self.tokens.len() {
                    let id = self.tokens[i];
                    let tok = self.tok_mut(id);
                    tok.value.clear();
                    tok.output = Some(String::new());
                }
                self.output = extglob.output + &open_output;
                self.backtrack = true;

                let mut tok = Token::new(Kind::Paren, value, Some(String::new()));
                tok.extglob = true;
                self.push(tok);
                self.decrement(Counter::Parens);
                return Some(());
            }
        }

        let mut output = extglob.close.clone();
        if extglob.kind == Kind::Negate {
            let mut extglob_star = STAR.to_owned();
            if extglob.inner.chars().count() > 1 && extglob.inner.contains('/') {
                extglob_star = globstar();
            }
            let rest = self.remaining();
            if extglob_star != STAR
                || self.eos()
                || (!rest.is_empty() && rest.iter().all(|&c| c == ')'))
            {
                extglob.close = format!(")$)){extglob_star}");
                output = extglob.close.clone();
            }
            if extglob.inner.contains('*') && is_plain_extension(&rest) {
                // A literal extension after the group, like `!(*.d).ts`, has
                // to sit inside the lookahead so `foo.d.ts` is excluded.
                let rest: String = rest.iter().collect();
                let expression = parse(&rest, false)?.output;
                extglob.close = format!("){expression}){extglob_star})");
                output = extglob.close.clone();
            }
        }

        let mut tok = Token::new(Kind::Paren, value, Some(output));
        tok.extglob = true;
        self.push(tok);
        self.decrement(Counter::Parens);
        Some(())
    }

    fn run(&mut self) -> Option<()> {
        let input: String = self.input.iter().collect();
        if self.fastpaths && !blocks_fast_path(&input) {
            self.output = format!("^(?:{})$", fast_path(&self.input));
            return Some(());
        }

        // JavaScript loops on `!eos()`; jumping past the end there never
        // terminates, so stop instead.
        while self.index < self.len() - 1 {
            let mut value = self.advance();

            if value == "\u{0}" {
                continue;
            }

            if value == "\\" {
                let next = self.peek(1);
                if next == Some('/') || next == Some('.') || next == Some(';') {
                    continue;
                }
                let Some(_) = next else {
                    value.push('\\');
                    self.push(Token::new(Kind::Text, value, None));
                    continue;
                };

                // Long runs of backslashes collapse.
                let run = self.remaining().iter().take_while(|&&c| c == '\\').count();
                if run > 2 {
                    self.index += run as isize;
                    if run % 2 != 0 {
                        value.push('\\');
                    }
                }
                let next = self.advance();
                value.push_str(&next);

                if self.brackets == 0 {
                    self.push(Token::new(Kind::Text, value, None));
                    continue;
                }
            }

            let prev = self.prev;
            if self.brackets > 0
                && (value != "]" || self.tok(prev).value == "[" || self.tok(prev).value == "[^")
            {
                if value == ":" && self.posix_class(prev) {
                    continue;
                }
                if (value == "[" && self.peek(1) != Some(':'))
                    || (value == "-" && self.peek(1) == Some(']'))
                {
                    value = format!("\\{value}");
                }
                if value == "]" && (self.tok(prev).value == "[" || self.tok(prev).value == "[^") {
                    value = format!("\\{value}");
                }
                self.tok_mut(prev).value.push_str(&value);
                self.output.push_str(&value);
                continue;
            }

            if self.quoted && value != "\"" {
                let escaped = escape_regex(&value);
                self.tok_mut(prev).value.push_str(&escaped);
                self.output.push_str(&escaped);
                continue;
            }

            match value.as_str() {
                "\"" => {
                    self.quoted = !self.quoted;
                    continue;
                }
                "(" => {
                    self.increment(Counter::Parens);
                    self.push(Token::new(Kind::Paren, value, None));
                    continue;
                }
                ")" => {
                    if let Some(extglob) = self.extglobs.last() {
                        if self.parens == extglob.parens + 1 {
                            let extglob = self.extglobs.pop()?;
                            self.extglob_close(extglob, &value)?;
                            continue;
                        }
                    }
                    let output = if self.parens != 0 { ")" } else { "\\)" };
                    self.push(Token::new(Kind::Paren, value, Some(output.to_owned())));
                    self.decrement(Counter::Parens);
                    continue;
                }
                "[" => {
                    if !self.remaining().contains(&']') {
                        value = format!("\\{value}");
                    } else {
                        self.increment(Counter::Brackets);
                    }
                    self.push(Token::new(Kind::Bracket, value, None));
                    continue;
                }
                "]" => {
                    self.close_bracket(value);
                    continue;
                }
                "{" => {
                    self.increment(Counter::Braces);
                    let mut open = Token::new(Kind::Brace, value, Some("(".to_owned()));
                    open.output_index = units(&self.output);
                    open.tokens_index = self.tokens.len();
                    let id = self.push(open);
                    self.open_braces.push(id);
                    continue;
                }
                "}" => {
                    self.close_brace(value);
                    continue;
                }
                "|" => {
                    self.push(Token::new(Kind::Text, value, None));
                    continue;
                }
                "," => {
                    let mut output = value.clone();
                    if let Some(&brace) = self.open_braces.last() {
                        if matches!(self.stack.last(), Some(Counter::Braces)) {
                            self.tok_mut(brace).comma = true;
                            output = "|".to_owned();
                        }
                    }
                    self.push(Token::new(Kind::Comma, value, Some(output)));
                    continue;
                }
                "/" => {
                    // A leading `./` (after any `!`) is dropped entirely.
                    if self.tok(prev).kind == Kind::Dot && self.index == self.start + 1 {
                        self.start = self.index + 1;
                        self.output.clear();
                        self.tokens.pop();
                        self.prev = BOS;
                        continue;
                    }
                    self.push(Token::new(
                        Kind::Slash,
                        value,
                        Some(SLASH_LITERAL.to_owned()),
                    ));
                    continue;
                }
                "." => {
                    if self.braces > 0 && self.tok(prev).kind == Kind::Dot {
                        let p = self.tok_mut(prev);
                        if p.value == "." {
                            p.output = Some(DOT_LITERAL.to_owned());
                        }
                        p.kind = Kind::Dots;
                        p.output.get_or_insert_with(String::new).push('.');
                        p.value.push('.');
                        if let Some(&brace) = self.open_braces.last() {
                            self.tok_mut(brace).dots = true;
                        }
                        continue;
                    }
                    let kind = if self.braces + self.parens == 0
                        && !matches!(self.tok(prev).kind, Kind::Bos | Kind::Slash)
                    {
                        Kind::Text
                    } else {
                        Kind::Dot
                    };
                    self.push(Token::new(kind, value, Some(DOT_LITERAL.to_owned())));
                    continue;
                }
                "?" => {
                    self.question_mark(value);
                    continue;
                }
                "!" => {
                    if self.peek(1) == Some('(')
                        && (self.peek(2) != Some('?')
                            || !self.peek(3).is_some_and(|c| "!=<:".contains(c)))
                    {
                        self.extglob_open(Kind::Negate, "!");
                        continue;
                    }
                    if self.index == 0 {
                        self.negate();
                        continue;
                    }
                }
                "+" => {
                    if self.peek(1) == Some('(') && self.peek(2) != Some('?') {
                        self.extglob_open(Kind::Plus, "+");
                        continue;
                    }
                    let p = self.tok(prev);
                    if p.value == "(" {
                        self.push(Token::new(Kind::Plus, value, Some(PLUS_LITERAL.to_owned())));
                    } else if matches!(p.kind, Kind::Bracket | Kind::Paren | Kind::Brace)
                        || self.parens > 0
                    {
                        self.push(Token::new(Kind::Plus, value, None));
                    } else {
                        self.push(Token::new(Kind::Plus, PLUS_LITERAL, None));
                    }
                    continue;
                }
                "@" => {
                    if self.peek(1) == Some('(') && self.peek(2) != Some('?') {
                        let mut tok = Token::new(Kind::At, value, Some(String::new()));
                        tok.extglob = true;
                        self.push(tok);
                        continue;
                    }
                    self.push(Token::new(Kind::Text, value, None));
                    continue;
                }
                _ => {}
            }

            if value != "*" {
                if value == "$" || value == "^" {
                    value = format!("\\{value}");
                }
                let run: String = self
                    .remaining()
                    .iter()
                    .take_while(|&&c| !is_glob_special(c))
                    .collect();
                if !run.is_empty() {
                    self.index += run.chars().count() as isize;
                    value.push_str(&run);
                }
                self.push(Token::new(Kind::Text, value, None));
                continue;
            }

            self.star(value)?;
        }

        while self.brackets > 0 {
            self.output = escape_last(&self.output, '[', None);
            self.decrement(Counter::Brackets);
        }
        while self.parens > 0 {
            self.output = escape_last(&self.output, '(', None);
            self.decrement(Counter::Parens);
        }
        while self.braces > 0 {
            self.output = escape_last(&self.output, '{', None);
            self.decrement(Counter::Braces);
        }

        if matches!(self.tok(self.prev).kind, Kind::Star | Kind::Bracket) {
            let slash = format!("{SLASH_LITERAL}?");
            self.push(Token::new(Kind::MaybeSlash, "", Some(slash)));
        }

        if self.backtrack {
            self.output = self
                .tokens
                .iter()
                .map(|&id| self.arena[id].rendered())
                .collect();
        }
        Some(())
    }

    /// Expands `[:name:]` inside a bracket expression. Returns whether the
    /// `:` was consumed.
    fn posix_class(&mut self, prev: usize) -> bool {
        let value = self.tok(prev).value.clone();
        let inner: String = value.chars().skip(1).collect();
        if !inner.contains('[') {
            return false;
        }
        self.tok_mut(prev).posix = true;
        if !inner.contains(':') {
            return false;
        }
        let Some(idx) = value.rfind('[') else {
            return false;
        };
        let pre = &value[..idx];
        let rest = value.get(idx + 2..).unwrap_or("");
        let Some(class) = posix_class(rest) else {
            return false;
        };
        self.tok_mut(prev).value = format!("{pre}{class}");
        self.backtrack = true;
        self.advance();
        if self.arena[BOS].output.as_deref().unwrap_or("").is_empty()
            && self.tokens.iter().position(|&id| id == prev) == Some(1)
        {
            self.arena[BOS].output = Some(ONE_CHAR.to_owned());
        }
        true
    }

    fn close_bracket(&mut self, mut value: String) {
        let prev = self.prev;
        if self.tok(prev).kind == Kind::Bracket && self.tok(prev).value.chars().count() == 1 {
            let output = format!("\\{value}");
            self.push(Token::new(Kind::Text, value, Some(output)));
            return;
        }
        if self.brackets == 0 {
            let output = format!("\\{value}");
            self.push(Token::new(Kind::Text, value, Some(output)));
            return;
        }

        self.decrement(Counter::Brackets);

        let prev_value: String = self.tok(prev).value.chars().skip(1).collect();
        // Negated classes never match a slash.
        if !self.tok(prev).posix && prev_value.starts_with('^') && !prev_value.contains('/') {
            value = format!("/{value}");
        }
        self.tok_mut(prev).value.push_str(&value);
        self.output.push_str(&value);

        if has_regex_chars(&prev_value) {
            return;
        }

        // A bracket with nothing special in it might be meant literally,
        // so picomatch matches either reading.
        let whole = self.tok(prev).value.clone();
        let escaped = escape_regex(&whole);
        drop_suffix(&mut self.output, units(&whole));
        let both = format!("(?:{escaped}|{whole})");
        self.output.push_str(&both);
        self.tok_mut(prev).value = both;
    }

    fn close_brace(&mut self, mut value: String) {
        let Some(&brace) = self.open_braces.last() else {
            self.push(Token::new(Kind::Text, value.clone(), Some(value)));
            return;
        };

        let mut output = ")".to_owned();
        let (dots, comma) = (self.tok(brace).dots, self.tok(brace).comma);

        if dots {
            let mut range = Vec::new();
            while let Some(id) = self.tokens.pop() {
                if self.arena[id].kind == Kind::Brace {
                    break;
                }
                if self.arena[id].kind != Kind::Dots {
                    range.insert(0, self.arena[id].value.clone());
                }
            }
            output = expand_range(range);
            self.backtrack = true;
        }

        if !comma && !dots {
            let (output_index, tokens_index) =
                (self.tok(brace).output_index, self.tok(brace).tokens_index);
            let out = prefix(&self.output, output_index).to_owned();
            {
                let open = self.tok_mut(brace);
                open.value = "\\{".to_owned();
                open.output = Some("\\{".to_owned());
            }
            value = "\\}".to_owned();
            output = "\\}".to_owned();
            self.output = out;
            let from = tokens_index.min(self.tokens.len());
            for i in from..self.tokens.len() {
                let t = &self.arena[self.tokens[i]];
                // `t.output || t.value`: an empty output falls back too.
                let text = match t.output.as_deref() {
                    Some(o) if !o.is_empty() => o,
                    _ => t.value.as_str(),
                };
                self.output.push_str(text);
            }
        }

        self.push(Token::new(Kind::Brace, value, Some(output)));
        self.decrement(Counter::Braces);
        self.open_braces.pop();
    }

    fn question_mark(&mut self, value: String) {
        let prev = self.prev;
        let is_group = self.tok(prev).value == "(";
        if !is_group && self.peek(1) == Some('(') && self.peek(2) != Some('?') {
            self.extglob_open(Kind::Qmark, "?");
            return;
        }

        if self.tok(prev).kind == Kind::Paren {
            let next = self.peek(1);
            let rest: String = self.remaining().iter().collect();
            let mut output = value.clone();
            // `/[!=<:]/.test(next)` sees "undefined" at the end of input.
            let next_special = next.is_some_and(|c| "!=<:".contains(c));
            if (self.tok(prev).value == "(" && !next_special)
                || (next == Some('<') && !is_lookbehind_or_name(&rest))
            {
                output = format!("\\{value}");
            }
            self.push(Token::new(Kind::Text, value, Some(output)));
            return;
        }

        if matches!(self.tok(prev).kind, Kind::Slash | Kind::Bos) {
            self.push(Token::new(
                Kind::Qmark,
                value,
                Some(QMARK_NO_DOT.to_owned()),
            ));
            return;
        }
        self.push(Token::new(Kind::Qmark, value, Some(QMARK.to_owned())));
    }

    fn star(&mut self, value: String) -> Option<()> {
        let prev = self.prev;
        if self.tok(prev).kind == Kind::Globstar || self.tok(prev).star {
            let p = self.tok_mut(prev);
            p.kind = Kind::Star;
            p.star = true;
            p.value.push_str(&value);
            p.output = Some(STAR.to_owned());
            self.backtrack = true;
            return Some(());
        }

        let mut rest = self.remaining();
        if rest.first() == Some(&'(') && rest.get(1).is_some_and(|&c| c != '?') {
            self.extglob_open(Kind::Star, "*");
            return Some(());
        }

        if self.tok(prev).kind == Kind::Star {
            let prior = self.tok(prev).prev?;
            let before = self.tok(prior).prev;
            let prior_kind = self.tok(prior).kind;
            let is_start = matches!(prior_kind, Kind::Slash | Kind::Bos);
            let after_star =
                before.is_some_and(|b| matches!(self.tok(b).kind, Kind::Star | Kind::Globstar));

            let is_brace = self.braces > 0 && matches!(prior_kind, Kind::Comma | Kind::Brace);
            let is_extglob = !self.extglobs.is_empty() && prior_kind == Kind::Paren;
            if !is_start && prior_kind != Kind::Paren && !is_brace && !is_extglob {
                self.push(Token::new(Kind::Star, value, Some(String::new())));
                return Some(());
            }

            // Strip consecutive `/**/`.
            while rest.starts_with(&['/', '*', '*']) {
                let after = self.char_at(self.index + 4);
                if after.is_some_and(|c| c != '/') {
                    break;
                }
                rest.drain(..3);
                self.index += 3;
            }

            let prior_prev_is_bos = self
                .tok(prior)
                .prev
                .is_some_and(|id| self.tok(id).kind == Kind::Bos);
            let prior_output_len = self.tok(prior).output.as_deref().map_or(0, units);
            let prev_output_len = self.tok(prev).output.as_deref().map_or(0, units);

            if prior_kind == Kind::Bos && self.eos() {
                let p = self.tok_mut(prev);
                p.kind = Kind::Globstar;
                p.value.push_str(&value);
                p.output = Some(globstar());
                self.output = globstar();
                return Some(());
            }

            if prior_kind == Kind::Slash && !prior_prev_is_bos && !after_star && self.eos() {
                drop_suffix(&mut self.output, prior_output_len + prev_output_len);
                let prior_output =
                    format!("(?:{}", self.tok(prior).output.as_deref().unwrap_or(""));
                self.tok_mut(prior).output = Some(prior_output.clone());
                let prev_output = format!("{}|$)", globstar());
                let p = self.tok_mut(prev);
                p.kind = Kind::Globstar;
                p.output = Some(prev_output.clone());
                p.value.push_str(&value);
                self.output.push_str(&prior_output);
                self.output.push_str(&prev_output);
                return Some(());
            }

            if prior_kind == Kind::Slash && !prior_prev_is_bos && rest.first() == Some(&'/') {
                let end = if rest.get(1).is_some() { "|$" } else { "" };
                drop_suffix(&mut self.output, prior_output_len + prev_output_len);
                let prior_output =
                    format!("(?:{}", self.tok(prior).output.as_deref().unwrap_or(""));
                self.tok_mut(prior).output = Some(prior_output.clone());
                let prev_output = format!("{}{SLASH_LITERAL}|{SLASH_LITERAL}{end})", globstar());
                let p = self.tok_mut(prev);
                p.kind = Kind::Globstar;
                p.output = Some(prev_output.clone());
                p.value.push_str(&value);
                self.output.push_str(&prior_output);
                self.output.push_str(&prev_output);
                self.advance();
                self.push(Token::new(Kind::Slash, "/", Some(String::new())));
                return Some(());
            }

            if prior_kind == Kind::Bos && rest.first() == Some(&'/') {
                let prev_output = format!("(?:^|{SLASH_LITERAL}|{}{SLASH_LITERAL})", globstar());
                let p = self.tok_mut(prev);
                p.kind = Kind::Globstar;
                p.value.push_str(&value);
                p.output = Some(prev_output.clone());
                self.output = prev_output;
                self.advance();
                self.push(Token::new(Kind::Slash, "/", Some(String::new())));
                return Some(());
            }

            drop_suffix(&mut self.output, prev_output_len);
            let p = self.tok_mut(prev);
            p.kind = Kind::Globstar;
            p.output = Some(globstar());
            p.value.push_str(&value);
            self.output.push_str(&globstar());
            return Some(());
        }

        let token = Token::new(Kind::Star, value, Some(STAR.to_owned()));
        let prev_kind = self.tok(prev).kind;
        if self.index == self.start || prev_kind == Kind::Slash || prev_kind == Kind::Dot {
            let mut guard = if prev_kind == Kind::Dot {
                NO_DOT_SLASH.to_owned()
            } else {
                NO_DOT.to_owned()
            };
            if self.peek(1) != Some('*') {
                guard.push_str(ONE_CHAR);
            }
            self.output.push_str(&guard);
            self.tok_mut(prev)
                .output
                .get_or_insert_with(String::new)
                .push_str(&guard);
        }
        self.push(token);
        Some(())
    }
}

/// `/^\.[^\\/.]+$/`: a dot and an extension with no further dots,
/// slashes or backslashes.
fn is_plain_extension(rest: &[char]) -> bool {
    rest.len() > 1 && rest[0] == '.' && rest[1..].iter().all(|&c| !matches!(c, '\\' | '/' | '.'))
}

/// `/<([!=]|\w+>)/.test(rest)`: a lookbehind or a named group somewhere
/// ahead.
fn is_lookbehind_or_name(rest: &str) -> bool {
    let chars: Vec<char> = rest.chars().collect();
    chars.iter().enumerate().any(|(i, &c)| {
        if c != '<' {
            return false;
        }
        match chars.get(i + 1) {
            Some('!' | '=') => true,
            _ => {
                let word = chars[i + 1..]
                    .iter()
                    .take_while(|c| c.is_ascii_alphanumeric() || **c == '_')
                    .count();
                word > 0 && chars.get(i + 1 + word) == Some(&'>')
            }
        }
    })
}

/// The test at the top of the parse loop: `/(^[*!]|[/()[\]{}"])/`.
fn blocks_fast_path(input: &str) -> bool {
    input.starts_with(['*', '!']) || input.contains(['/', '(', ')', '[', ']', '{', '}', '"'])
}

/// The simple-pattern shortcut inside `parse`, which rewrites runs of
/// non-word characters with `REGEX_SPECIAL_CHARS_BACKREF`.
fn fast_path(input: &[char]) -> String {
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = String::new();
    let mut backslashes = false;
    let mut i = 0;
    while i < input.len() {
        let c = input[i];
        let start = i;
        let (esc, first_at) = if c == '\\' && input.get(i + 1).is_some_and(|&n| !is_word(n)) {
            (true, i + 1)
        } else if !is_word(c) {
            (false, i)
        } else {
            out.push(c);
            i += 1;
            continue;
        };
        let first = input[first_at];
        let mut end = first_at + 1;
        while input.get(end) == Some(&first) {
            end += 1;
        }
        let rest_len = end - first_at - 1;
        let whole: String = input[start..end].iter().collect();
        i = end;

        match first {
            '\\' => {
                backslashes = true;
                out.push_str(&whole);
            }
            '?' => {
                if esc {
                    out.push_str("\\?");
                    out.push_str(&QMARK.repeat(rest_len));
                } else if start == 0 {
                    out.push_str(QMARK_NO_DOT);
                    out.push_str(&QMARK.repeat(rest_len));
                } else {
                    out.push_str(&QMARK.repeat(rest_len + 1));
                }
            }
            '.' => out.push_str(&DOT_LITERAL.repeat(rest_len + 1)),
            '*' => {
                if esc {
                    out.push_str("\\*");
                    if rest_len > 0 {
                        out.push_str(STAR);
                    }
                } else {
                    out.push_str(STAR);
                }
            }
            _ => {
                if !esc {
                    out.push('\\');
                }
                out.push_str(&whole);
            }
        }
    }

    if backslashes {
        // Even runs of backslashes become one escaped backslash, odd runs
        // one escape.
        let mut collapsed = String::with_capacity(out.len());
        let mut run = 0;
        for c in out.chars().chain(std::iter::once('\0')) {
            if c == '\\' {
                run += 1;
                continue;
            }
            if run > 0 {
                collapsed.push_str(if run % 2 == 0 { "\\\\" } else { "\\" });
                run = 0;
            }
            collapsed.push(c);
        }
        collapsed.pop();
        out = collapsed;
    }
    out
}

/// `expandRange` without an `expandRange` option: a character class when
/// that is a valid regex, otherwise the escaped ends joined by `..`.
fn expand_range(mut args: Vec<String>) -> String {
    // Code unit order, which is what JavaScript's default sort uses.
    args.sort_by(|a, b| {
        a.chars()
            .map(super::regex_js::unit_value)
            .cmp(b.chars().map(super::regex_js::unit_value))
    });
    let value = format!("[{}]", args.join("-"));
    if super::regex_js::is_valid(&value) {
        return value;
    }
    args.iter()
        .map(|arg| escape_regex(arg))
        .collect::<Vec<_>>()
        .join("..")
}

/// `parse.fastpaths`: shortcuts `makeRe` tries for patterns starting with
/// `.` or `*`.
pub fn fastpaths(input: &str) -> Option<String> {
    if units(input) > MAX_LENGTH {
        return None;
    }
    let input = replacement(input).unwrap_or(input);
    let input = input.strip_prefix("./").unwrap_or(input);
    let mut source = fastpath_create(input)?;
    source.push_str(SLASH_LITERAL);
    source.push('?');
    Some(source)
}

fn fastpath_create(input: &str) -> Option<String> {
    let globstar = globstar();
    let slash_dot = NO_DOT;
    let nodot = NO_DOT;
    Some(match input {
        "*" => format!("{nodot}{ONE_CHAR}{STAR}"),
        ".*" => format!("{DOT_LITERAL}{ONE_CHAR}{STAR}"),
        "*.*" => format!("{nodot}{STAR}{DOT_LITERAL}{ONE_CHAR}{STAR}"),
        "*/*" => format!("{nodot}{STAR}{SLASH_LITERAL}{ONE_CHAR}{slash_dot}{STAR}"),
        "**" => format!("{nodot}{globstar}"),
        "**/*" => format!("(?:{nodot}{globstar}{SLASH_LITERAL})?{slash_dot}{ONE_CHAR}{STAR}"),
        "**/*.*" => format!(
            "(?:{nodot}{globstar}{SLASH_LITERAL})?{slash_dot}{STAR}{DOT_LITERAL}{ONE_CHAR}{STAR}"
        ),
        "**/.*" => format!("(?:{nodot}{globstar}{SLASH_LITERAL})?{DOT_LITERAL}{ONE_CHAR}{STAR}"),
        _ => {
            // `/^(.*?)\.(\w+)$/`: the extension after the last dot, made of
            // word characters only. `.` stops at line breaks.
            if input.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
                return None;
            }
            let (stem, extension) = input.rsplit_once('.')?;
            if extension.is_empty()
                || !extension
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                return None;
            }
            format!("{}{DOT_LITERAL}{extension}", fastpath_create(stem)?)
        }
    })
}
