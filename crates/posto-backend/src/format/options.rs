//! What Prettier's command would find out about a file by itself: its options, and
//! whether to leave it alone. The Prettier that an app has gets them given.
//!
//! What can't be told for sure is an error, and the file isn't formatted then.

use super::tools::{Formatter, Setup};
use super::{trust, Failure};
use crate::paths::PathExt as _;
use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// The first version of Prettier that formats as the app's own does.
const OLDEST: u32 = 3;

/// The most spaces that a tab can be.
const WIDEST: u64 = 64;

type Options = Map<String, Value>;

/// The options for the file at `path`. `None` for one that the site has Prettier ignore.
pub(super) fn find(setup: &Setup, path: &str) -> Result<Option<Options>, Failure> {
    let other = |why: &str| Failure::from(why.to_string());
    let unsure = || other("its configuration has patterns that Posto can't read");
    if setup.has_hook_options() {
        return Err(other("a hook for pre-commit has options for it"));
    }
    if setup.version.is_some_and(|version| version < OLDEST) {
        return Err(other("the site has an older version"));
    }
    let path = &setup.real_path(path);
    let folder = setup.real_path(&setup.folder.to_text());
    if is_ignored(Path::new(&folder), path).ok_or_else(unsure)? {
        return Ok(None);
    }
    let configs = Formatter::Prettier.configs();
    let config = trust::prettier_config(path, &setup.top, configs);
    let config = config.ok_or_else(|| other("its configuration could run code"))?;
    let mut options = editor_config(path, &setup.top).ok_or_else(unsure)?;
    if let Some((file, Value::Object(mut config))) = config {
        let overrides = config.remove("overrides");
        config.remove("$schema");
        options.append(&mut config);
        let folder = file.parent().unwrap_or(&file).to_text();
        let relative = path.strip_prefix(&format!("{folder}/")).unwrap_or(path);
        for one in overrides.iter().filter_map(Value::as_array).flatten() {
            if is_for(one, relative).ok_or_else(unsure)? {
                let own = one["options"].as_object().cloned();
                options.extend(own.unwrap_or_default());
            }
        }
    }
    // Prettier runs in the app, which would be out of memory.
    let is_sane = |width: &Value| width.as_u64().is_some_and(|width| width <= WIDEST);
    if !options.get("tabWidth").is_none_or(is_sane) {
        return Err(other("its tabs are too wide"));
    }
    Ok(Some(options))
}

/// Whether an override is for the file at `path`. Globs without a slash are for its name,
/// and then so are those of `excludeFiles`, whatever they have.
fn is_for(one: &Value, path: &str) -> Option<bool> {
    let globs = |name: &str| match &one[name] {
        Value::Array(globs) => globs.iter().filter_map(Value::as_str).collect(),
        Value::String(glob) => vec![glob.as_str()],
        _ => Vec::new(),
    };
    let has = |globs: &[&str], text: &str| {
        let mut found = false;
        for glob in globs {
            // This isn't the opposite there.
            if glob.starts_with('!') || glob.contains("[!") {
                return None;
            }
            let glob = glob.trim_start_matches("./");
            found |= glob == path || pattern(glob, false)?.is_match(text);
        }
        Some(found)
    };
    let excluded = globs("excludeFiles");
    let name = path.rsplit('/').next().unwrap_or(path);
    let (paths, names): (Vec<_>, Vec<_>) =
        globs("files").iter().partition(|glob| glob.contains('/'));
    let is_in = |globs: &[&str], text: &str| Some(has(globs, text)? && !has(&excluded, text)?);
    Some(is_in(&names, name)? || is_in(&paths, path)?)
}

/// Whether the files that list what to ignore, in the folder where Prettier is run,
/// have it. They're read as Git reads its own.
fn is_ignored(folder: &Path, path: &str) -> Option<bool> {
    let Some(path) = path.strip_prefix(&format!("{}/", folder.to_text())) else {
        return Some(false);
    };
    if path.split('/').any(|part| part == "node_modules") {
        return Some(true);
    }
    for name in [".gitignore", ".prettierignore"] {
        let file = folder.join(name);
        if file.symlink_metadata().is_err() {
            continue;
        }
        let mut rules = Vec::new();
        for line in trust::read(&file)?.lines() {
            rules.extend(Rule::read(line)?);
        }
        // What's in a folder that's ignored can't be taken out of that.
        let ends = path.match_indices('/').map(|(end, _)| (end, true));
        for (end, is_folder) in ends.chain([(path.len(), false)]) {
            let mut rules = rules.iter().rev();
            let last = rules.find(|rule| {
                (is_folder || !rule.is_for_folders) && rule.pattern.is_match(&path[..end])
            });
            if last.is_some_and(|rule| !rule.is_exception) {
                return Some(true);
            }
        }
    }
    Some(false)
}

struct Rule {
    pattern: Regex,
    is_exception: bool,
    is_for_folders: bool,
}

