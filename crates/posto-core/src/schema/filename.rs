//! Filename templates: naming new files and renaming them as their
//! frontmatter changes.

use super::validate::validate_value;
use super::values::starting_value;
use crate::jsext::js_trim;
use crate::types::{Collection, Field, UNSUPPORTED};
use chrono::{DateTime, FixedOffset};
use regex::{Captures, Regex};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

/// Stringifies a scalar field value. Objects/arrays have no filename-safe
/// representation, so they're treated as empty rather than `[object Object]`.
fn scalar_string(value: Option<&Value>) -> String {
    value.map(crate::js::scalar_string).unwrap_or_default()
}

/// File extension the collection's entries use: the explicit `extension`
/// setting, else the extension of its `filename` template. `None` when
/// neither names one — callers should then accept any extension.
pub fn collection_extension(entry: &Collection) -> Option<String> {
    if let Some(extension) = entry
        .extension
        .as_ref()
        .filter(|extension| !extension.is_empty())
    {
        return Some(extension.clone());
    }
    static EXTENSION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\.([a-z0-9]+)$").unwrap());
    let filename = entry.filename.as_deref()?;
    EXTENSION
        .captures(filename)
        .map(|captures| captures[1].to_lowercase())
}

/// The field new-entry filenames derive from: the one named `title`, else the
/// first that can name something, which a switch, an image or a list can't.
pub fn primary_field(entry: &Collection) -> Option<&Field> {
    entry
        .fields
        .iter()
        .find(|field| field.name == "title")
        .or_else(|| {
            let mut fields = entry.fields.iter();
            fields.find(|field| {
                let unnamed = ["object", "boolean", "image", UNSUPPORTED];
                !unnamed.contains(&field.kind.as_str()) && !field.is_list()
            })
        })
}

/// Slugification for filenames: lowercase, non-alphanumerics collapsed to `-`.
pub fn slugify(value: &str) -> String {
    let decomposed: String = value
        .to_lowercase()
        .nfkd()
        .filter(|c| !('\u{300}'..='\u{36F}').contains(c))
        .collect();
    let mut slug = String::new();
    let mut gap = false;
    for c in decomposed.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap && !slug.is_empty() {
                slug.push('-');
            }
            gap = false;
            slug.push(c);
        } else {
            gap = true;
        }
    }
    slug
}

/// Default filename pattern for collections without a `filename` setting.
pub const DEFAULT_FILENAME_PATTERN: &str = "{year}-{month}-{day}-{primary}.md";

const DATE_TOKENS: [&str; 6] = ["year", "month", "day", "hour", "minute", "second"];

/// The dates that a template can have in it, for [`generate_filename`].
pub fn date_tokens(now: DateTime<FixedOffset>) -> BTreeMap<String, String> {
    use chrono::{Datelike, Timelike};
    BTreeMap::from([
        ("year".to_string(), now.year().to_string()),
        ("month".to_string(), format!("{:02}", now.month())),
        ("day".to_string(), format!("{:02}", now.day())),
        ("hour".to_string(), format!("{:02}", now.hour())),
        ("minute".to_string(), format!("{:02}", now.minute())),
        ("second".to_string(), format!("{:02}", now.second())),
    ])
}

/// Filename template for the entry's new files: the entry's `filename`
/// setting, else an adapter-provided fallback, else the date-prefixed default.
pub fn entry_filename_pattern(entry: &Collection) -> &str {
    entry
        .filename
        .as_deref()
        .or(entry.filename_fallback.as_deref())
        .unwrap_or(DEFAULT_FILENAME_PATTERN)
}

const UNTITLED_FIELD: &str = "title";

/// Frontmatter field a filename token reads. `{primary}` and its historical
/// `{slug}` alias resolve to the entry's primary field. `None` when either
/// alias can't resolve because the entry has no primary field.
fn filename_field_name(entry: &Collection, token: &str, explicit_field: bool) -> Option<String> {
    if !explicit_field && (token == "primary" || token == "slug") {
        return match primary_field(entry) {
            Some(field) => Some(field.name.clone()),
            // Without a schema, new files start with a title.
            None => entry.fields.is_empty().then(|| UNTITLED_FIELD.to_string()),
        };
    }
    Some(token.to_string())
}

static FIELD_TEMPLATE_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{(?:fields\.)?([^}|]+)(\|slug)?\}").unwrap());

