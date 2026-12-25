//! Reads a content config without running it. It understands literal options
//! written in the config file itself. Anything else, such as a base from a
//! variable or a loader from another module, comes back unresolved with the
//! reason, never as a guess.

use crate::astro::content_config::{
    site_path, CollectionSource, ContentConfig, FieldPath, ImageField, Location, ReferenceField,
};
use crate::media::sources::media_source_annotation;
use regex::Regex;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::LazyLock;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|error| panic!("invalid pattern {pattern}: {error}"))
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

/// The config's text twice, at the same byte offsets.
struct Source {
    /// Without comments.
    text: String,
    /// Also without what's inside strings and regular expressions, so every
    /// bracket and comma left is syntax.
    shape: String,
    regex_flags: BTreeMap<String, String>,
}

impl Source {
    fn new(source: &str) -> Self {
        let bytes = source.as_bytes();
        let (mut text, mut shape) = (bytes.to_vec(), bytes.to_vec());
        let mut regex_flags = BTreeMap::new();
        let blank = |out: &mut [u8], range: Range<usize>| {
            for byte in &mut out[range] {
                if *byte != b'\n' {
                    *byte = b' ';
                }
            }
        };
        let mut i = 0;
        while i < bytes.len() {
            let rest = &bytes[i..];
            let end = if rest.starts_with(b"//") {
                i + source[i..].find('\n').unwrap_or(rest.len())
            } else if rest.starts_with(b"/*") {
                source[i + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |at| i + at + 4)
            } else if matches!(bytes[i], b'"' | b'\'' | b'`') {
                let end = string_end(bytes, i);
                blank(&mut shape, i + 1..(end - 1).max(i + 1));
                i = end;
                continue;
            } else if bytes[i] == b'/' && regex_allowed(&shape[..i]) {
                let close = regex_end(bytes, i);
                let flags = bytes[close..].iter().take_while(|b| is_word(**b)).count();
                if flags > 0 {
                    regex_flags.insert(
                        source[i + 1..close - 1].to_string(),
                        source[close..close + flags].to_string(),
                    );
                }
                blank(&mut shape, i + 1..(close - 1).max(i + 1));
                i = close + flags;
                continue;
            } else {
                i += 1;
                continue;
            };
            blank(&mut text, i..end);
            blank(&mut shape, i..end);
            i = end;
        }
        // Whole characters are blanked byte by byte, so both stay valid.
        let string = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
        Self {
            text: string(text),
            shape: string(shape),
            regex_flags,
        }
    }

    fn trim(&self, range: Range<usize>) -> Range<usize> {
        let text = &self.text[range.clone()];
        let start = range.start + (text.len() - text.trim_start().len());
        start..start + text.trim().len()
    }

