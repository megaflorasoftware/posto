//! What Hugo starts new content with: an archetype, which is a Go template.
//!
//! `hugo new content` could do it, but fails when any page of the site has an
//! error, leaving a placeholder behind, and needs Hugo. So the expressions
//! archetypes have are worked out here, as Hugo 0.173 does. What isn't known
//! is left out, and said so.

use super::config::HugoConfig;
use crate::types::{PathKind, ProjectIo};
use chrono::{DateTime, Datelike, FixedOffset, SecondsFormat, Timelike};
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;

/// The template for an entry.
pub(crate) struct Archetype {
    pub source: String,
    /// Files that go beside the entry, by their path in its folder.
    pub files: Vec<(String, String)>,
}

/// A new page, which is what an archetype can ask about.
pub(crate) struct Page<'a> {
    pub config: &'a HugoConfig,
    /// The entry's file in the content folder: `posts/trip/index.md`.
    pub path: &'a str,
    pub now: DateTime<FixedOffset>,
}

/// What an archetype made, and the expressions that were left out of it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Rendered {
    pub content: String,
    pub left_out: Vec<String>,
}

impl Archetype {
    /// The one Hugo takes for an entry in `section`: the section's, else the
    /// default, and in each case the site's before its themes'. `folder` asks
    /// for a folder's archetype first, for an entry that is one.
    pub fn find(
        root: &str,
        config: &HugoConfig,
        section: &str,
        folder: bool,
        io: &dyn ProjectIo,
    ) -> Option<Self> {
        let own = config.text("archetypeDir");
        let own = own.unwrap_or_else(|| "archetypes".into());
        let themes = config.themes().into_iter();
        let folders: Vec<_> = std::iter::once(own)
            .chain(themes.map(|theme| format!("{theme}/archetypes")))
            .collect();
        for name in [section, "default"].iter().filter(|name| !name.is_empty()) {
            if folder {
                let found = folders.iter().find_map(|folder| {
                    let folder = format!("{root}/{folder}/{name}");
                    let source = io.read_text_file_optional(&format!("{folder}/index.md"));
                    Some((source.ok()??, folder))
                });
                if let Some((source, folder)) = found {
                    let listed = io.list_dir_files_optional(&folder, &[]).ok().flatten();
                    let files = listed.into_iter().flatten().filter_map(|file| {
                        let inside = file.path.strip_prefix(&folder)?.strip_prefix('/')?;
                        let inside = inside.to_string();
                        (inside != "index.md" && !inside.starts_with('.'))
                            .then_some((file.path, inside))
                    });
                    return Some(Self {
                        source,
                        files: files.collect(),
                    });
                }
            }
            let found = folders.iter().find_map(|folder| {
                let path = format!("{root}/{folder}/{name}.md");
                io.read_text_file_optional(&path).ok()?
            });
            if let Some(source) = found {
                return Some(Self {
                    source,
                    files: Vec::new(),
                });
            }
        }
        None
    }

    /// Whether the section has a folder to copy for each new entry.
    pub fn is_folder(root: &str, config: &HugoConfig, section: &str, io: &dyn ProjectIo) -> bool {
        let own = config.text("archetypeDir");
        let own = own.unwrap_or_else(|| "archetypes".into());
        let path = format!("{root}/{own}/{section}/index.md");
        !section.is_empty() && io.path_exists(&path, Some(PathKind::File)).unwrap_or(false)
    }
}

/// Hugo's own, for a site without any.
pub(crate) const BUILT_IN: &str = "---\ntitle: \"{{ replace .File.ContentBaseName \"-\" \" \" | title }}\"\ndate: {{ .Date }}\ndraft: true\n---\n";

#[derive(Clone, Debug, PartialEq)]
enum Token {
    /// A name with what follows its dots: `.File.Dir`, `site.Title`, `replace`.
    Name(String),
    /// `.Year` right after a parenthesis.
    Member(String),
    Variable(String),
    Text(String),
    Number(f64),
    Open,
    Close,
    Pipe,
    Assign,
}

