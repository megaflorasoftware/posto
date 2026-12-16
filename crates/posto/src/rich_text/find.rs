//! The matches of a search, kept in step with the document.

use posto_richtext::model::Node;
use posto_richtext::search::{self, SearchOptions};
use std::ops::Range;

#[derive(Default)]
pub struct Find {
    query: String,
    pub matches: Vec<Range<usize>>,
    /// The match in view.
    pub current: Option<usize>,
}

impl Find {
    /// Looks for `query`, starting with the first match that ends after `from`.
    pub fn new(query: &str, doc: &Node, from: usize) -> Self {
        let mut find = Self {
            query: query.to_string(),
            ..Self::default()
        };
        find.search(doc, from);
        find
    }

    /// Looks again in a document that changed.
    pub fn refresh(&mut self, doc: &Node) {
        let from = self.position().unwrap_or(0);
        self.search(doc, from);
    }

    fn search(&mut self, doc: &Node, from: usize) {
        self.matches = search::find(doc, &self.query, SearchOptions::default())
            .into_iter()
            .map(|(from, to)| from..to)
            .collect();
        let next = self.matches.iter().position(|found| found.end > from);
        self.current = next.or_else(|| (!self.matches.is_empty()).then_some(0));
    }

    /// Goes to the next match or the one before, around the document's ends.
    pub fn step(&mut self, forward: bool) {
        let count = self.matches.len();
        self.current = self.current.filter(|_| count > 0).map(|current| {
            let step = if forward { 1 } else { count - 1 };
            (current + step) % count
        });
    }

    pub fn current_match(&self) -> Option<Range<usize>> {
        self.matches.get(self.current?).cloned()
    }

    pub fn position(&self) -> Option<usize> {
        Some(self.current_match()?.start)
    }
}

#[cfg(test)]
mod tests {
    use super::Find;
    use posto_richtext::document::LoadedBody;
    use posto_richtext::markdown::MarkdownOptions;

    fn load(body: &str) -> LoadedBody {
        LoadedBody::load(body, MarkdownOptions::for_path("a.md"))
    }

    #[test]
    fn steps_around_the_document() {
        let body = load("one two\n\nONE\n\nthree one");
        let mut find = Find::new("one", &body.doc, 0);
        assert_eq!((find.matches.len(), find.current), (3, Some(0)));
        find.step(false);
        assert_eq!(find.current, Some(2));
        find.step(true);
        assert_eq!(find.current, Some(0));
    }

    #[test]
    fn starts_at_the_caret_and_wraps() {
        let body = load("one\n\none");
        let second = Find::new("one", &body.doc, 4);
        assert_eq!(second.current, Some(1));
        let past = Find::new("one", &body.doc, body.doc.node_size());
        assert_eq!(past.current, Some(0));
    }

    #[test]
    fn follows_edits() {
        let mut find = Find::new("one", &load("one\n\none").doc, 0);
        find.refresh(&load("two").doc);
        assert_eq!((find.matches.len(), find.current), (0, None));
        find.step(true);
        assert_eq!(find.current, None);
    }
}
