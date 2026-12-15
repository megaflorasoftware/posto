//! picomatch's guard against catastrophic backtracking in repeated
//! extglobs (`+(…)` and `*(…)`): `analyzeRepeatedExtglob` and its helpers
//! in `lib/parse.js`. Risky bodies are matched literally, or with a
//! simpler equivalent, instead of as nested quantifiers.

use super::chars::escape_regex;

pub struct Analysis {
    pub risky: bool,
    pub safe_output: Option<String>,
}

/// `analyzeRepeatedExtglob(body, opts)` with the default
/// `maxExtglobRecursion` of 0.
pub fn analyze_repeated(body: &str) -> Analysis {
    const MAX: usize = 0;
    let branches: Vec<String> = split_top_level(body)
        .iter()
        .map(|branch| js_trim(branch).to_owned())
        .collect();

    if branches.len() > 1
        && (branches.iter().any(String::is_empty)
            || branches
                .iter()
                .any(|branch| branch.chars().all(|c| c == '*' || c == '?'))
            || has_repeated_char_prefix_overlap(&branches))
    {
        return Analysis {
            risky: true,
            safe_output: None,
        };
    }

    for branch in &branches {
        if let Some(safe_output) = star_extglob_sequence_output(branch) {
            return Analysis {
                risky: true,
                safe_output: Some(safe_output),
            };
        }
        if repeated_extglob_recursion(branch) > MAX {
            return Analysis {
                risky: true,
                safe_output: None,
            };
        }
    }

    Analysis {
        risky: false,
        safe_output: None,
    }
}

/// `String.prototype.trim`, which also strips the byte order mark that
/// Rust's `trim` keeps.
fn js_trim(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}')
}

/// Splits on `|` outside brackets, parentheses and double quotes.
fn split_top_level(input: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut bracket = 0usize;
    let mut paren = 0usize;
    let mut quoted = false;
    let mut value = String::new();
    let mut escaped = false;

    for ch in input.chars() {
        if escaped {
            value.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' {
            value.push(ch);
            escaped = true;
            continue;
        }
        if ch == '"' {
            quoted = !quoted;
            value.push(ch);
            continue;
        }
        if !quoted {
            if ch == '[' {
                bracket += 1;
            } else if ch == ']' && bracket > 0 {
                bracket -= 1;
            } else if bracket == 0 {
                if ch == '(' {
                    paren += 1;
                } else if ch == ')' && paren > 0 {
                    paren -= 1;
                } else if ch == '|' && paren == 0 {
                    parts.push(std::mem::take(&mut value));
                    continue;
                }
            }
        }
        value.push(ch);
    }

    parts.push(value);
    parts
}

fn is_plain_branch(branch: &str) -> bool {
    let mut escaped = false;
    for ch in branch.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if "?*+@!()[]{}".contains(ch) {
            return false;
        }
    }
    true
}

/// `normalizeSimpleBranch`: unwraps `@(…)` and unescapes, or `None` for a
/// branch with glob syntax left in it.
fn normalize_simple_branch(branch: &str) -> Option<String> {
    let mut value = js_trim(branch).to_owned();
    loop {
        let unwrapped = value
            .strip_prefix("@(")
            .and_then(|rest| rest.strip_suffix(')'))
            .filter(|inner| !inner.is_empty() && !inner.chars().any(|c| "\\()[]{}|".contains(c)));
        match unwrapped {
            Some(inner) => value = inner.to_owned(),
            None => break,
        }
    }
    if !is_plain_branch(&value) {
        return None;
    }
    // `value.replace(/\\(.)/g, '$1')`; `.` doesn't match line breaks.
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(&next) = chars.peek() {
                if !matches!(next, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                    out.push(next);
                    chars.next();
                    continue;
                }
            }
        }
        out.push(c);
    }
    Some(out)
}

fn has_repeated_char_prefix_overlap(branches: &[String]) -> bool {
    let values: Vec<String> = branches
        .iter()
        .filter_map(|branch| normalize_simple_branch(branch))
        .filter(|value| !value.is_empty())
        .collect();

    for (i, a) in values.iter().enumerate() {
        for b in &values[i + 1..] {
            let Some(first) = a.chars().next() else {
                continue;
            };
            if !a.chars().all(|c| c == first) || !b.chars().all(|c| c == first) {
                continue;
            }
            if a == b || a.starts_with(b.as_str()) || b.starts_with(a.as_str()) {
                return true;
            }
        }
    }
    false
}

struct RepeatedExtglob {
    kind: char,
    body: String,
    /// Index of the closing parenthesis, in chars.
    end: usize,
}

/// `parseRepeatedExtglob`: reads a leading `+(…)` or `*(…)`.
fn parse_repeated_extglob(pattern: &[char], require_end: bool) -> Option<RepeatedExtglob> {
    let kind = *pattern.first()?;
    if (kind != '+' && kind != '*') || pattern.get(1) != Some(&'(') {
        return None;
    }

    let mut bracket = 0usize;
    let mut paren = 0isize;
    let mut quoted = false;
    let mut escaped = false;

    for (i, &ch) in pattern.iter().enumerate().skip(1) {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' {
            quoted = !quoted;
            continue;
        }
        if quoted {
            continue;
        }
        if ch == '[' {
            bracket += 1;
            continue;
        }
        if ch == ']' && bracket > 0 {
            bracket -= 1;
            continue;
        }
        if bracket > 0 {
            continue;
        }
        if ch == '(' {
            paren += 1;
            continue;
        }
        if ch == ')' {
            paren -= 1;
            if paren == 0 {
                if require_end && i != pattern.len() - 1 {
                    return None;
                }
                return Some(RepeatedExtglob {
                    kind,
                    body: pattern[2..i].iter().collect(),
                    end: i,
                });
            }
        }
    }
    None
}

/// `getStarExtglobSequenceOutput`: `*(a)*(b)` and the like, which can be
/// matched as a plain repeated character class.
fn star_extglob_sequence_output(pattern: &str) -> Option<String> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut index = 0;
    let mut found = Vec::new();

    while index < chars.len() {
        let matched = parse_repeated_extglob(&chars[index..], false)?;
        if matched.kind != '*' {
            return None;
        }
        let branches = split_top_level(&matched.body);
        if branches.len() != 1 {
            return None;
        }
        let branch = normalize_simple_branch(js_trim(&branches[0]))?;
        if branch.chars().count() != 1 {
            return None;
        }
        found.push(branch);
        index += matched.end + 1;
    }

    if found.is_empty() {
        return None;
    }
    let source = if found.len() == 1 {
        escape_regex(&found[0])
    } else {
        let escaped: String = found.iter().map(|ch| escape_regex(ch)).collect();
        format!("[{escaped}]")
    };
    Some(format!("{source}*"))
}

fn repeated_extglob_recursion(pattern: &str) -> usize {
    let mut depth = 0;
    let mut value: Vec<char> = js_trim(pattern).chars().collect();
    while let Some(matched) = parse_repeated_extglob(&value, true) {
        depth += 1;
        value = js_trim(&matched.body).chars().collect();
    }
    depth
}