fn tokens(source: &str) -> Option<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut chars = source.char_indices().peekable();
    while let Some((start, char)) = chars.next() {
        let mut take = |accept: &dyn Fn(char) -> bool| {
            let mut end = start + char.len_utf8();
            while let Some((at, next)) = chars.next_if(|(_, next)| accept(*next)) {
                end = at + next.len_utf8();
            }
            &source[start..end]
        };
        let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
        tokens.push(match char {
            c if c.is_whitespace() => continue,
            '(' => Token::Open,
            ')' => Token::Close,
            '|' => Token::Pipe,
            ':' | '=' => {
                if char == ':' {
                    chars.next_if(|(_, next)| *next == '=')?;
                }
                Token::Assign
            }
            '`' => {
                let end = source[start + 1..].find('`')? + start + 1;
                while chars.next_if(|(at, _)| *at <= end).is_some() {}
                Token::Text(source[start + 1..end].to_string())
            }
            '"' => {
                let mut escaped = false;
                let end = source[start + 1..].find(|c: char| {
                    let ends = c == '"' && !escaped;
                    escaped = c == '\\' && !escaped;
                    ends
                })? + start
                    + 1;
                while chars.next_if(|(at, _)| *at <= end).is_some() {}
                Token::Text(serde_json::from_str(&source[start..=end]).ok()?)
            }
            '$' => Token::Variable(take(&is_word).to_string()),
            c if c.is_ascii_digit() || c == '-' => {
                Token::Number(take(&|c| c.is_ascii_digit() || c == '.').parse().ok()?)
            }
            '.' if start > 0 && source[..start].ends_with(')') => {
                Token::Member(take(&is_word).to_string())
            }
            c if is_word(c) => Token::Name(take(&is_word).to_string()),
            _ => return None,
        });
    }
    Some(tokens)
}

/// What a template tag does.
enum Tag<'a> {
    Comment,
    /// Goes with an `end`.
    Block,
    End,
    Expression(&'a str),
}

fn tag(inner: &str) -> Tag<'_> {
    let inner = inner.trim();
    if inner.starts_with("/*") {
        return Tag::Comment;
    }
    match inner.split_whitespace().next().unwrap_or_default() {
        "if" | "range" | "with" | "block" | "define" => Tag::Block,
        "end" => Tag::End,
        _ => Tag::Expression(inner),
    }
}

/// The end of the tag that starts at `start`, past its braces. Braces in text
/// don't count.
fn tag_end(source: &str, start: usize) -> Option<usize> {
    let mut quote = None;
    let mut skip = false;
    for (at, char) in source[start..].char_indices() {
        match (quote, char) {
            _ if skip => skip = false,
            (Some('"'), '\\') => skip = true,
            (Some(open), char) if open == char => quote = None,
            (None, '"' | '`') => quote = Some(char),
            (None, '}') if source[start + at..].starts_with("}}") => return Some(start + at + 2),
            _ => {}
        }
    }
    None
}

