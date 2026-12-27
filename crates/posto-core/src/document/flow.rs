//! Comma-separated entries between brackets: JSON arrays and objects, TOML
//! arrays and inline tables. Entries move as text. White space belongs to a
//! position, and a comment to the entry it follows or stands above.

use std::ops::Range;

/// Where a list and its entries are in the text.
pub(super) struct Flow {
    /// Between the brackets.
    pub inside: Range<usize>,
    pub entries: Vec<Range<usize>>,
}

pub(super) struct Entry {
    text: String,
    /// The space before it, when that has comments of its own.
    lead: Option<String>,
    /// A comment after it, on its line.
    tail: String,
}

impl Entry {
    pub fn new(text: String) -> Self {
        Self {
            text,
            lead: None,
            tail: String::new(),
        }
    }
}

/// The space inside the brackets of a list that was empty.
pub(super) struct Padding {
    pub lead: String,
    pub end: String,
}

/// The text between two entries without its comma, and whether it had one.
fn without_comma(gap: &str) -> (String, bool) {
    let mut comment = false;
    for (at, c) in gap.char_indices() {
        match c {
            '#' => comment = true,
            '\n' => comment = false,
            ',' if !comment => return (format!("{}{}", &gap[..at], &gap[at + 1..]), true),
            _ => {}
        }
    }
    (gap.to_string(), false)
}

/// Splits off a comment on the first line.
fn split_comment(gap: &str) -> (&str, &str) {
    let line = gap.find('\n').unwrap_or(gap.len());
    let line = line - usize::from(gap[..line].ends_with('\r'));
    if gap[..line].contains('#') {
        gap.split_at(line)
    } else {
        ("", gap)
    }
}

/// The whole text after `edit` changed the list's entries.
pub(super) fn edit(
    text: &str,
    flow: &Flow,
    padding: &Padding,
    newline: &str,
    edit: impl FnOnce(&mut Vec<Entry>),
) -> String {
    let count = flow.entries.len();
    let mut leads: Vec<String> = Vec::new();
    let mut entries: Vec<Entry> = Vec::new();
    let first = flow.entries.first().map_or(flow.inside.end, |e| e.start);
    let (head, space) = split_comment(&text[flow.inside.start..first]);
    let mut space = space.to_string();
    let mut trailing_comma = false;
    for (index, range) in flow.entries.iter().enumerate() {
        leads.push(space.clone());
        let next = flow
            .entries
            .get(index + 1)
            .map_or(flow.inside.end, |next| next.start);
        let (gap, comma) = without_comma(&text[range.end..next]);
        if index + 1 == count {
            trailing_comma = comma;
        }
        let lead = space.contains('#').then(|| space.clone());
        let (tail, after) = split_comment(&gap);
        entries.push(Entry {
            text: text[range.clone()].to_string(),
            lead,
            tail: tail.to_string(),
        });
        space = after.to_string();
    }
    let mut end = space;
    // White space a new entry can take.
    let plain = |lead: &String| !lead.contains('#');
    let next_lead = match leads.as_slice() {
        [] => padding.lead.clone(),
        [only] if plain(only) && !only.contains('\n') => " ".to_string(),
        all => all
            .iter()
            .rfind(|lead| plain(lead))
            .cloned()
            .unwrap_or_else(|| {
                let last = &all[all.len() - 1];
                format!(
                    "{newline}{}",
                    &last[last.rfind('\n').map_or(0, |at| at + 1)..]
                )
            }),
    };
    let was_empty = entries.is_empty();
    edit(&mut entries);
    if entries.is_empty() {
        if !end.contains('#') && head.is_empty() {
            end.clear();
        }
    } else if was_empty && !end.contains('#') {
        end.clone_from(&padding.end);
    }

    let mut out = text[..flow.inside.start].to_string();
    out.push_str(head);
    let mut after_comment = !head.is_empty();
    let push_space = |out: &mut String, space: &str, after_comment: bool| {
        if after_comment
            && !space
                .trim_start_matches([' ', '\t', '\r'])
                .starts_with('\n')
        {
            out.push_str(newline);
        }
        out.push_str(space);
    };
    let count = entries.len();
    for (index, entry) in entries.into_iter().enumerate() {
        let positional = leads.get(index).filter(|lead| plain(lead));
        let lead = entry.lead.as_ref().or(positional).unwrap_or(&next_lead);
        push_space(&mut out, lead, after_comment);
        out.push_str(&entry.text);
        if index + 1 < count || trailing_comma {
            out.push(',');
        }
        out.push_str(&entry.tail);
        after_comment = !entry.tail.is_empty();
    }
    push_space(&mut out, &end, after_comment);
    out.push_str(&text[flow.inside.end..]);
    out
}
