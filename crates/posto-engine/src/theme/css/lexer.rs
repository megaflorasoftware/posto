//! Splits a stylesheet into the pieces that CSS is made of. Follows CSS Syntax
//! Level 3, in what it takes for well-formed and for broken stylesheets.

#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Ident(String),
    /// A name with the `(` after it.
    Function(String),
    At(String),
    Hash(String),
    /// Empty if it's long, as it's a picture or the like then.
    Text(String),
    /// What's in it is of no use here, and can be megabytes.
    Url,
    Number(f64),
    Percent(f64),
    Dimension(f64, String),
    Symbol(char),
    Space,
}

pub fn split(css: &str) -> Vec<Piece> {
    // Some files start with a mark that says they're in Unicode.
    let css = css.strip_prefix('\u{feff}').unwrap_or(css);
    let mut lexer = Lexer {
        text: css.as_bytes(),
        css,
        at: 0,
    };
    let mut pieces = Vec::with_capacity(css.len() / 6);
    while let Some(piece) = lexer.next() {
        // Comments leave spaces beside each other.
        if piece != Piece::Space || pieces.last() != Some(&Piece::Space) {
            pieces.push(piece);
        }
    }
    pieces
}

struct Lexer<'a> {
    text: &'a [u8],
    css: &'a str,
    at: usize,
}

impl Lexer<'_> {
    fn byte(&self, ahead: usize) -> u8 {
        self.text.get(self.at + ahead).copied().unwrap_or(0)
    }

    fn next(&mut self) -> Option<Piece> {
        while self.text[self.at.min(self.text.len())..].starts_with(b"/*") {
            let rest = &self.css[self.at + 2..];
            self.at = rest
                .find("*/")
                .map_or(self.text.len(), |end| self.at + 2 + end + 2);
        }
        if self.at >= self.text.len() {
            return None;
        }
        // Left from when stylesheets were hidden from older browsers.
        for mark in ["<!--", "-->"] {
            if self.text[self.at..].starts_with(mark.as_bytes()) {
                self.at += mark.len();
                return Some(Piece::Space);
            }
        }
        let byte = self.byte(0);
        Some(match byte {
            b' ' | b'\t' | b'\n' | b'\r' | 0x0c => {
                while self.byte(0).is_ascii_whitespace() {
                    self.at += 1;
                }
                Piece::Space
            }
            b'"' | b'\'' => self.quoted(byte),
            b'#' if is_name(self.byte(1)) || self.escapes(1) => {
                self.at += 1;
                Piece::Hash(self.name())
            }
            b'@' if self.starts_name(1) => {
                self.at += 1;
                Piece::At(self.name().to_ascii_lowercase())
            }
            _ if self.starts_number() => self.number(),
            _ if self.starts_name(0) => self.named(),
            _ => {
                let symbol = self.css[self.at..].chars().next()?;
                self.at += symbol.len_utf8();
                Piece::Symbol(symbol)
            }
        })
    }

    /// A backslash that stands for a character.
    fn escapes(&self, ahead: usize) -> bool {
        self.byte(ahead) == b'\\' && !matches!(self.byte(ahead + 1), b'\n' | 0)
    }

    fn starts_name(&self, ahead: usize) -> bool {
        match self.byte(ahead) {
            b'-' => {
                let next = self.byte(ahead + 1);
                next == b'-' || is_name_start(next) || self.escapes(ahead + 1)
            }
            byte => is_name_start(byte) || self.escapes(ahead),
        }
    }

    fn starts_number(&self) -> bool {
        let sign = usize::from(matches!(self.byte(0), b'+' | b'-'));
        let digit = |ahead: usize| self.byte(ahead).is_ascii_digit();
        digit(sign) || (self.byte(sign) == b'.' && digit(sign + 1))
    }

    fn name(&mut self) -> String {
        let mut name = String::new();
        loop {
            if self.escapes(0) {
                self.at += 1;
                name.push(self.escaped());
            } else if is_name(self.byte(0)) {
                let start = self.at;
                while is_name(self.byte(0)) {
                    self.at += 1;
                }
                name.push_str(&self.css[start..self.at]);
            } else {
                return name;
            }
        }
    }

    /// What follows a backslash: a character's number, or the character.
    fn escaped(&mut self) -> char {
        let start = self.at;
        while self.at - start < 6 && self.byte(0).is_ascii_hexdigit() {
            self.at += 1;
        }
        if self.at == start {
            let letter = self.css[self.at..].chars().next().unwrap_or('\u{fffd}');
            self.at += letter.len_utf8().min(self.text.len() - self.at);
            return letter;
        }
        let number = u32::from_str_radix(&self.css[start..self.at], 16).unwrap_or(0);
        if self.byte(0).is_ascii_whitespace() {
            self.at += 1;
        }
        char::from_u32(number)
            .filter(|letter| *letter != '\0')
            .unwrap_or('\u{fffd}')
    }

    fn quoted(&mut self, quote: u8) -> Piece {
        self.at += 1;
        let start = self.at;
        while self.at < self.text.len() {
            match self.byte(0) {
                byte if byte == quote => {
                    self.at += 1;
                    return short(&self.css[start..self.at - 1]);
                }
                // It isn't closed, which leaves something that's never valid.
                b'\n' => return Piece::Symbol('"'),
                b'\\' => self.at = (self.at + 2).min(self.text.len()),
                _ => self.at += 1,
            }
            while !self.css.is_char_boundary(self.at) {
                self.at += 1;
            }
        }
        short(&self.css[start..])
    }

    fn number(&mut self) -> Piece {
        let start = self.at;
        let digits = |lexer: &mut Self| {
            while lexer.byte(0).is_ascii_digit() {
                lexer.at += 1;
            }
        };
        if matches!(self.byte(0), b'+' | b'-') {
            self.at += 1;
        }
        digits(self);
        if self.byte(0) == b'.' && self.byte(1).is_ascii_digit() {
            self.at += 1;
            digits(self);
        }
        let sign = usize::from(matches!(self.byte(1), b'+' | b'-'));
        if matches!(self.byte(0), b'e' | b'E') && self.byte(1 + sign).is_ascii_digit() {
            self.at += 1 + sign;
            digits(self);
        }
        let number = self.css[start..self.at].parse().unwrap_or(0.);
        if self.byte(0) == b'%' {
            self.at += 1;
            Piece::Percent(number)
        } else if self.starts_name(0) {
            Piece::Dimension(number, self.name().to_ascii_lowercase())
        } else {
            Piece::Number(number)
        }
    }

    fn named(&mut self) -> Piece {
        let name = self.name();
        if self.byte(0) != b'(' {
            return Piece::Ident(name);
        }
        self.at += 1;
        if !name.eq_ignore_ascii_case("url") {
            return Piece::Function(name);
        }
        let mut ahead = 0;
        while self.byte(ahead).is_ascii_whitespace() {
            ahead += 1;
        }
        if matches!(self.byte(ahead), b'"' | b'\'') {
            return Piece::Function(name);
        }
        while self.at < self.text.len() && self.byte(0) != b')' {
            self.at += if self.byte(0) == b'\\' { 2 } else { 1 };
        }
        self.at = (self.at + 1).min(self.text.len());
        while !self.css.is_char_boundary(self.at) {
            self.at += 1;
        }
        Piece::Url
    }
}

