//! What the editor's pane has shown, to go back and forward through.

use posto_core::FileEntry;
use posto_engine::file_paths::{move_entry, moved_path};
use std::time::{Duration, Instant};

/// A file of a library that was shown for less than this was on the way to
/// another, as with the arrow keys, and isn't worth going back to.
const PASSING: Duration = Duration::from_secs(1);

/// Something the pane can show.
#[derive(Clone, Debug)]
// There are only as many as the user went to.
#[allow(clippy::large_enum_variant)]
pub enum Place {
    File(FileEntry),
    Library {
        /// Which of the site's libraries.
        library: String,
        /// The file shown of it, once there is one.
        file: Option<String>,
    },
}

impl PartialEq for Place {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            // The rest of a file's entry changes with what's in it.
            (Self::File(one), Self::File(two)) => one.is_same(two),
            (
                Self::Library { library, file },
                Self::Library {
                    library: other_library,
                    file: other_file,
                },
            ) => library == other_library && file == other_file,
            _ => false,
        }
    }
}

/// Everything since the pane was last closed. A place is a few names, so there
/// is no need for a limit.
#[derive(Default)]
pub struct History {
    back: Vec<Place>,
    now: Option<Place>,
    /// The next one last.
    forward: Vec<Place>,
    /// When the pane came to where it is, unless that was by going back or
    /// forward.
    since: Option<Instant>,
}

impl History {
    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// Notes what the pane shows now.
    pub fn visit(&mut self, place: Place, now: Instant) {
        if self.now.as_ref() == Some(&place) {
            return;
        }
        let passed = self.since.is_some_and(|since| now - since < PASSING);
        let replaces = match (&self.now, &place) {
            (
                Some(Place::Library { library, file }),
                Place::Library {
                    library: next_library,
                    ..
                },
            ) => library == next_library && (file.is_none() || passed),
            _ => false,
        };
        let before = self.now.replace(place);
        self.back.extend(before.filter(|_| !replaces));
        self.forward.clear();
        self.since = Some(now);
        self.tidy();
    }

    /// Goes to the place before, for the pane to show.
    pub fn go_back(&mut self) -> Option<Place> {
        let place = self.back.pop()?;
        self.forward.extend(self.now.replace(place.clone()));
        self.since = None;
        Some(place)
    }

    pub fn go_forward(&mut self) -> Option<Place> {
        let place = self.forward.pop()?;
        self.back.extend(self.now.replace(place.clone()));
        self.since = None;
        Some(place)
    }

    /// Forgets a place that's gone.
    pub fn remove(&mut self, gone: &Place) {
        self.back.retain(|place| place != gone);
        self.forward.retain(|place| place != gone);
        self.now.take_if(|place| place == gone);
        self.tidy();
    }

    /// The entry shown now was edited, or is elsewhere in its file.
    pub fn entry_changed(&mut self, entry: &FileEntry) {
        if let Some(Place::File(file)) = &mut self.now {
            if file.path == entry.path && file.data_entry.is_some() {
                *file = entry.clone();
            }
        }
    }

    /// Notes what the pane still shows, as it couldn't go elsewhere.
    pub fn stay(&mut self, place: Option<Place>) {
        self.now = place;
        self.tidy();
    }

