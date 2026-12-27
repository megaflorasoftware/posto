//! Finds the fonts that are packed in a stylesheet, as `@font-face` rules.

/// One font of a family.
#[derive(Clone, Debug, PartialEq)]
pub struct Face<'a> {
    pub family: String,
    /// From the lightest to the boldest it can be, which mostly are the same.
    pub weight: (f32, f32),
    pub italic: bool,
    /// The font itself, in base64. It may be of any format.
    pub data: &'a str,
}

/// All fonts that come with a stylesheet and have the letters of English. Those
/// that would have to be fetched aren't among them.
pub fn faces(css: &str) -> Vec<Face<'_>> {
    let mut faces = Vec::new();
    let mut scanner = Scanner { css, at: 0 };
    while let Some(start) = scanner.find(|css| starts_with(css, "@font-face")) {
        scanner.at = start + "@font-face".len();
        if scanner.find(|css| css.starts_with('{')).is_none() {
            break;
        }
        scanner.at += 1;
        let begin = scanner.at;
        let end = scanner.find(|css| css.starts_with('}'));
        let end = end.unwrap_or(css.len());
        faces.extend(face(&css[begin..end]));
        scanner.at = end;
    }
    faces
}

fn starts_with(text: &str, word: &str) -> bool {
    let start = text.as_bytes().get(..word.len());
    start.is_some_and(|start| start.eq_ignore_ascii_case(word.as_bytes()))
}

/// Goes through a stylesheet, past what's in quotes, brackets and comments.
struct Scanner<'a> {
    css: &'a str,
    at: usize,
}

impl Scanner<'_> {
    /// The next place where something is, if there is one, and goes there.
    fn find(&mut self, is_it: impl Fn(&str) -> bool) -> Option<usize> {
        let bytes = self.css.as_bytes();
        while self.at < bytes.len() {
            if self.css.is_char_boundary(self.at) && is_it(&self.css[self.at..]) {
                return Some(self.at);
            }
            let after = |from: usize, end: &str| {
                let rest = bytes.get(from..).unwrap_or_default();
                let mut places = rest.windows(end.len());
                let place = places.position(|place| place == end.as_bytes());
                place.map_or(bytes.len(), |place| from + place + end.len())
            };
            self.at = match bytes[self.at] {
                b'/' if bytes.get(self.at + 1) == Some(&b'*') => after(self.at + 2, "*/"),
                quote @ (b'"' | b'\'') => self.past_text(quote),
                b'(' => self.past_brackets(),
                b'\\' => self.at + 2,
                _ => self.at + 1,
            };
        }
        None
    }

    /// A text that isn't closed ends with its line.
    fn past_text(&self, quote: u8) -> usize {
        let bytes = self.css.as_bytes();
        let mut at = self.at + 1;
        while let Some(byte) = bytes.get(at) {
            at += 1;
            match byte {
                b'\\' => at += 1,
                b'\n' => return at,
                byte if *byte == quote => return at,
                _ => {}
            }
        }
        bytes.len()
    }

    fn past_brackets(&self) -> usize {
        let bytes = self.css.as_bytes();
        let mut quote = None;
        let mut depth = 0;
        for (at, byte) in bytes.iter().enumerate().skip(self.at) {
            match (byte, quote) {
                (byte, Some(open)) if *byte == open => quote = None,
                (_, Some(_)) => {}
                (b'"' | b'\'', None) => quote = Some(*byte),
                (b'(', None) => depth += 1,
                (b')', None) => {
                    depth -= 1;
                    if depth == 0 {
                        return at + 1;
                    }
                }
                _ => {}
            }
        }
        bytes.len()
    }
}

fn face(block: &str) -> Option<Face<'_>> {
    let (mut family, mut data) = (None, None);
    let (mut weight, mut italic, mut has_latin) = ((400., 400.), false, true);
    let mut scanner = Scanner { css: block, at: 0 };
    while scanner.at < block.len() {
        let start = scanner.at;
        let end = scanner.find(|css| css.starts_with(';'));
        let mut declaration = block[start..end.unwrap_or(block.len())].trim_start();
        scanner.at = end.unwrap_or(block.len()) + 1;
        while let Some(comment) = declaration.strip_prefix("/*") {
            let after = comment.split_once("*/").map_or("", |(_, after)| after);
            declaration = after.trim_start();
        }
        let Some((name, value)) = declaration.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "font-family" => {
                let name = value.trim_matches(['"', '\'']).trim();
                family = Some(name.to_string()).filter(|name| !name.is_empty());
            }
            "font-weight" => weight = weights(value)?,
            "font-style" => {
                italic = starts_with(value, "italic") || starts_with(value, "oblique");
            }
            "unicode-range" => has_latin = value.split(',').any(has_letters),
            "src" => data = packed(value).or(data),
            _ => {}
        }
    }
    let face = Face {
        family: family?,
        weight,
        italic,
        data: data?,
    };
    has_latin.then_some(face)
}