pub(crate) fn render(source: &str, page: &Page) -> Rendered {
    let mut rendered = Rendered::default();
    let mut variables = HashMap::new();
    let mut rest = 0;
    // The tags open around this one, all of which are left out.
    let mut depth = 0usize;
    let mut trim_next = false;
    let text = |rendered: &mut Rendered, text: &str, trimmed: &mut bool, depth: usize| {
        let text = match std::mem::take(trimmed) {
            true => text.trim_start(),
            false => text,
        };
        if depth == 0 {
            rendered.content.push_str(text);
        }
    };
    while let Some(start) = source[rest..].find("{{").map(|at| at + rest) {
        // Shortcodes are for the page, not for its archetype.
        if source[start..].starts_with("{{<") || source[start..].starts_with("{{%") {
            let end = source[start..].find("}}").map(|at| start + at + 2);
            let end = end.unwrap_or(source.len());
            text(&mut rendered, &source[rest..end], &mut trim_next, depth);
            rest = end;
            continue;
        }
        let Some(end) = tag_end(source, start + 2) else {
            break;
        };
        text(&mut rendered, &source[rest..start], &mut trim_next, depth);
        rest = end;
        let mut inner = &source[start + 2..end - 2];
        if let Some(trimmed) = inner.strip_prefix("- ") {
            inner = trimmed;
            if depth == 0 {
                rendered.content.truncate(rendered.content.trim_end().len());
            }
        }
        if let Some(trimmed) = inner.strip_suffix(" -") {
            inner = trimmed;
            trim_next = true;
        }
        match tag(inner) {
            Tag::Comment => {}
            Tag::Block => {
                if depth == 0 {
                    rendered
                        .left_out
                        .push(format!("{{{{ {} }}}}", inner.trim()));
                }
                depth += 1;
            }
            Tag::End => depth = depth.saturating_sub(1),
            Tag::Expression(_) if depth > 0 => {}
            Tag::Expression(expression) => {
                let mut evaluation = Evaluation {
                    page,
                    variables: &mut variables,
                    tokens: tokens(expression).unwrap_or_default(),
                    at: 0,
                };
                match evaluation.statement() {
                    Some(value) => rendered.content.push_str(&value),
                    None => rendered.left_out.push(format!("{{{{ {expression} }}}}")),
                }
            }
        }
    }
    text(&mut rendered, &source[rest..], &mut trim_next, depth);
    rendered
}

#[derive(Clone, Debug, PartialEq)]
enum Data {
    Json(Value),
    Time(DateTime<FixedOffset>),
}

impl From<String> for Data {
    fn from(text: String) -> Self {
        Self::Json(Value::String(text))
    }
}

impl Data {
    /// As a template prints it. Maps have no use in a page.
    fn text(&self) -> Option<String> {
        match self {
            Self::Json(Value::String(text)) => Some(text.clone()),
            Self::Json(value @ (Value::Number(_) | Value::Bool(_))) => {
                Some(crate::js::scalar_string(value))
            }
            Self::Json(Value::Array(items)) => {
                let items: Option<Vec<_>> = items
                    .iter()
                    .map(|item| Self::Json(item.clone()).text())
                    .collect();
                Some(format!("[{}]", items?.join(" ")))
            }
            // Go says which offset it is again.
            Self::Time(_) | Self::Json(_) => None,
        }
    }

    fn time(&self) -> Option<DateTime<FixedOffset>> {
        match self {
            Self::Time(time) => Some(*time),
            Self::Json(value) => DateTime::parse_from_rfc3339(value.as_str()?).ok(),
        }
    }
}

struct Evaluation<'a> {
    page: &'a Page<'a>,
    variables: &'a mut HashMap<String, Data>,
    tokens: Vec<Token>,
    at: usize,
}

