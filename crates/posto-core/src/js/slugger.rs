//! github-slugger 2.0.0's stateless `slug(value)`.

use super::slugger_table::STRIPPED;

/// Lowercases, drops everything github-slugger's regex matches
/// (punctuation, symbols, most emoji), and turns spaces into hyphens.
pub fn slug(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|&c| !is_stripped(c))
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

fn is_stripped(c: char) -> bool {
    let code = c as u32;
    STRIPPED
        .binary_search_by(|&(start, end)| {
            if end < code {
                std::cmp::Ordering::Less
            } else if start > code {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}