fn weights(value: &str) -> Option<(f32, f32)> {
    let mut weights = value.split_whitespace().map(|word| match word {
        "normal" => Some(400.),
        "bold" => Some(700.),
        word => word.parse().ok(),
    });
    let first = weights.next()??;
    Some((first, weights.next().flatten().unwrap_or(first)))
}

/// Whether a range such as `U+0000-00FF` has the letter m in it.
fn has_letters(range: &str) -> bool {
    let Some(range) = range.trim().get(2..) else {
        return false;
    };
    let (from, to) = range.split_once('-').unwrap_or((range, range));
    // A question mark stands for any digit.
    let read = |text: &str, any: &str| u32::from_str_radix(&text.replace('?', any), 16);
    let (Ok(from), Ok(to)) = (read(from, "0"), read(to, "F")) else {
        return false;
    };
    (from..=to).contains(&u32::from('m'))
}

/// The first font in a list of sources that's right there.
fn packed(sources: &str) -> Option<&str> {
    let mut rest = sources;
    while let Some(place) = rest.find("url(") {
        let source = rest[place + 4..]
            .trim_start()
            .trim_start_matches(['"', '\'']);
        let end = source.find([')', '"', '\'']).unwrap_or(source.len());
        let source_data = &source[..end];
        rest = &source[end..];
        if starts_with(source_data, "data:") {
            let (kind, data) = source_data.split_once(',')?;
            if kind.trim_end().to_ascii_lowercase().ends_with("base64") {
                return Some(data.trim());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_packed_fonts() {
        let css = "/* @font-face { font-family: No; src: url(data:a;base64,AA) } */
            @font-face { font-family: 'A B'; font-weight: bold; font-style: italic;
                /* src: none; it's: this */ src: local('x;}'), url(b.woff2), url(\"data:font/woff2;charset=utf-8;base64,d09G\")
                    format('woff2') }
            body { content: '@font-face {' } p { content: 'not closed
 }
            @media screen { @FONT-FACE{font-family:C;src:url(data:font/ttf;base64,AAE=)
                format(\"ttf\");font-weight:100 900} }
            @font-face { font-family: D; src: url(https://example.com/d.woff2) }
            @font-face { font-family: E; src: url(data:font/woff2;base64,AA);
                unicode-range: U+0400-045F, U+0490 }
            @font-face { font-family: F; src: url(data:font/woff2;base64,BB);
                unicode-range: U+2000, U+00?? }
            @font-face { src: url(data:font/woff2;base64,AA) }
            @font-face { font-family: G; src: url(data:font/woff2;base64,CC";
        let found = faces(css);
        let read: Vec<_> = found
            .iter()
            .map(|face| (face.family.as_str(), face.weight, face.italic, face.data))
            .collect();
        let expected = [
            ("A B", (700., 700.), true, "d09G"),
            ("C", (100., 900.), false, "AAE="),
            ("F", (400., 400.), false, "BB"),
            ("G", (400., 400.), false, "CC"),
        ];
        assert_eq!(read, expected);
    }

    #[test]
    fn survives_anything() {
        for css in [
            "@font-face",
            "@font-face{",
            "@font-face{é",
            "@font-face{src:url(",
            "'",
            "\\",
            "/*",
            "@font-face{font-weight:x;src:url(data:;base64,A);font-family:A}",
            "é@font-face{:;;}",
            "@font-face{unicode-range:é;font-family:A;src:url(data:,A)}",
        ] {
            assert_eq!(faces(css), [], "{css}");
        }
        assert_eq!(faces(&"@font-face{(".repeat(50_000)), []);
        assert_eq!(faces(&"@font-face{}\"".repeat(50_000)), []);
    }
}
