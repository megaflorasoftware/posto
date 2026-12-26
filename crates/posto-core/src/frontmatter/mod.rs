//! Frontmatter: the fields a content file starts with, as YAML (`---`), TOML
//! (`+++`) or JSON (a bare object, or `---json`).
//!
//! A file keeps its format, fences, byte order mark and line endings, and one
//! that wasn't edited is written back byte for byte. A block Posto can't edit
//! ([`FrontmatterError`]) is kept as it is, and never gets a second one above
//! it.

mod fences;

use crate::document::EditableDoc;
pub use crate::document::{DocumentFormat, SetOptions};
use crate::js::ast::parse_literal;
use crate::project::data_document::{
    data_document_format, parse_data_document, serialize_data_document, ParsedDataDocument,
};
use crate::schema::matching::is_content_file;
use fences::Block;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::fmt;

/// The text files whose first lines can be frontmatter.
const EXTENSIONS: [&str; 12] = [
    "md", "mdx", "markdown", "html", "htm", "njk", "liquid", "webc", "hbs", "mustache", "ejs",
    "pug",
];

/// Whether files with this one's extension can have frontmatter.
pub fn can_have_frontmatter(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, extension)| {
        EXTENSIONS
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    })
}

/// The same for a file of a collection. One of a type that Posto doesn't know
/// can have it too, and a data file is all fields.
pub fn entry_can_have_fields(path: &str) -> bool {
    can_have_frontmatter(path) || !is_content_file(path)
}

/// Whether a file that starts with `text` seems to have frontmatter, readable
/// or not.
pub fn opens_frontmatter(text: &str) -> bool {
    fences::opening(text.trim_start_matches('\u{feff}').trim_start()).is_some()
}

/// How a new file's frontmatter is written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FrontmatterFormat {
    /// Between `---` lines.
    #[default]
    Yaml,
    /// Between `+++` lines.
    Toml,
    /// A bare object, as Hugo reads it.
    Json,
    /// Between `---json` and `---`, as Eleventy reads it.
    FencedJson,
}

impl FrontmatterFormat {
    /// The format of the file that starts with `text`, of which a few dozen
    /// bytes are enough.
    pub fn of_opening(text: &str) -> Option<Self> {
        fences::opening_format(text)
    }

    fn document(self) -> DocumentFormat {
        match self {
            Self::Yaml => DocumentFormat::Yaml,
            Self::Toml => DocumentFormat::Toml,
            Self::Json | Self::FencedJson => DocumentFormat::Json,
        }
    }
}

/// Why a file's frontmatter can't be edited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrontmatterError {
    /// The parser's message.
    Syntax {
        format: DocumentFormat,
        message: String,
    },
    /// Valid, but not a map of fields.
    NotFields,
    /// The opening fence has no closing one.
    Unclosed { fence: String },
    /// A fence for a format Posto doesn't read, such as `---js`.
    Unsupported { fence: String },
    /// The same as the first two, for a data file.
    Data {
        format: DocumentFormat,
        /// The parser's, if that's what is wrong.
        message: Option<String>,
    },
}

impl FrontmatterError {
    /// Whether there are fields in a format Posto reads, with a mistake that
    /// hides them.
    pub fn is_broken(&self) -> bool {
        matches!(
            self,
            Self::Syntax { .. }
                | Self::Data {
                    message: Some(_),
                    ..
                }
        )
    }

    /// What's wrong, for the user.
    pub fn summary(&self) -> String {
        match self {
            Self::Syntax { format, .. } => {
                format!("the frontmatter has a {} syntax error.", format.label())
            }
            Self::NotFields => "the frontmatter isn't a list of fields.".to_string(),
            Self::Unclosed { fence } => {
                format!("the frontmatter that starts with {fence} is never closed.")
            }
            Self::Unsupported { fence } if fences::is_javascript(fence) => {
                format!("the frontmatter is JavaScript ({fence}), which Posto doesn't change.")
            }
            Self::Unsupported { fence } => format!("Posto can't read {fence} frontmatter."),
            Self::Data {
                format,
                message: Some(_),
            } => format!("the file has a {} syntax error.", format.label()),
            Self::Data { .. } => "the file isn't an object with fields.".to_string(),
        }
    }
}

impl fmt::Display for FrontmatterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax { message, .. } => f.write_str(message),
            Self::NotFields => f.write_str("The frontmatter isn't a list of fields"),
            Self::Unclosed { fence } => write!(f, "The frontmatter's {fence} is never closed"),
            Self::Unsupported { fence } => write!(f, "Posto can't read {fence} frontmatter"),
            Self::Data { message, .. } => {
                f.write_str(message.as_deref().unwrap_or("The file isn't an object"))
            }
        }
    }
}

/// A file taken apart. Edit `doc` and `body`, then [`serialize_file`].
#[derive(Clone, Debug)]
pub struct ParsedFile {
    pub doc: EditableDoc,
    pub body: String,
    pub had_frontmatter: bool,
    /// Set when the file starts with a block that can't be edited. `doc` has
    /// no values then, and is not written.
    pub error: Option<FrontmatterError>,
    /// What comes before the block: a byte order mark, blank lines.
    prefix: String,
    /// The lines around the fields, with their line breaks. For a file
    /// without frontmatter, those it would get.
    open: String,
    close: String,
    /// The fields as they were read.
    block: String,
    /// It's a data file: all of it is the fields, and there's no body.
    is_data: bool,
    /// Its last line has no line break.
    is_open: bool,
}

