//! Bodies as Hugo, Jekyll, Eleventy and Astro sites have them. Editing any part
//! of one leaves the rest exactly as it was.

use posto_richtext::document::LoadedBody;
use posto_richtext::markdown::{round_trip, BodySyntax};
use posto_richtext::state::{EditorConfig, EditorState};

const FILES: &[(&str, &str)] = &[
    ("hugo-guide.md", include_str!("corpus/hugo-guide.md")),
    ("jekyll-post.md", include_str!("corpus/jekyll-post.md")),
    ("eleventy-page.md", include_str!("corpus/eleventy-page.md")),
    ("astro-post.md", include_str!("corpus/astro-post.md")),
    ("astro-page.mdx", include_str!("corpus/astro-page.mdx")),
];

/// The part of `after` that isn't in `before`, if that's all that changed.
fn added<'a>(before: &str, after: &'a str) -> Option<&'a str> {
    let length = after.len().checked_sub(before.len())?;
    let same = |(a, b): &(u8, u8)| a == b;
    let start = before.bytes().zip(after.bytes()).take_while(same).count();
    (before.as_bytes()[start..] == after.as_bytes()[start + length..])
        .then(|| &after[start..start + length])
}

/// Opens the body and types an `X` after the first letter of each text in it.
fn edits(name: &str, body: &str) -> Vec<(String, String)> {
    let syntax = &BodySyntax::for_path(name);
    let doc = LoadedBody::load(body, syntax).doc;
    let mut places = Vec::new();
    doc.nodes_between(0, doc.content_size(), |node, at, _, _| {
        let text = node.text.as_deref().unwrap_or("");
        let word = |ch: char| ch.is_alphabetic();
        if let Some((index, ch)) = text.char_indices().find(|(_, ch)| word(*ch)) {
            places.push((at + index + ch.len_utf8(), text.to_string()));
        }
        true
    });
    let edit = |(at, text): (usize, String)| {
        let mut loaded = LoadedBody::load(body, syntax);
        let config = EditorConfig {
            syntax: syntax.clone(),
            ..EditorConfig::default()
        };
        let state = EditorState::new(loaded.doc.clone(), config);
        let mut tr = state.tr();
        tr.insert_text("X", Some((at, at))).unwrap();
        let state = state.apply(tr);
        (text, loaded.compose(&state.doc))
    };
    places.into_iter().map(edit).collect()
}

#[test]
fn nothing_changes_without_an_edit() {
    for (name, body) in FILES {
        let mut loaded = LoadedBody::load(body, &BodySyntax::for_path(name));
        let doc = loaded.doc.clone();
        assert_eq!(loaded.compose(&doc), *body, "{name}");
    }
}

#[test]
fn an_edit_changes_nothing_else() {
    for (name, body) in FILES {
        let edits = edits(name, body);
        assert!(edits.len() > 10, "{name}");
        for (text, saved) in edits {
            // A reference's name can be its text, and an address too. Then one
            // can't change without the other.
            if ["the guide", "g", "https://", "www."]
                .iter()
                .any(|own| text == *own || own.len() > 3 && text.starts_with(own))
            {
                continue;
            }
            assert_eq!(added(body, &saved), Some("X"), "{name}, {text:?}:\n{saved}");
        }
    }
}

#[test]
fn line_endings_stay() {
    for (name, body) in FILES {
        let body = body.replace('\n', "\r\n");
        for (_, saved) in edits(name, &body) {
            assert!(!saved.replace("\r\n", "").contains('\n'), "{name}");
        }
    }
}

/// Even written anew, they say the same.
#[test]
fn nothing_is_lost() {
    for (name, body) in FILES {
        let syntax = &BodySyntax::for_path(name);
        assert_eq!(LoadedBody::load(body, syntax).loss(), None, "{name}");
        let report = round_trip(body, syntax);
        assert!(!report.loses_content, "{name}: {:?}", report.reasons);
    }
}