/// Expands field tokens shared by filename and media-folder templates.
/// `{fields.x}` (or `{x}`) inserts the trimmed scalar; `|slug` slugifies it.
/// Returns `None` while any referenced field is missing or empty.
pub fn expand_field_template(template: &str, values: &Map<String, Value>) -> Option<String> {
    let mut missing = false;
    let expanded = FIELD_TEMPLATE_TOKEN.replace_all(template, |captures: &Captures| {
        let name = &captures[1];
        let mut value = values.get(name);
        if value.is_none() && name.contains('.') {
            let mut current: Option<&Value> = None;
            let mut container = Some(values);
            for part in name.split('.') {
                let Some(object) = container else {
                    current = None;
                    break;
                };
                current = object.get(part);
                container = current.and_then(Value::as_object);
            }
            value = current;
        }
        let text = scalar_string(value);
        if js_trim(&text).is_empty() {
            missing = true;
            return String::new();
        }
        if captures.get(2).is_some() {
            slugify(&text)
        } else {
            js_trim(&text).to_string()
        }
    });
    (!missing).then(|| expanded.into_owned())
}

/// The names of the fields in a template that [`expand_field_template`] takes.
pub(crate) fn template_fields(template: &str) -> impl Iterator<Item = String> + '_ {
    let tokens = FIELD_TEMPLATE_TOKEN.captures_iter(template);
    tokens.map(|captures| captures[1].to_string())
}

struct FilenameFieldToken {
    name: String,
    slugged: bool,
}

/// Field dependencies in a filename pattern. Primary/slug aliases retain
/// their legacy slugified behavior; explicit fields are raw unless `|slug`
/// is present.
fn filename_field_tokens(pattern: &str, entry: &Collection) -> Vec<FilenameFieldToken> {
    let mut tokens = Vec::new();
    for captures in FIELD_TEMPLATE_TOKEN.captures_iter(pattern) {
        let token = &captures[1];
        let explicit_field = captures[0].starts_with("{fields.");
        if !explicit_field && DATE_TOKENS.contains(&token) {
            continue;
        }
        let Some(name) = filename_field_name(entry, token, explicit_field) else {
            continue;
        };
        tokens.push(FilenameFieldToken {
            name,
            slugged: captures.get(2).is_some() || token == "primary" || token == "slug",
        });
    }
    tokens
}

/// Expands a filename pattern: `{year}`/`{month}`/`{day}`/`{hour}`/
/// `{minute}`/`{second}` from the current time (or `dates` overrides), and
/// `{primary}`/`{slug}`/`{fields.x}`/`{x}` from `values` (resolved via
/// `filename_field_name`). Explicit fields are inserted raw; adding
/// `|slug` slugifies them. The primary/slug aliases remain slugified for
/// backwards compatibility.
pub fn generate_filename(
    pattern: &str,
    entry: &Collection,
    values: &Map<String, Value>,
    dates: Option<&BTreeMap<String, String>>,
) -> String {
    let mut date_tokens = date_tokens(chrono::Local::now().fixed_offset());
    if let Some(dates) = dates {
        date_tokens.extend(
            dates
                .iter()
                .map(|(key, value)| (key.clone(), value.clone())),
        );
    }
    static DATE_TOKEN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\{(year|month|day|hour|minute|second)\}").unwrap());
    let dated = DATE_TOKEN.replace_all(pattern, |captures: &Captures| {
        date_tokens
            .get(&captures[1])
            .cloned()
            .unwrap_or_else(|| "undefined".to_string())
    });
    FIELD_TEMPLATE_TOKEN
        .replace_all(&dated, |captures: &Captures| {
            let token = &captures[1];
            let explicit_field = captures[0].starts_with("{fields.");
            let Some(name) = filename_field_name(entry, token, explicit_field) else {
                return "untitled".to_string(); // `{primary}` with no primary field
            };
            let alias = !explicit_field && (token == "primary" || token == "slug");
            let text = scalar_string(values.get(&name));
            if text.is_empty() {
                let missing = if alias { "untitled" } else { "" };
                return missing.to_string();
            }
            let slugged = captures.get(2).is_some() || alias;
            if slugged {
                slugify(&text)
            } else {
                js_trim(&text).to_string()
            }
        })
        .into_owned()
}

/// Frontmatter field names a filename pattern derives from (resolved via
/// `filename_field_name`). Date tokens are excluded — they come from the
/// clock, not from content.
pub fn pattern_fields(pattern: &str, entry: &Collection) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for token in filename_field_tokens(pattern, entry) {
        if !names.contains(&token.name) {
            names.push(token.name);
        }
    }
    names
}