impl ParsedFile {
    /// A file with no frontmatter yet, which would get YAML.
    pub fn new(body: impl Into<String>) -> Self {
        Self::with_format(FrontmatterFormat::Yaml, body)
    }

    /// A file with no frontmatter yet, which would get this format's.
    pub fn with_format(format: FrontmatterFormat, body: impl Into<String>) -> Self {
        let body = body.into();
        let newline = match body.find('\n') {
            Some(at) if body[..at].ends_with('\r') => "\r\n",
            _ => "\n",
        };
        let (open, close) = match format {
            FrontmatterFormat::Yaml => ("---", "---"),
            FrontmatterFormat::Toml => ("+++", "+++"),
            FrontmatterFormat::Json => ("", ""),
            FrontmatterFormat::FencedJson => ("---json", "---"),
        };
        let line = |fence: &str| format!("{fence}{newline}");
        Self {
            doc: EditableDoc::empty(format.document()),
            body,
            had_frontmatter: false,
            error: None,
            prefix: String::new(),
            open: if open.is_empty() {
                String::new()
            } else {
                line(open)
            },
            close: line(close),
            block: String::new(),
            is_data: false,
            is_open: false,
        }
    }

    /// A new file at `path`, which has frontmatter in this format unless it's a
    /// data file.
    pub fn at(path: &str, format: FrontmatterFormat) -> Self {
        match data_document_format(path) {
            Some(format) => Self::of_data(EditableDoc::empty(format), false),
            None => Self::with_format(format, ""),
        }
    }

    fn of_data(doc: EditableDoc, is_open: bool) -> Self {
        let error = match (doc.error(), doc.to_value()) {
            (Some(message), _) => Some(Some(message.to_string())),
            (None, Value::Object(_) | Value::Null) => None,
            (None, _) => Some(None),
        };
        Self {
            error: error.map(|message| FrontmatterError::Data {
                format: doc.format(),
                message,
            }),
            had_frontmatter: true,
            block: doc.source().to_string(),
            is_data: true,
            is_open,
            open: String::new(),
            close: String::new(),
            doc,
            ..Self::new("")
        }
    }

    /// Whether all of the file is its fields.
    pub fn is_data(&self) -> bool {
        self.is_data
    }

    /// The fields for whoever only reads them, which can be more than those that
    /// can be edited: an object in JavaScript without anything to run.
    fn readable(&self) -> Option<Cow<'_, EditableDoc>> {
        match &self.error {
            None => Some(Cow::Borrowed(&self.doc)),
            Some(FrontmatterError::Unsupported { fence }) if fences::is_javascript(fence) => {
                // Eleventy runs anything else as statements.
                let object = self.block.trim_start().starts_with('{');
                let object = object.then(|| parse_literal(&self.block)).flatten()?;
                let values = object.to_json().filter(Value::is_object)?;
                let doc = EditableDoc::parse(&values.to_string(), DocumentFormat::Json);
                Some(Cow::Owned(doc))
            }
            Some(_) => None,
        }
    }

    /// How the lines of the frontmatter end.
    pub fn newline(&self) -> &'static str {
        if self.open.ends_with("\r\n") || self.close.ends_with("\r\n") {
            "\r\n"
        } else {
            "\n"
        }
    }

    /// The fields' text, ending in a line break where a fence follows.
    fn fields(&self) -> String {
        if self.error.is_some() || (self.had_frontmatter && self.doc.source() == self.block) {
            return self.block.clone();
        }
        let source = self.doc.source();
        if self.is_data {
            let text =
                serialize_data_document(&ParsedDataDocument::of(self.doc.clone(), self.is_open));
            // A new file ends its last line, and has none without a field.
            let is_new = self.block.trim().is_empty() || self.block == "{}";
            return match () {
                _ if !is_new || self.is_open => text,
                _ if self.doc.is_empty() && self.doc.format() != DocumentFormat::Json => {
                    source.to_string()
                }
                _ if text.ends_with('\n') => text,
                _ => text + "\n",
            };
        }
        // An empty document writes nothing, unless comments are all it has.
        let mut text = match &self.doc {
            EditableDoc::Yaml(doc) if !self.doc.is_empty() => doc.to_yaml(),
            EditableDoc::Yaml(_)
                if !source
                    .lines()
                    .any(|line| line.trim_start().starts_with('#')) =>
            {
                String::new()
            }
            _ => source.to_string(),
        };
        if !text.is_empty() && !text.ends_with('\n') && !self.open.is_empty() {
            text.push_str(self.newline());
        }
        // A block that had no lines doesn't know how the file ends them.
        if self.newline() == "\r\n" && !self.block.contains('\n') {
            text = text.replace("\r\n", "\n").replace('\n', "\r\n");
        }
        text
    }
}