impl Evaluation<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        token
    }

    /// What a tag prints; `None` when it can't be told.
    fn statement(&mut self) -> Option<String> {
        if let [Token::Variable(name), Token::Assign, ..] = self.tokens.as_slice() {
            let name = name.clone();
            self.at = 2;
            let value = self.pipeline()?;
            self.variables.insert(name, value);
            return self.peek().is_none().then(String::new);
        }
        let value = self.pipeline()?;
        self.peek().is_none().then(|| value.text())?
    }

    fn pipeline(&mut self) -> Option<Data> {
        let mut value = self.command(None)?;
        while self.peek() == Some(&Token::Pipe) {
            self.at += 1;
            value = self.command(Some(value))?;
        }
        Some(value)
    }

    /// A function with its arguments, the last of which came through a pipe,
    /// or a value by itself.
    fn command(&mut self, piped: Option<Data>) -> Option<Data> {
        if let Some(Token::Name(name)) = self.peek() {
            let name = name.clone();
            if !name.starts_with('.') || name.ends_with(".Format") {
                self.at += 1;
                let mut arguments = Vec::new();
                while !matches!(self.peek(), None | Some(Token::Pipe | Token::Close)) {
                    arguments.push(self.operand()?);
                }
                arguments.extend(piped);
                return self.call(&name, &arguments);
            }
        }
        match piped {
            Some(_) => None,
            None => self.operand(),
        }
    }

    fn operand(&mut self) -> Option<Data> {
        let value = match self.next()? {
            Token::Text(text) => text.into(),
            Token::Number(number) => Data::Json(match number.fract() == 0.0 {
                true => Value::from(number as i64),
                false => Value::from(number),
            }),
            Token::Variable(name) => self.variables.get(&name)?.clone(),
            Token::Name(name) => self.call(&name, &[])?,
            Token::Open => {
                let value = self.pipeline()?;
                (self.next()? == Token::Close).then_some(value)?
            }
            _ => return None,
        };
        if let Some(Token::Member(member)) = self.peek() {
            let member = member.trim_start_matches('.').to_string();
            self.at += 1;
            return time_part(value.time()?, &member);
        }
        Some(value)
    }

    /// A field of the page or the site.
    fn field(&self, name: &str) -> Option<Data> {
        let page = self.page;
        let (folder, file) = page.path.rsplit_once('/').unwrap_or(("", page.path));
        let (base, extension) = file.rsplit_once('.').unwrap_or((file, ""));
        let base = page.without_language(base);
        let is_index = matches!(base, "index" | "_index");
        // A page that's its folder goes by the folder's name.
        let content_name = match folder.rsplit('/').next() {
            Some(name) if is_index && !name.is_empty() => name,
            _ => base,
        };
        let section = page.path.split_once('/').map_or("", |(section, _)| section);
        let text = |text: &str| Some(Data::from(text.to_string()));
        let site = name
            .strip_prefix("site.")
            .or_else(|| name.strip_prefix(".Site."));
        if let Some(name) = site {
            return page.site_field(name);
        }
        match name {
            ".Name" | ".File.ContentBaseName" => text(content_name),
            ".Type" => text(if section.is_empty() { "page" } else { section }),
            ".Date" => text(&page.date()),
            ".File.Section" => text(section),
            ".File.Dir" => text(&format!("{folder}/")),
            ".File.Path" => text(page.path),
            ".File.LogicalName" => text(file),
            ".File.BaseFileName" => text(file.rsplit_once('.').map_or(file, |(base, _)| base)),
            ".File.TranslationBaseName" => text(base),
            ".File.Ext" => text(extension),
            _ => None,
        }
    }

    fn call(&self, name: &str, arguments: &[Data]) -> Option<Data> {
        if name.starts_with('.') || name.starts_with("site.") {
            return match (name.strip_suffix(".Format"), arguments) {
                (Some(date), [layout]) => {
                    let time = self.field(date)?.time()?;
                    Some(go_format(time, &layout.text()?)?.into())
                }
                (None, []) => self.field(name),
                _ => None,
            };
        }
        for now in ["now", "time.Now"] {
            let Some(part) = name.strip_prefix(now) else {
                continue;
            };
            return match (part, arguments) {
                ("", []) => Some(Data::Time(self.page.now)),
                (".Format", [layout]) => Some(go_format(self.page.now, &layout.text()?)?.into()),
                (part, []) => time_part(self.page.now, part.strip_prefix('.')?),
                _ => None,
            };
        }
        let texts: Option<Vec<String>> = arguments.iter().map(Data::text).collect();
        let short = name.strip_prefix("strings.").unwrap_or(name);
        if let ("default", [default, value]) = (short, arguments) {
            let empty = value.text().is_some_and(|text| text.is_empty());
            return Some(if empty { default } else { value }.clone());
        }
        if let ("dateFormat" | "time.Format", [layout, date]) = (short, arguments) {
            return Some(go_format(date.time()?, &layout.text()?)?.into());
        }
        let texts = texts?;
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let done = match (short, texts.as_slice()) {
            ("replace" | "Replace", [text, from, to]) => text.replace(from, to),
            ("replaceRE" | "ReplaceRE", [pattern, to, text]) => {
                let pattern = Regex::new(pattern).ok()?;
                pattern.replace_all(text, *to).into_owned()
            }
            ("title" | "Title", [text]) => self.page.title(text),
            ("humanize" | "inflect.Humanize", [text]) => humanize(text),
            ("lower" | "ToLower", [text]) => text.to_lowercase(),
            ("upper" | "ToUpper", [text]) => text.to_uppercase(),
            ("FirstUpper", [text]) => first_upper(text),
            ("trim" | "Trim", [text, set]) => {
                let set: Vec<char> = set.chars().collect();
                text.trim_matches(set.as_slice()).to_string()
            }
            ("TrimSpace", [text]) => text.trim().to_string(),
            ("TrimPrefix", [prefix, text]) => text.strip_prefix(prefix).unwrap_or(text).to_string(),
            ("TrimSuffix", [suffix, text]) => text.strip_suffix(suffix).unwrap_or(text).to_string(),
            ("print" | "fmt.Print" | "string" | "cast.ToString" | "safeHTML", [text]) => {
                text.to_string()
            }
            ("printf" | "fmt.Printf", [format, rest @ ..]) => printf(format, rest)?,
            _ => return None,
        };
        Some(done.into())
    }
}