fn short(text: &str) -> Piece {
    let short = text.len() <= 80;
    Piece::Text(if short { text } else { "" }.to_string())
}

fn is_name_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80
}

fn is_name(byte: u8) -> bool {
    is_name_start(byte) || byte.is_ascii_digit() || byte == b'-'
}

/// Where what starts at `at` ends: past the bracket that closes it, if it's one
/// that opens. Brackets of other kinds in between don't close it.
pub fn end_of(pieces: &[Piece], at: usize) -> usize {
    let closing = |piece: &Piece| match piece {
        Piece::Function(_) | Piece::Symbol('(') => Some(')'),
        Piece::Symbol('[') => Some(']'),
        Piece::Symbol('{') => Some('}'),
        _ => None,
    };
    let Some(first) = pieces.get(at).and_then(closing) else {
        return at + 1;
    };
    let mut open = vec![first];
    let mut at = at + 1;
    while let (Some(piece), Some(close)) = (pieces.get(at), open.last()) {
        if *piece == Piece::Symbol(*close) {
            open.pop();
        } else if let Some(close) = closing(piece) {
            open.push(close);
        }
        at += 1;
    }
    at
}

/// Without the spaces around it.
pub fn trim(mut pieces: &[Piece]) -> &[Piece] {
    while let [Piece::Space, rest @ ..] = pieces {
        pieces = rest;
    }
    while let [rest @ .., Piece::Space] = pieces {
        pieces = rest;
    }
    pieces
}

/// The parts between a symbol, where that isn't in brackets.
pub fn parts(pieces: &[Piece], between: char) -> Vec<&[Piece]> {
    let mut parts = Vec::new();
    let (mut start, mut at) = (0, 0);
    while at < pieces.len() {
        if pieces[at] == Piece::Symbol(between) {
            parts.push(trim(&pieces[start..at]));
            start = at + 1;
        }
        at = end_of(pieces, at);
    }
    parts.push(trim(&pieces[start..]));
    parts
}

/// What's in the brackets that open at `at`.
pub fn inside(pieces: &[Piece], at: usize) -> &[Piece] {
    let end = end_of(pieces, at);
    let closed = end > at + 1
        && matches!(pieces[end - 1], Piece::Symbol(')' | ']' | '}'))
        && end <= pieces.len();
    trim(&pieces[at + 1..if closed { end - 1 } else { end }])
}

#[cfg(test)]
mod tests {
    use super::Piece::*;
    use super::*;

    #[test]
    fn splits_css() {
        let name = |name: &str| Ident(name.to_string());
        assert_eq!(
            split("--a:-1.5e1px +.5% /* x */ #0f0 \\31 b"),
            [
                name("--a"),
                Symbol(':'),
                Dimension(-15., "px".to_string()),
                Space,
                Percent(0.5),
                Space,
                Hash("0f0".to_string()),
                Space,
                name("1b"),
            ]
        );
        assert_eq!(
            split("url( data:x;y,{} )url('a')é"),
            [
                Url,
                Function("url".to_string()),
                Text("a".to_string()),
                Symbol(')'),
                name("é"),
            ]
        );
        // Whatever it's given, it comes to an end.
        for broken in [
            "/* x", "'x", "'x\ny'", "url(x", "\\", "a\\", "#", "'\\é", "url(\\é",
        ] {
            split(broken);
        }
    }

    #[test]
    fn finds_where_brackets_close() {
        let pieces = split("(a[)}](b)) c");
        assert_eq!(end_of(&pieces, 0), pieces.len() - 2);
        assert_eq!(parts(&split("a, f(b, c) ,d"), ',').len(), 3);
        assert_eq!(inside(&split("f( x )"), 0), [Ident("x".to_string())]);
        assert_eq!(inside(&split("f(x"), 0), [Ident("x".to_string())]);
        assert!(inside(&split("f("), 0).is_empty());
    }
}