/// Takes apart the file of an entry, by what it's called: a data file is all
/// fields, and any other text can have frontmatter.
pub fn parse_entry(path: &str, content: &str) -> ParsedFile {
    let Some(format) = data_document_format(path) else {
        return parse_file(content);
    };
    let unmarked = content.trim_start_matches('\u{feff}');
    let parsed = parse_data_document(unmarked, format);
    let is_open = parsed.is_open();
    ParsedFile {
        prefix: content[..content.len() - unmarked.len()].to_string(),
        ..ParsedFile::of_data(parsed.doc, is_open)
    }
}

pub fn parse_file(content: &str) -> ParsedFile {
    let unmarked = content.trim_start_matches('\u{feff}');
    let mark = &content[..content.len() - unmarked.len()];
    let without = || ParsedFile {
        prefix: mark.to_string(),
        ..ParsedFile::new(unmarked)
    };
    // Hugo and Astro allow blank lines above the block.
    let start = fences::first_line(unmarked);
    let Some(block) = fences::find(&unmarked[start..]) else {
        return without();
    };
    let below_blank = start > 0;
    let prefix = content[..mark.len() + start].to_string();
    let rest = &unmarked[start..];
    let (split, format) = match block {
        Block::Fields { split, format } => (split, format),
        // Below a blank line these are more likely to be the body's.
        Block::Unclosed { .. } | Block::Unsupported { .. } if below_blank => return without(),
        Block::Unclosed { fence } => {
            return ParsedFile {
                error: Some(FrontmatterError::Unclosed { fence }),
                had_frontmatter: true,
                prefix,
                open: String::new(),
                close: String::new(),
                ..ParsedFile::new(rest)
            }
        }
        Block::Unsupported { fence, split } => {
            return ParsedFile {
                error: Some(FrontmatterError::Unsupported { fence }),
                had_frontmatter: true,
                prefix,
                open: rest[..split.open].to_string(),
                block: rest[split.open..split.close].to_string(),
                close: rest[split.close..split.body].to_string(),
                ..ParsedFile::new(&rest[split.body..])
            }
        }
    };
    let open = &rest[..split.open];
    let block = &rest[split.open..split.close];
    let doc = EditableDoc::parse(block, format);
    let error = match (doc.error(), doc.to_value()) {
        (Some(message), _) => Some(FrontmatterError::Syntax {
            format,
            message: message.to_string(),
        }),
        (None, Value::Object(_) | Value::Null) => None,
        (None, _) if below_blank => return without(),
        (None, _) => Some(FrontmatterError::NotFields),
    };
    ParsedFile {
        doc,
        had_frontmatter: true,
        error,
        prefix,
        open: open.to_string(),
        close: rest[split.close..split.body].to_string(),
        block: block.to_string(),
        body: rest[split.body..].to_string(),
        is_data: false,
        is_open: false,
    }
}

pub fn serialize_file(parsed: &ParsedFile) -> String {
    let ParsedFile {
        prefix,
        open,
        close,
        body,
        ..
    } = parsed;
    if !parsed.had_frontmatter && parsed.doc.is_empty() {
        // A body that starts with a rule would be taken for frontmatter.
        // Empty frontmatter above it says where the body starts.
        let reread = parse_file(body);
        return if reread.had_frontmatter {
            format!("{prefix}{open}{close}{body}")
        } else {
            format!("{prefix}{body}")
        };
    }
    // The last line of a file may have no line break until something follows.
    let gap = if body.is_empty() || close.is_empty() || close.ends_with('\n') {
        ""
    } else {
        parsed.newline()
    };
    format!("{prefix}{open}{}{close}{gap}{body}", parsed.fields())
}

/// What a file's frontmatter says, for whoever only reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrontMatter {
    /// Empty when the block can't be read.
    pub values: Map<String, Value>,
    /// The scalars as the sidebar shows and sorts them, by the names that
    /// templates have for them: `title`, and `seo.title` for one in an object.
    pub scalars: Vec<(String, String)>,
    /// There's a block that can't be read, so what it says isn't known.
    pub unread: bool,
}

impl FrontMatter {
    /// `None` for a file without any.
    pub fn read(content: &str) -> Option<Self> {
        Self::of(parse_file(content))
    }

    /// What the file of an entry says, by what it's called.
    pub fn read_entry(path: &str, content: &str) -> Option<Self> {
        Self::of(parse_entry(path, content))
    }

    fn of(parsed: ParsedFile) -> Option<Self> {
        if !parsed.had_frontmatter {
            return None;
        }
        let Some(doc) = parsed.readable() else {
            return Some(Self {
                unread: true,
                ..Self::default()
            });
        };
        Some(Self {
            values: doc.plain_values(),
            scalars: doc.named_scalars(),
            unread: false,
        })
    }
}

/// Top-level scalar frontmatter values in their sidebar representation, in
/// document order; `None` without any, or when the block can't be read.
pub fn scalar_frontmatter(content: &str) -> Option<Vec<(String, String)>> {
    let parsed = parse_file(content);
    Some(parsed.readable()?.scalars()).filter(|pairs| !pairs.is_empty())
}