impl Page<'_> {
    /// `first` for `first.fr`, where French is one of the site's languages.
    fn without_language<'a>(&self, base: &'a str) -> &'a str {
        let languages = self.config.get(&["languages"]);
        base.rsplit_once('.')
            .filter(|(_, code)| {
                languages.is_some_and(|languages| languages.get(code.to_lowercase()).is_some())
            })
            .map_or(base, |(base, _)| base)
    }

    fn date(&self) -> String {
        let zone = self.config.text("timeZone").unwrap_or_default();
        let utc = matches!(zone.as_str(), "UTC" | "Etc/UTC" | "GMT");
        match utc {
            true => {
                let now = self.now.with_timezone(&chrono::Utc);
                now.to_rfc3339_opts(SecondsFormat::Secs, true)
            }
            false => self.now.to_rfc3339_opts(SecondsFormat::Secs, true),
        }
    }

    fn site_field(&self, name: &str) -> Option<Data> {
        if matches!(
            name,
            "Language.Lang" | "Language.LanguageCode" | "Language.Locale"
        ) {
            return Some(self.config.default_language().into());
        }
        let path: Vec<&str> = name.split('.').collect();
        let known = matches!(path[0], "Title" | "Params" | "Copyright" | "BaseURL");
        self.config
            .get(&path)
            .filter(|_| known)
            .cloned()
            .map(Data::Json)
    }

    /// In the style of the Associated Press, unless the site has another.
    fn title(&self, text: &str) -> String {
        const SMALL: [&str; 20] = [
            "a", "an", "and", "as", "at", "but", "by", "en", "for", "if", "in", "nor", "of", "on",
            "or", "the", "to", "v", "vs", "via",
        ];
        let style = self.config.text("titleCaseStyle").unwrap_or_default();
        let style = style.to_lowercase();
        if style == "none" {
            return text.to_string();
        }
        if style == "firstupper" {
            return first_upper(text);
        }
        let words: Vec<&str> = text.split(' ').collect();
        let count = words.len();
        let words = words.into_iter().enumerate().map(|(index, word)| {
            let small = style != "go" && SMALL.contains(&word);
            match small && index > 0 && index + 1 < count {
                true => word.to_string(),
                false => first_upper(word),
            }
        });
        words.collect::<Vec<_>>().join(" ")
    }
}