impl Rule {
    /// `Some(None)` for a line without one.
    fn read(line: &str) -> Option<Option<Self>> {
        let line = line.trim_end();
        // An escaped space at the end is part of a name.
        if line.is_empty() || line.starts_with('#') {
            return Some(None);
        }
        let rule = line.strip_prefix('!');
        let is_exception = rule.is_some();
        let rule = rule.unwrap_or(line);
        let own = rule.trim_end_matches('/');
        let glob = match own.strip_prefix('/') {
            Some(own) => own.to_string(),
            None if own.contains('/') => own.to_string(),
            None => format!("**/{own}"),
        };
        // They have no braces.
        let glob = glob.replace('{', "\\{").replace('}', "\\}");
        Some(Some(Self {
            pattern: pattern(&glob, true)?,
            is_exception,
            is_for_folders: rule.ends_with('/'),
        }))
    }
}

/// The options that the `.editorconfig` files around a file have for it, up to its
/// repository's folder.
fn editor_config(path: &str, top: &Path) -> Option<Options> {
    let mut all = Vec::new();
    for folder in Path::new(path).ancestors().skip(1) {
        let file = folder.join(".editorconfig");
        if file.symlink_metadata().is_ok() {
            let source = trust::read(&file)?.to_lowercase();
            let is_root = source
                .lines()
                .take_while(|line| !line.trim().starts_with('['));
            let is_root = is_root
                .filter_map(property)
                .any(|(name, value)| name == "root" && value == "true");
            all.push((folder, trust::read(&file)?));
            if is_root {
                break;
            }
        }
        if folder == top || folder.join(".git").exists() {
            break;
        }
    }
    let mut properties = BTreeMap::new();
    for (folder, source) in all.iter().rev() {
        let relative = Path::new(path).strip_prefix(folder).ok()?.to_text();
        let mut is_for_it = false;
        for line in source.lines().map(str::trim) {
            let section = line
                .strip_prefix('[')
                .and_then(|line| line.strip_suffix(']'));
            if let Some(section) = section {
                let glob = match section.strip_prefix('/') {
                    Some(section) => section.to_string(),
                    None if section.contains('/') => section.to_string(),
                    None => format!("**/{section}"),
                };
                // There, it's any text in a part of a name as well.
                is_for_it = glob_with(&glob, false, ".*")?.is_match(&relative);
            } else if let Some((name, value)) = property(line).filter(|_| is_for_it) {
                properties.insert(name.to_lowercase(), value.to_lowercase());
            }
        }
    }
    Some(prettier_options(properties))
}

fn property(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.starts_with(['#', ';']) {
        return None;
    }
    // A comment after it is part of the value, which then is none that counts.
    let (name, value) = line.split_once('=')?;
    Some((name.trim(), value.trim()))
}

/// The same as Prettier makes of them.
fn prettier_options(properties: BTreeMap<String, String>) -> Options {
    /// Prettier's `Infinity`, which JSON doesn't have.
    const ENDLESS: u32 = 1_000_000_000;
    let get = |name: &str| properties.get(name).map(String::as_str);
    let number = |text: Option<&str>| text?.parse::<u32>().ok().filter(|number| *number > 0);
    let is_tab = get("indent_style") == Some("tab");
    let size = get("indent_size").or(is_tab.then_some("tab"));
    let tab = get("tab_width").or(size.filter(|size| *size != "tab"));
    let size = if size == Some("tab") {
        tab.or(size)
    } else {
        size
    };
    let mut options = Options::new();
    let mut set = |name: &str, value: Value| drop(options.insert(name.to_string(), value));
    let uses_tabs = match get("indent_style") {
        Some("space") => Some(false),
        style => (style == Some("tab") || size == Some("tab")).then_some(true),
    };
    if let Some(uses_tabs) = uses_tabs {
        set("useTabs", uses_tabs.into());
    }
    let own = number(size).filter(|_| uses_tabs == Some(false));
    if let Some(width) = own.or(number(tab)) {
        set("tabWidth", width.into());
    }
    match get("max_line_length") {
        Some("off") => set("printWidth", ENDLESS.into()),
        length => {
            if let Some(length) = number(length) {
                set("printWidth", length.into());
            }
        }
    }
    if let Some(quotes @ ("single" | "double")) = get("quote_type") {
        set("singleQuote", (quotes == "single").into());
    }
    if let Some(end @ ("lf" | "crlf" | "cr")) = get("end_of_line") {
        set("endOfLine", end.into());
    }
    options
}

/// A glob as a regular expression for whole paths. `None` for one with more to it than
/// most have, as tools don't agree on those.
fn pattern(glob: &str, ignores_case: bool) -> Option<Regex> {
    glob_with(glob, ignores_case, "[^/]*")
}