    /// The offset of the bracket that closes the one at `open`.
    fn close(&self, open: usize) -> Option<usize> {
        let mut depth = 0;
        for (offset, byte) in self.shape.bytes().enumerate().skip(open) {
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(offset);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// The parts of `range` between its own commas.
    fn parts(&self, range: Range<usize>) -> Vec<Range<usize>> {
        let (mut parts, mut start, mut depth) = (Vec::new(), range.start, 0);
        for offset in range.clone() {
            match self.shape.as_bytes()[offset] {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                b',' if depth == 0 => {
                    parts.push(self.trim(start..offset));
                    start = offset + 1;
                }
                _ => {}
            }
        }
        parts.push(self.trim(start..range.end));
        parts.retain(|part| !part.is_empty());
        parts
    }

    /// The inside of `range` when it's one bracketed expression, perhaps with
    /// a TypeScript `as` or `satisfies` after it.
    fn inside(&self, range: Range<usize>, open: u8) -> Option<Range<usize>> {
        let range = self.trim(range);
        if self.shape.as_bytes().get(range.start) != Some(&open) || range.is_empty() {
            return None;
        }
        let close = self.close(range.start).filter(|close| *close < range.end)?;
        let after = self.text[close + 1..range.end].trim_start();
        (after.is_empty() || after.starts_with("as ") || after.starts_with("satisfies "))
            .then_some(range.start + 1..close)
    }

    fn properties(&self, object: Range<usize>) -> Option<Properties> {
        static KEY: LazyLock<Regex> =
            LazyLock::new(|| regex(r#"^(?:([\w$]+)|"([^"]*)"|'([^']*)')\s*([:(]|$)"#));
        let mut properties = Properties::default();
        for part in self.parts(self.inside(object, b'{')?) {
            let text = &self.text[part.clone()];
            let Some(captures) = KEY.captures(text) else {
                // A spread or a computed key.
                properties.open = true;
                continue;
            };
            let key = (1..=3).find_map(|group| captures.get(group));
            let value = match &captures[4] {
                ":" => self.trim(part.start + captures[0].len()..part.end),
                // Shorthand and methods are their own value.
                _ => part.clone(),
            };
            let key = key.map_or("", |key| key.as_str()).to_string();
            properties.entries.push((key, value));
        }
        Some(properties)
    }

    /// A string written out in full.
    fn literal(&self, range: Range<usize>) -> Option<&str> {
        let range = self.trim(range);
        let text = &self.text[range.clone()];
        let quote = text.chars().next()?;
        let whole = matches!(quote, '"' | '\'' | '`')
            && string_end(self.text.as_bytes(), range.start) == range.end
            && text.len() >= 2;
        let inner = whole.then(|| &text[1..text.len() - 1])?;
        (!inner.contains('\\') && !(quote == '`' && inner.contains("${"))).then_some(inner)
    }

    fn literals(&self, range: Range<usize>) -> Option<Vec<String>> {
        match self.inside(range.clone(), b'[') {
            Some(items) => self
                .parts(items)
                .into_iter()
                .map(|item| self.literal(item).map(str::to_string))
                .collect(),
            None => Some(vec![self.literal(range)?.to_string()]),
        }
    }

    /// The name and arguments of the call `range` starts with, and where it
    /// ends.
    fn call(&self, range: Range<usize>) -> Option<(&str, Range<usize>, usize)> {
        static CALLEE: LazyLock<Regex> = LazyLock::new(|| regex(r"^([\w$.]+)\s*\("));
        let range = self.trim(range);
        let captures = CALLEE.captures(&self.shape[range.clone()])?;
        let open = range.start + captures[0].len() - 1;
        let close = self.close(open).filter(|close| *close < range.end)?;
        let name = captures.get(1)?.range();
        let name = &self.shape[range.start + name.start..range.start + name.end];
        Some((name, open + 1..close, close + 1))
    }

    /// Where the statement around `start` ends: at a semicolon, an unmatched
    /// bracket, or a line that starts a new one.
    fn statement_end(&self, start: usize) -> usize {
        static STATEMENT: LazyLock<Regex> = LazyLock::new(|| {
            regex(r"^\s*(?:const|let|var|export|import|function|type|interface|return)\b")
        });
        let mut depth = 0;
        for (offset, byte) in self.shape.bytes().enumerate().skip(start) {
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' if depth == 0 => return offset,
                b')' | b']' | b'}' => depth -= 1,
                b';' if depth == 0 => return offset,
                b'\n' if depth == 0 && STATEMENT.is_match(&self.shape[offset..]) => return offset,
                _ => {}
            }
        }
        self.shape.len()
    }

    /// The value of a variable, or the body of a function, declared here.
    fn declaration(&self, name: &str) -> Option<Range<usize>> {
        let name = regex::escape(name);
        let pattern = Regex::new(&format!(
            r"(?:^|[^\w$])(?:(?:const|let|var)\s+{name}\s*(?::[^=;]*)?=|function\s+{name}\s*(\())"
        ))
        .ok()?;
        let captures = pattern.captures(&self.shape)?;
        let start = match captures.get(1) {
            Some(open) => {
                let params = self.close(open.start())?;
                params + self.shape[params..].find('{')?
            }
            None => {
                return captures
                    .get(0)
                    .map(|m| m.end()..self.statement_end(m.end()))
            }
        };
        Some(start..self.close(start)? + 1)
    }

    /// What a function gives back, for a schema written as one; otherwise
    /// `range` itself.
    fn returned(&self, range: Range<usize>) -> Range<usize> {
        static ARROW: LazyLock<Regex> =
            LazyLock::new(|| regex(r"^(?:\([^()]*\)|[\w$]+)\s*(?::[^=()]*)?=>\s*"));
        static RETURN: LazyLock<Regex> = LazyLock::new(|| regex(r"\breturn\b"));
        let shape = &self.shape[range.clone()];
        let start = ARROW.find(shape).map_or(0, |arrow| arrow.end());
        let body = range.start + start..range.end;
        if !shape[start..].starts_with('{') {
            return body;
        }
        match RETURN.find_iter(&shape[start..]).last() {
            Some(found) => {
                let start = body.start + found.end();
                start..self.statement_end(start).min(range.end)
            }
            None => body,
        }
    }

    /// Records the references and images in a schema expression.
    fn schema_fields(
        &self,
        expression: Range<usize>,
        prefix: &[String],
        in_list: bool,
        depth: usize,
        out: &mut CollectionSource,
    ) {
        static NAME: LazyLock<Regex> = LazyLock::new(|| regex(r"^[A-Za-z_$][\w$]*"));
        static IMAGE: LazyLock<Regex> =
            LazyLock::new(|| regex(r"(?:^|[^\w$.])(?:image|\w+\s*\.\s*image)\s*\("));
        static REFERENCE: LazyLock<Regex> =
            LazyLock::new(|| regex(r"(?:^|[^\w$.])(reference)\s*\("));
        static ARRAY: LazyLock<Regex> = LazyLock::new(|| regex(r"\barray\s*\("));
        // A schema can name itself.
        if depth > 8 {
            return;
        }
        let range = self.returned(self.trim(expression));
        let range = self.trim(range);
        // Object literals given to a call are fields; the rest of the
        // expression says what this field itself is.
        let mut objects = Vec::new();
        let mut own = self.shape[range.clone()].to_string();
        let mut i = range.start;
        while i < range.end {
            let argument = self.shape.as_bytes()[i] == b'{'
                && self.shape[range.start..i].trim_end().ends_with('(');
            match self.close(i).filter(|close| argument && *close < range.end) {
                Some(close) => {
                    let inside = i + 1 - range.start..close - range.start;
                    own.replace_range(inside.clone(), &" ".repeat(inside.len()));
                    objects.push(i..close + 1);
                    i = close + 1;
                }
                None => i += 1,
            }
        }
        let in_list = in_list || ARRAY.is_match(&own);
        if !prefix.is_empty() {
            if IMAGE.is_match(&own) {
                out.images.push(ImageField {
                    path: prefix.to_vec(),
                    writable: !in_list,
                    media_source: media_source_annotation(&self.text[range.clone()]),
                });
            }
            let target = REFERENCE
                .captures(&own)
                .and_then(|captures| captures.get(1))
                .and_then(|name| self.call(range.start + name.start()..range.end))
                .and_then(|(_, args, _)| self.literal(args));
            if let Some(collection) = target {
                out.references.push(ReferenceField {
                    path: prefix.to_vec(),
                    collection: collection.to_string(),
                });
            }
        }
        if let Some(name) = NAME.find(&own).map(|name| name.as_str()) {
            if !matches!(name, "z" | "image" | "reference") {
                if let Some(declared) = self.declaration(name) {
                    self.schema_fields(declared, prefix, in_list, depth + 1, out);
                }
            }
        }
        for object in objects {
            for (name, value) in self.properties(object).unwrap_or_default().entries {
                let path: FieldPath = [prefix, &[name]].concat();
                self.schema_fields(value, &path, in_list, depth + 1, out);
            }
        }
    }

    /// The collection a `defineCollection` call's arguments describe.
    fn collection(&self, name: &str, args: Range<usize>) -> CollectionSource {
        let Some(options) = self.properties(args) else {
            return CollectionSource::unresolved("its options aren't written out in the config");
        };
        let mut source = match options.get("loader") {
            Some(loader) => self.loader(loader),
            None if options.open => {
                CollectionSource::unresolved("its options aren't written out in the config")
            }
            None => self.without_loader(name, &options),
        };
        if let Some(schema) = options.get("schema") {
            source.has_schema = true;
            self.schema_fields(schema, &[], false, 0, &mut source);
        }
        source
    }

    /// Astro's rule for a collection without a loader: its folder in
    /// `src/content`, apart from names starting with an underscore.
    fn without_loader(&self, name: &str, options: &Properties) -> CollectionSource {
        let data = options
            .get("type")
            .is_some_and(|kind| self.literal(kind) == Some("data"));
        let include = if data {
            vec!["**/*.{json,yaml,yml,toml}".to_string()]
        } else {
            Vec::new()
        };
        CollectionSource {
            custom_ids: data,
            ..CollectionSource::new(Location::Folder {
                base: format!("src/content/{name}"),
                include,
                exclude: vec!["**/_*".into(), "**/_*/**".into()],
            })
        }
    }

    fn loader(&self, loader: Range<usize>) -> CollectionSource {
        let unknown = || CollectionSource::unresolved("its loader isn't one Posto knows");
        let Some((name, args, end)) = self.call(loader.clone()) else {
            return unknown();
        };
        if end != loader.end {
            return unknown();
        }
        let args = self.parts(args);
        match (name, args.as_slice()) {
            ("glob", [options]) => self.glob(options.clone()),
            ("file", [path, options @ ..]) => {
                if !options.is_empty() {
                    return CollectionSource::unresolved(
                        "its file is read with options of its own, such as a parser",
                    );
                }
                let Some(path) = self.literal(path.clone()) else {
                    return CollectionSource::unresolved("its file isn't written as plain text");
                };
                match site_path(path) {
                    Some(path) => CollectionSource::new(Location::File { path }),
                    None => CollectionSource::unresolved("its file is outside the site"),
                }
            }
            // Starlight's loaders are globs over fixed folders.
            ("docsLoader", []) => CollectionSource::new(Location::Folder {
                base: "src/content/docs".into(),
                include: vec!["**/[^_]*.{markdown,mdown,mkdn,mkd,mdwn,md,mdx}".into()],
                exclude: Vec::new(),
            }),
            ("i18nLoader", []) => CollectionSource::new(Location::Folder {
                base: "src/content/i18n".into(),
                include: vec!["**/[^_]*.{json,yml,yaml}".into()],
                exclude: Vec::new(),
            }),
            _ => unknown(),
        }
    }

    fn glob(&self, options: Range<usize>) -> CollectionSource {
        let Some(options) = self.properties(options) else {
            return CollectionSource::unresolved("its glob's options aren't written out");
        };
        let base = match options.get("base") {
            Some(base) => self.literal(base),
            // Without a base, patterns start at the site's own folder.
            None => (!options.open).then_some(""),
        };
        let Some(base) = base else {
            return CollectionSource::unresolved("its glob's base isn't written as plain text");
        };
        let Some(base) = site_path(base) else {
            return CollectionSource::unresolved("its folder is outside the site");
        };
        let patterns = options
            .get("pattern")
            .and_then(|pattern| self.literals(pattern));
        let Some(patterns) = patterns else {
            return CollectionSource::unresolved("its glob's pattern isn't written as plain text");
        };
        let (mut include, mut exclude) = (Vec::new(), Vec::new());
        for pattern in patterns {
            let (list, pattern) = match pattern.strip_prefix('!') {
                Some(negated) => (&mut exclude, negated),
                None => (&mut include, pattern.as_str()),
            };
            list.push(pattern.strip_prefix("./").unwrap_or(pattern).to_string());
        }
        CollectionSource {
            custom_ids: options.get("generateId").is_some() || options.open,
            ..CollectionSource::new(Location::Folder {
                base,
                include,
                exclude,
            })
        }
    }
}

/// An object literal's properties. `open` when it may have others.
#[derive(Default)]
struct Properties {
    entries: Vec<(String, Range<usize>)>,
    open: bool,
}

impl Properties {
    fn get(&self, key: &str) -> Option<Range<usize>> {
        let mut entries = self.entries.iter().rev();
        entries
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.clone())
    }
}

/// The offset after the string that starts at `start`.
fn string_end(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            byte if byte == quote => return i + 1,
            // Only templates span lines.
            b'\n' if quote != b'`' => return i,
            b'$' if quote == b'`' && bytes.get(i + 1) == Some(&b'{') => {
                let mut depth = 0;
                i += 1;
                while i < bytes.len() {
                    match bytes[i] {
                        b'{' => depth += 1,
                        b'}' => depth -= 1,
                        b'"' | b'\'' | b'`' => {
                            i = string_end(bytes, i);
                            continue;
                        }
                        _ => {}
                    }
                    if depth == 0 {
                        break;
                    }
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    bytes.len()
}

/// The offset after the closing slash of the expression that starts at
/// `start`.
fn regex_end(bytes: &[u8], start: usize) -> usize {
    let (mut i, mut class) = (start + 1, false);
    while i < bytes.len() && bytes[i] != b'\n' {
        match bytes[i] {
            b'\\' => i += 1,
            b'[' => class = true,
            b']' => class = false,
            b'/' if !class => return i + 1,
            _ => {}
        }
        i += 1;
    }
    i.min(bytes.len())
}

/// Whether a slash after `before` starts a regular expression, rather than
/// dividing by one.
fn regex_allowed(before: &[u8]) -> bool {
    before
        .iter()
        .rev()
        .find(|byte| !byte.is_ascii_whitespace())
        .is_none_or(|byte| b"(,=:[!&|?{};+-*%<>~^".contains(byte))
}

/// Reads the source of a content config.
pub fn scan_content_config(source: &str) -> ContentConfig {
    static COLLECTIONS: LazyLock<Regex> =
        LazyLock::new(|| regex(r"(?:^|[^\w$])const\s+collections\s*(?::[^=;]*)?=\s*"));
    let source = Source::new(source);
    let mut config = ContentConfig {
        regex_flags: source.regex_flags.clone(),
        ..ContentConfig::default()
    };
    let exported = COLLECTIONS
        .find(&source.shape)
        .map(|found| found.end()..source.statement_end(found.end()))
        .and_then(|value| source.properties(value));
    let Some(exported) = exported else {
        return config;
    };
    config.complete = !exported.open;
    for (name, value) in exported.entries {
        let value = match source.shape[value.clone()].contains('(') {
            true => Some(value),
            false => source.declaration(&source.text[value]),
        };
        let collection = value
            .and_then(|value| source.call(value))
            .filter(|(callee, ..)| *callee == "defineCollection")
            .map(|(_, args, _)| source.collection(&name, args))
            .unwrap_or_else(|| {
                CollectionSource::unresolved("the content config takes it from somewhere else")
            });
        config.collections.insert(name, collection);
    }
    config
}