fn first_upper(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

pub(crate) fn humanize(text: &str) -> String {
    first_upper(text.replace(['-', '_'], " ").trim())
}

fn printf(format: &str, arguments: &[&str]) -> Option<String> {
    let mut arguments = arguments.iter();
    let mut out = String::new();
    let mut chars = format.chars();
    while let Some(char) = chars.next() {
        if char != '%' {
            out.push(char);
            continue;
        }
        match chars.next()? {
            '%' => out.push('%'),
            's' | 'v' | 'd' => out.push_str(arguments.next()?),
            'q' => out.push_str(&Value::from(*arguments.next()?).to_string()),
            _ => return None,
        }
    }
    arguments.next().is_none().then_some(out)
}

fn time_part(time: DateTime<FixedOffset>, part: &str) -> Option<Data> {
    let number = |number: i64| Some(Data::Json(Value::from(number)));
    match part {
        "Year" => number(time.year().into()),
        "Day" => number(time.day().into()),
        "YearDay" => number(time.ordinal().into()),
        "Hour" => number(time.hour().into()),
        "Minute" => number(time.minute().into()),
        "Second" => number(time.second().into()),
        "Unix" => number(time.timestamp()),
        "Month" => Some(time.format("%B").to_string().into()),
        "Weekday" => Some(time.format("%A").to_string().into()),
        _ => None,
    }
}

/// A date in a layout of Go's, which is how it writes 2 January 2006, 15:04:05
/// at UTC-7. `None` for one of Hugo's own names, such as `:date_long`.
fn go_format(time: DateTime<FixedOffset>, layout: &str) -> Option<String> {
    // Longer ones first where one starts another.
    const PARTS: [(&str, &str); 26] = [
        ("January", "%B"),
        ("Jan", "%b"),
        ("Monday", "%A"),
        ("Mon", "%a"),
        ("MST", "%Z"),
        ("2006", "%Y"),
        ("Z07:00", "Z"),
        ("-07:00", "%:z"),
        ("-0700", "%z"),
        ("002", "%j"),
        ("01", "%m"),
        ("02", "%d"),
        ("03", "%I"),
        ("04", "%M"),
        ("05", "%S"),
        ("06", "%y"),
        ("15", "%H"),
        ("PM", "%p"),
        ("pm", "%P"),
        ("_2", "%e"),
        ("1", "%-m"),
        ("2", "%-d"),
        ("3", "%-I"),
        ("4", "%-M"),
        ("5", "%-S"),
        ("%", "%%"),
    ];
    if layout.starts_with(':') || layout.contains("MST") {
        return None;
    }
    let mut out = String::new();
    let mut rest = layout;
    while let Some(char) = rest.chars().next() {
        let part = PARTS.iter().find(|(go, _)| rest.starts_with(go));
        match part {
            Some((go, "Z")) => {
                match time.offset().local_minus_utc() {
                    0 => out.push('Z'),
                    _ => out.push_str(&time.format("%:z").to_string()),
                }
                rest = &rest[go.len()..];
            }
            Some((go, ours)) => {
                out.push_str(&time.format(ours).to_string());
                rest = &rest[go.len()..];
            }
            None => {
                out.push(char);
                rest = &rest[char.len_utf8()..];
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoFiles;

    impl ProjectIo for NoFiles {
        fn path_exists(&self, _: &str, _: Option<PathKind>) -> Result<bool, String> {
            Ok(false)
        }
        fn read_text_file_optional(&self, path: &str) -> Result<Option<String>, String> {
            let config = "title = 'My Site'\n[params]\nauthor = 'Ada'\n[params.deep]\nKey = 'v'\n\
                          [languages.en]\n[languages.fr]\n";
            Ok((path == "/site/hugo.toml").then(|| config.to_string()))
        }
        fn list_dir_files_optional(
            &self,
            _: &str,
            _: &[&str],
        ) -> Result<Option<Vec<crate::types::DirFile>>, String> {
            Ok(None)
        }
    }

    fn render_at(path: &str, source: &str) -> Rendered {
        let config = HugoConfig::read("/site", "development", &NoFiles);
        let now = DateTime::parse_from_rfc3339("2026-12-25T02:20:01-05:00").expect("a date");
        let config = &config;
        render(source, &Page { config, path, now })
    }

    /// The same template through `hugo new content`, version 0.173.1.
    #[test]
    fn knows_what_hugo_knows() {
        let source = "name={{ .Name }}|type={{ .Type }}|date={{ .Date }}|cbn={{ .File.ContentBaseName }}|dir={{ .File.Dir }}|path={{ .File.Path }}|logical={{ .File.LogicalName }}|section={{ .File.Section }}|ext={{ .File.Ext }}|t={{ replace .Name \"-\" \" \" | title }}|h={{ humanize .Name }}|a={{ site.Params.author }}|a2={{ .Site.Params.deep.key }}|st={{ .Site.Title }}|n={{ now.Format \"2006-01-02\" }}|{{ time.Now.Year }}|{{ dateFormat \"Jan 2, 2006\" .Date }}|lang={{ .Site.Language.Lang }}|fu={{ strings.FirstUpper \"abc d\" }}";
        for (path, expected) in [
            ("about.md", "name=about|type=page|date=2026-12-25T02:20:01-05:00|cbn=about|dir=/|path=about.md|logical=about.md|section=|ext=md|t=About|h=About|a=Ada|a2=v|st=My Site|n=2026-12-25|2026|Dec 25, 2026|lang=en|fu=Abc d"),
            ("posts/my-trip-to-the-sea.md", "name=my-trip-to-the-sea|type=posts|date=2026-12-25T02:20:01-05:00|cbn=my-trip-to-the-sea|dir=posts/|path=posts/my-trip-to-the-sea.md|logical=my-trip-to-the-sea.md|section=posts|ext=md|t=My Trip to the Sea|h=My trip to the sea|a=Ada|a2=v|st=My Site|n=2026-12-25|2026|Dec 25, 2026|lang=en|fu=Abc d"),
            ("posts/a-bundle/index.md", "name=a-bundle|type=posts|date=2026-12-25T02:20:01-05:00|cbn=a-bundle|dir=posts/a-bundle/|path=posts/a-bundle/index.md|logical=index.md|section=posts|ext=md|t=A Bundle|h=A bundle|a=Ada|a2=v|st=My Site|n=2026-12-25|2026|Dec 25, 2026|lang=en|fu=Abc d"),
        ] {
            let rendered = render_at(path, source);
            assert_eq!(rendered.content, expected);
            assert_eq!(rendered.left_out, [""; 0]);
        }
        assert_eq!(render_at("posts/a.fr.md", "{{ .Name }}").content, "a");
    }

    #[test]
    fn titles_are_cased_as_hugo_does() {
        for (name, title) in [
            ("a-tale-of-two-cities", "A Tale of Two Cities"),
            ("what-is-it-for", "What Is It For"),
            ("iphone-and-the-web", "Iphone and the Web"),
            ("how-to-do-it-with-go", "How to Do It With Go"),
            ("over-the-top", "Over the Top"),
            ("an-in-depth-look", "An in Depth Look"),
        ] {
            let path = format!("{name}.md");
            let rendered = render_at(&path, "{{ replace .Name \"-\" \" \" | title }}");
            assert_eq!(rendered.content, title);
        }
    }

    #[test]
    fn leaves_out_what_it_cannot_know_and_says_so() {
        let source = "a {{ .File.UniqueID }}\n{{ range .Site.Pages }}{{ if .Draft }}x{{ end }}{{ end }}\n\
                      {{- /* note */ -}}\n  {{< figure src=\"{{ .Name }}\" >}} {{% x %}}\n\
                      {{ $name := .Name | upper }}{{ printf \"%s!\" $name }} {{ (now).Year }} {{ getenv \"X\" }}{";
        let rendered = render_at("posts/one.md", source);
        assert_eq!(
            rendered.content,
            "a{{< figure src=\"{{ .Name }}\" >}} {{% x %}}\nONE! 2026 {"
        );
        assert_eq!(
            rendered.left_out,
            [
                "{{ .File.UniqueID }}",
                "{{ range .Site.Pages }}",
                "{{ getenv \"X\" }}"
            ]
        );
    }

    #[test]
    fn dates_take_gos_layouts() {
        let time = DateTime::parse_from_rfc3339("2026-02-03T04:05:06+02:00").expect("a date");
        for (layout, expected) in [
            ("2006-01-02T15:04:05Z07:00", "2026-02-03T04:05:06+02:00"),
            (
                "Monday, 2 January 2006 3:04 PM",
                "Tuesday, 3 February 2026 4:05 AM",
            ),
            ("Mon Jan _2 06 -0700", "Tue Feb  3 26 +0200"),
        ] {
            assert_eq!(go_format(time, layout).as_deref(), Some(expected));
        }
        assert_eq!(go_format(time, ":date_long"), None);
    }
}