/// The same, with what `**` is as a part of a name.
fn glob_with(glob: &str, ignores_case: bool, stars: &str) -> Option<Regex> {
    let mut regex = String::from("^");
    let mut braces = 0;
    let mut rest = glob;
    while let Some(ch) = rest.chars().next() {
        let after = &rest[ch.len_utf8()..];
        if after.starts_with('(') && "?*+@!".contains(ch) {
            return None;
        }
        rest = after;
        match ch {
            '*' if after.starts_with('*') => {
                let before = glob[..glob.len() - after.len() - 1].chars().next_back();
                rest = after.trim_start_matches('*');
                let starts = |ch| ch == '/' || braces > 0 && "{,".contains(ch);
                let ends = |ch| braces > 0 && ",}".contains(ch);
                match rest.chars().next() {
                    _ if !before.is_none_or(starts) => regex += stars,
                    Some('/') => {
                        rest = &rest[1..];
                        regex += "(?:.*/)?";
                    }
                    next if next.is_none_or(ends) => regex += ".*",
                    _ => regex += stars,
                }
            }
            '*' => regex += "[^/]*",
            '?' => regex += "[^/]",
            '[' => {
                let end = after.find(']').filter(|end| *end > 0)?;
                let (set, name) = after.split_at(end);
                let (is_not, set) = match set.strip_prefix(['!', '^']) {
                    Some(set) => ("^/", set),
                    None => ("", set),
                };
                let is_plain = |ch: char| ch.is_alphanumeric() || "-_. ".contains(ch);
                if set.is_empty() || !set.chars().all(is_plain) {
                    return None;
                }
                regex += &format!("[{is_not}{set}]");
                rest = &name[1..];
            }
            '{' => {
                // Alone, or with numbers, it means other things.
                let inside = &after[..after.find('}')?];
                if !inside.contains(',') || inside.contains("..") {
                    return None;
                }
                braces += 1;
                regex += "(?:";
            }
            '}' if braces > 0 => {
                braces -= 1;
                regex.push(')');
            }
            ',' if braces > 0 => regex.push('|'),
            '\\' => {
                let next = after.chars().next()?;
                regex += &regex::escape(&next.to_string());
                rest = &after[next.len_utf8()..];
            }
            ch => regex += &regex::escape(&ch.to_string()),
        }
    }
    regex.push('$');
    let regex = (braces == 0).then_some(regex)?;
    let mut regex = RegexBuilder::new(&regex);
    regex.case_insensitive(ignores_case).build().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_are_as_they_are_elsewhere() {
        let has = |glob: &str, path: &str| pattern(glob, false).unwrap().is_match(path);
        for (glob, path) in [
            ("*.md", "a.md"),
            ("*.md", ".a.md"),
            ("*.{md,mdx}", "a.mdx"),
            ("**/*.md", "a.md"),
            ("**/*.md", "b/c/a.md"),
            ("b/**/*.md", "b/a.md"),
            ("b/**", "b/c/a.md"),
            ("b/a**", "b/a.md"),
            ("b/**.md", "b/a.md"),
            ("{b/**,c}", "b/c/a.md"),
            ("{**/a.md,b}", "a.md"),
            ("[ab]?.md", "bc.md"),
            ("{src/{a,b},c}/d", "src/b/d"),
            ("a\\*", "a*"),
        ] {
            assert!(has(glob, path), "{glob} {path}");
        }
        for (glob, path) in [
            ("*.md", "b/a.md"),
            ("*.md", "a.mdx"),
            ("b/*.md", "b/c/a.md"),
            ("b/c**", "b/c/a.md"),
            ("b/**.md", "b/c/a.md"),
            ("b/**c/a.md", "b/d/c/a.md"),
            ("[!a].md", "a.md"),
            ("a.md", "aXmd"),
        ] {
            assert!(!has(glob, path), "{glob} {path}");
        }
        let any = glob_with("b/**.md", false, ".*").unwrap();
        assert!(any.is_match("b/c/a.md"));
        for glob in ["!(a).md", "{a}.md", "{1..3}.md", "[a.md", "{a,b"] {
            assert!(pattern(glob, false).is_none(), "{glob}");
        }
    }

    #[test]
    fn editor_configs_are_read_as_prettier_reads_them() {
        let read = |source: &str| {
            let properties = source.lines().filter_map(property);
            let properties = properties.map(|(name, value)| (name.into(), value.into()));
            Value::Object(prettier_options(properties.collect()))
        };
        let json = |source: &str| serde_json::from_str::<Value>(source).unwrap();
        for (source, options) in [
            ("indent_style = tab", r#"{"useTabs":true}"#),
            (
                "indent_style = tab\ntab_width = 8",
                r#"{"useTabs":true,"tabWidth":8}"#,
            ),
            (
                "indent_style = space\nindent_size = 4",
                r#"{"useTabs":false,"tabWidth":4}"#,
            ),
            ("indent_size = 3", r#"{"tabWidth":3}"#),
            ("max_line_length = off", r#"{"printWidth":1000000000}"#),
            ("max_line_length = 90", r#"{"printWidth":90}"#),
            ("max_line_length = 90 # wide", "{}"),
            (
                "end_of_line = crlf\ncharset = utf-8",
                r#"{"endOfLine":"crlf"}"#,
            ),
            ("quote_type = single", r#"{"singleQuote":true}"#),
        ] {
            assert_eq!(read(source), json(options), "{source}");
        }
    }
}