/// The text field an entry is known by: `title` or `name`, as the sidebar
/// shows it, else the one its filename derives from.
fn title_field(entry: &Collection) -> Option<&Field> {
    let text =
        |field: &&Field| matches!(field.kind.as_str(), "string" | "text") && !field.is_list();
    ["title", "name"]
        .iter()
        .find_map(|name| {
            let mut fields = entry.fields.iter();
            fields.find(|field| field.name == *name).filter(text)
        })
        .or_else(|| primary_field(entry).filter(text))
}

/// The day of `now`, as a date field holds it.
fn today(field: &Field, now: DateTime<FixedOffset>) -> Value {
    let text = if field.options.time == Some(true) {
        now.to_utc().format("%Y-%m-%dT%H:%M:%SZ")
    } else {
        // As in the filename.
        now.format("%Y-%m-%d")
    };
    Value::String(text.to_string())
}

/// What a new entry's file starts with: field defaults, "Untitled" for its
/// title, today for the dates it needs, and empty values for what else is
/// required and can be empty. The rest is left out for the user to fill in.
pub fn new_entry_values(pattern: &str, entry: &Collection) -> Map<String, Value> {
    new_entry_values_at(chrono::Local::now().fixed_offset(), pattern, entry)
}

/// [`new_entry_values`] for a site with a clock of its own.
pub fn new_entry_values_at(
    now: DateTime<FixedOffset>,
    pattern: &str,
    entry: &Collection,
) -> Map<String, Value> {
    let named = pattern_fields(pattern, entry);
    let title = title_field(entry).map(|field| &field.name);
    let mut values = Map::new();
    for field in entry.fields.iter().filter(|field| field.name != "body") {
        let in_name = named.contains(&field.name);
        let mut value = starting_value(field, &values);
        let empty = |value: &Value| value.is_null() || value.as_str() == Some("");
        if value.as_ref().is_none_or(empty) && !field.is_list() {
            let untitled = Value::String("Untitled".into());
            if title == Some(&field.name) && validate_value(field, &untitled).is_none() {
                value = Some(untitled);
            } else if field.kind == "date" && (in_name || field.required == Some(true)) {
                value = Some(today(field, now));
            } else if let Some(default) = field.options.build_default.as_ref().filter(|_| in_name) {
                value = Some(default.clone());
            }
        }
        if let Some(value) = value {
            values.insert(field.name.clone(), value);
        }
    }
    if entry.fields.is_empty() {
        values.insert(UNTITLED_FIELD.into(), Value::String("Untitled".into()));
    }
    // JavaScript lists index-like keys first, and the form iterates in order.
    let mut values = Value::Object(values);
    crate::jsext::js_key_order(&mut values);
    match values {
        Value::Object(values) => values,
        _ => Map::new(),
    }
}

/// ISO 639-1 codes, run together.
const LANGUAGES: &str = "aaabaeafakamanarasavayazbabebgbhbibmbnbobrbscacechcocrcscucvcydadedvdzeeeleneoeseteufafffifjfofrfygagdglgngugvhahehihohrhthuhyhziaidieigiiikioisitiujajvkakgkikjkkklkmknkokrkskukvkwkylalblglilnloltlulvmgmhmimkmlmnmrmsmtmynanbndnengnlnnnonrnvnyocojomorospapiplpsptqurmrnrorurwsascsdsesgsiskslsmsnsosqsrssstsusvswtatetgthtitktltntotrtstttwtyugukuruzvevivowawoxhyiyozazhzu";

/// The language a translation has in its name, with the dot before it: `.fr`
/// in `first.fr.md`, `.pt-br` in `first.pt-br.md`.
fn language_suffix(name: &str) -> Option<&str> {
    let (stem, _) = name.rsplit_once('.')?;
    let dot = stem.rfind('.').filter(|dot| *dot > 0)?;
    let (language, region) = match stem[dot + 1..].split_once(['-', '_']) {
        Some((language, region)) => (language, Some(region)),
        None => (&stem[dot + 1..], None),
    };
    let known = language.len() == 2
        && LANGUAGES
            .as_bytes()
            .chunks(2)
            .any(|code| code == language.as_bytes());
    let is_region = |region: &str| {
        (2..=4).contains(&region.len()) && region.bytes().all(|byte| byte.is_ascii_alphanumeric())
    };
    (known && region.is_none_or(is_region)).then(|| &stem[dot..])
}

/// Whether a file is its folder's own page (`index.md`), in any language. Such
/// a name says what the file is.
fn is_index_file(name: &str) -> bool {
    name.starts_with("index.")
}