    /// Keeps to a file that has another path now, or those in a folder that
    /// does.
    pub fn moved(&mut self, from: &str, to: &str) {
        for place in self.places() {
            match place {
                Place::File(file) => {
                    move_entry(file, from, to);
                }
                Place::Library { file, .. } => {
                    let moved = file.as_deref().and_then(|file| moved_path(file, from, to));
                    *file = moved.or_else(|| file.take());
                }
            }
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    fn places(&mut self) -> impl Iterator<Item = &mut Place> {
        let others = self.back.iter_mut().chain(&mut self.forward);
        others.chain(&mut self.now)
    }

    /// Going somewhere always leads to another place.
    fn tidy(&mut self) {
        self.back.dedup();
        self.forward.dedup();
        if self.now.is_some() {
            self.back.pop_if(|place| Some(&*place) == self.now.as_ref());
            self.forward
                .pop_if(|place| Some(&*place) == self.now.as_ref());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> Place {
        Place::File(FileEntry {
            name: name.to_string(),
            path: format!("/site/{name}"),
            ..FileEntry::default()
        })
    }

    fn image(name: &str) -> Place {
        Place::Library {
            library: "media".into(),
            file: (!name.is_empty()).then(|| name.to_string()),
        }
    }

    /// One that was at each of these for a while.
    fn history(places: &[Place]) -> (History, Instant) {
        let mut history = History::default();
        let mut now = Instant::now();
        for place in places {
            now += PASSING * 2;
            history.visit(place.clone(), now);
        }
        (history, now + PASSING * 2)
    }

    #[test]
    fn follows_every_file_in_a_folder() {
        let (mut history, _) = history(&[file("trip/a"), file("trips/a"), file("trip/b")]);
        history.moved("/site/trip", "/site/tour");
        assert_eq!(history.go_back(), Some(file("trips/a")));
        assert_eq!(history.go_back(), Some(file("tour/a")));
        assert_eq!(history.go_forward(), Some(file("trips/a")));
        assert_eq!(history.go_forward(), Some(file("tour/b")));
    }

    #[test]
    fn goes_back_and_forward() {
        let (mut history, now) = history(&[file("a"), image("x"), file("b")]);
        assert!(!history.can_go_forward());
        assert_eq!(history.go_back(), Some(image("x")));
        // What it then shows is where it already is.
        history.visit(image("x"), now);
        assert_eq!(history.go_back(), Some(file("a")));
        assert_eq!(history.go_back(), None);
        assert_eq!(history.go_forward(), Some(image("x")));
        // From here on it's another way.
        history.visit(file("c"), now);
        assert!(!history.can_go_forward());
        assert_eq!(history.go_back(), Some(image("x")));
    }

    #[test]
    fn leaves_out_what_was_only_passed() {
        let (mut history, now) = history(&[file("a"), image("")]);
        let soon = PASSING / 4;
        history.visit(image("x"), now);
        history.visit(image("y"), now + soon);
        history.visit(image("z"), now + soon * 2);
        assert_eq!(history.go_back(), Some(file("a")));
        assert_eq!(history.go_forward(), Some(image("z")));
        // Come back to, it stays however short that was.
        history.visit(image("y"), now + soon * 3);
        assert_eq!(history.go_back(), Some(image("z")));
    }

    #[test]
    fn files_are_kept_however_short_they_showed() {
        let mut history = History::default();
        let now = Instant::now();
        for place in [file("a"), file("b"), image("x"), file("c")] {
            history.visit(place, now);
        }
        assert_eq!(history.go_back(), Some(image("x")));
        assert_eq!(history.go_back(), Some(file("b")));
        assert_eq!(history.go_back(), Some(file("a")));
    }

    #[test]
    fn forgets_what_is_gone() {
        let (mut history, _) = history(&[file("a"), file("b"), file("a"), file("b")]);
        history.remove(&file("b"));
        // The pane shows nothing now, and both of the others are the same.
        assert_eq!(history.go_back(), Some(file("a")));
        assert!(!history.can_go_back() && !history.can_go_forward());
    }

    #[test]
    fn stays_where_it_was_when_a_file_will_not_open() {
        let (mut history, _) = history(&[file("a"), file("b"), file("c")]);
        assert_eq!(history.go_back(), Some(file("b")));
        history.remove(&file("b"));
        history.stay(Some(file("c")));
        assert!(!history.can_go_forward());
        assert_eq!(history.go_back(), Some(file("a")));
    }

    #[test]
    fn keeps_to_what_is_renamed() {
        let (mut history, _) = history(&[file("a"), image("x"), file("b")]);
        history.moved("/site/a", "/site/z");
        history.moved("x", "y");
        assert_eq!(history.go_back(), Some(image("y")));
        assert_eq!(history.go_back(), Some(file("z")));
    }

    #[test]
    fn keeps_to_what_a_moved_folder_has() {
        let (mut history, _) = history(&[image("/a/x"), image("/ab/x"), file("b")]);
        history.moved("/a", "/c/a");
        assert_eq!(history.go_back(), Some(image("/ab/x")));
        assert_eq!(history.go_back(), Some(image("/c/a/x")));
    }

    #[test]
    fn keeps_to_an_entry_that_moves_in_its_file() {
        let entry = |id: &str, index: usize| {
            FileEntry {
            path: "/site/people.json".into(),
            key: Some(format!("/site/people.json#people:{index}")),
            data_entry: serde_json::from_value(serde_json::json!({
                "collection": "people", "id": id, "path": [index], "format": "json",
                "identity": {"positional": false, "id": id, "content": "0", "shared": false, "list": "0"}
            }))
            .expect("an entry"),
            ..FileEntry::default()
        }
        };
        let (mut history, now) = history(&[file("a"), Place::File(entry("bob", 1))]);
        // Its place is another's now.
        history.entry_changed(&entry("bob", 0));
        history.visit(Place::File(entry("cy", 1)), now);
        assert_eq!(history.go_back(), Some(Place::File(entry("bob", 0))));
        assert_eq!(history.go_back(), Some(file("a")));
    }

    #[test]
    fn starts_over() {
        let (mut history, now) = history(&[file("a"), file("b")]);
        history.clear();
        history.visit(file("b"), now);
        assert!(!history.can_go_back() && !history.can_go_forward());
    }
}