/// A filename template as that for a name alone, and the index file it names
/// in a folder of that name: `{primary}` and `index.md` for
/// `{primary}/index.md`. Other templates name a file.
pub fn bundle_pattern(pattern: &str) -> Option<(&str, &str)> {
    let (folder, file) = pattern.rsplit_once('/')?;
    let is_bundle = is_index_file(file) && !folder.contains('/');
    is_bundle.then_some((folder, file))
}

/// What a filename template calls an entry, without the file's type.
fn stem_pattern(pattern: &str) -> &str {
    static EXTENSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.[A-Za-z0-9]+$").unwrap());
    let stem = bundle_pattern(pattern).map(|(folder, _)| folder);
    stem.unwrap_or_else(|| {
        let end = EXTENSION.find(pattern).map(|found| found.start());
        &pattern[..end.unwrap_or(pattern.len())]
    })
}

/// [`renamed_filename`] for an entry that is a folder, called `current_name`.
pub fn renamed_folder(
    pattern: &str,
    entry: &Collection,
    values: &Map<String, Value>,
    current_name: &str,
) -> Option<String> {
    renamed(stem_pattern(pattern), entry, values, current_name, None)
}

/// Filename a file should have after its frontmatter changed, per the
/// pattern. An index file keeps its name, a translation its language, and any
/// file its extension: the template's is for new ones. Date/time tokens keep the values baked into the current filename
/// when it still matches the pattern (a title edit must not move an old
/// post's date prefix to today); only when it doesn't do they fall back to
/// now. Returns `None` when the pattern derives from no fields, a needed
/// field is empty (mid-edit states shouldn't produce broken names), or the
/// name is already correct.
pub fn renamed_filename(
    pattern: &str,
    entry: &Collection,
    values: &Map<String, Value>,
    current_name: &str,
) -> Option<String> {
    if is_index_file(current_name) {
        return None;
    }
    // Where new entries are folders, a file is still named like them.
    let extension = current_name.rfind('.').filter(|dot| *dot > 0);
    let extension = extension.map_or("", |dot| &current_name[dot..]);
    let pattern = format!("{}{extension}", stem_pattern(pattern));
    let language = language_suffix(current_name);
    renamed(&pattern, entry, values, current_name, language)
}

fn renamed(
    pattern: &str,
    entry: &Collection,
    values: &Map<String, Value>,
    current_name: &str,
    language: Option<&str>,
) -> Option<String> {
    if pattern_fields(pattern, entry).is_empty() {
        return None;
    }
    let untranslated = match (language, current_name.rsplit_once('.')) {
        (Some(language), Some((stem, extension))) => {
            let stem = stem.strip_suffix(language).unwrap_or(stem);
            format!("{stem}.{extension}")
        }
        _ => current_name.to_string(),
    };
    for token in filename_field_tokens(pattern, entry) {
        let text = scalar_string(values.get(&token.name));
        if js_trim(&text).is_empty() || (token.slugged && slugify(&text).is_empty()) {
            return None;
        }
    }
    static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([^}]+)\}").unwrap());
    let mut captured: Vec<&str> = Vec::new();
    let mut source = String::from("^");
    let mut last = 0;
    for captures in TOKEN.captures_iter(pattern) {
        let whole = captures.get(0).map_or(0..0, |whole| whole.range());
        source.push_str(&regex::escape(&pattern[last..whole.start]));
        let token = captures.get(1).map_or("", |token| token.as_str());
        if token == "year" {
            source.push_str("([0-9]{4})");
            captured.push(token);
        } else if DATE_TOKENS.contains(&token) {
            source.push_str("([0-9]{2})");
            captured.push(token);
        } else {
            source.push_str("(?:[^/]*?)");
        }
        last = whole.end;
    }
    source.push_str(&regex::escape(&pattern[last..]));
    source.push('$');
    let mut dates = BTreeMap::new();
    let matches = Regex::new(&source).ok();
    if let Some(found) = matches.as_ref().and_then(|regex| {
        let names = [current_name, untranslated.as_str()];
        names.into_iter().find_map(|name| regex.captures(name))
    }) {
        for (index, token) in captured.iter().enumerate() {
            if let Some(value) = found.get(index + 1) {
                dates.insert(token.to_string(), value.as_str().to_string());
            }
        }
    }
    let mut next = generate_filename(pattern, entry, values, Some(&dates));
    // Unless the template names the language itself.
    if let (Some(language), None) = (language, language_suffix(&next)) {
        next.insert_str(next.rfind('.').unwrap_or(next.len()), language);
    }
    if next == current_name || next.is_empty() || next.contains('/') || next.starts_with('.') {
        return None;
    }
    Some(next)
}
