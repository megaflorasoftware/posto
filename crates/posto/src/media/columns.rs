//! A library's folders side by side, as in the Finder: each column has what's
//! in the folder chosen in the one before it.

use super::browser::MediaItem;
use super::grid::edge_scroll;
use super::index::FolderListing;
use gpui_kit::{point, px, Bounds, Pixels, Point, ScrollStrategy, UniformListScrollHandle};
use posto_engine::media::image_library_assets::LibrarySnapshot;
use posto_engine::media::media_browser::{file_media_view, library_view};
use posto_engine::media::media_manage::original_library_filename;
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

pub const ROW_HEIGHT: Pixels = px(28.);
pub const LIST_PADDING: Pixels = px(6.);

/// What was last read of the library or folder.
#[derive(Clone)]
pub enum Listing {
    Library(Arc<LibrarySnapshot>),
    Folder(Arc<FolderListing>),
}

impl Listing {
    pub fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Library(one), Self::Library(two)) => Arc::ptr_eq(one, two),
            (Self::Folder(one), Self::Folder(two)) => Arc::ptr_eq(one, two),
            _ => false,
        }
    }

    pub fn loading(&self) -> bool {
        match self {
            Self::Library(library) => library.loading,
            Self::Folder(folder) => !folder.loaded,
        }
    }

    pub fn error(&self) -> Option<&String> {
        match self {
            Self::Library(library) => library.error.as_ref(),
            Self::Folder(folder) => folder.error.as_ref(),
        }
    }

    /// A folder's folders, by name and path from the top, and its files.
    fn inside(&self, root: &str, directory: &str) -> (Vec<(String, String)>, Vec<Entry>) {
        let (folders, entries) = match self {
            Self::Library(library) => {
                let view = library_view(root, directory, &library.directories, &library.assets);
                let entries = view.assets.into_iter().map(|card| Entry {
                    name: match card.asset.image_path {
                        Some(_) => original_library_filename(&card.asset),
                        None => card.name,
                    },
                    preview: card.preview,
                    problems: card.problems,
                    item: MediaItem::Asset(card.asset),
                });
                (view.folders, entries.collect())
            }
            Self::Folder(folder) => {
                let view = file_media_view(root, directory, &folder.directories, &folder.files);
                let entries = view.files.into_iter().map(|file| Entry {
                    name: file.name.clone(),
                    preview: Some(file.path.clone()),
                    problems: None,
                    item: MediaItem::File(file),
                });
                (view.folders, entries.collect())
            }
        };
        let folders = folders
            .into_iter()
            .map(|folder| (folder.name, folder.directory));
        (folders.collect(), entries)
    }

    /// The first file that fits, and the folder it's in: files before folders,
    /// as far down as it takes.
    pub fn find(&self, root: &str, fits: &dyn Fn(&Entry) -> bool) -> Option<(String, Entry)> {
        self.find_in(root, "", fits)
    }

    fn find_in(
        &self,
        root: &str,
        directory: &str,
        fits: &dyn Fn(&Entry) -> bool,
    ) -> Option<(String, Entry)> {
        let (folders, entries) = self.inside(root, directory);
        let here = entries.into_iter().find(|entry| fits(entry));
        here.map(|entry| (directory.to_string(), entry))
            .or_else(|| {
                let mut folders = folders.into_iter();
                folders.find_map(|(_, directory)| self.find_in(root, &directory, fits))
            })
    }
}

/// A file of the library.
#[derive(Clone)]
pub struct Entry {
    pub item: MediaItem,
    pub name: String,
    pub preview: Option<String>,
    /// What's wrong with a library entry that can't be used.
    pub problems: Option<String>,
}

impl Entry {
    /// The file itself, if it's one of the site's.
    pub fn path(&self) -> Option<&str> {
        match &self.item {
            MediaItem::File(file) => Some(&file.path),
            MediaItem::Asset(asset) => asset.image_path.as_deref(),
        }
    }
}

pub enum Row {
    Folder {
        name: String,
        /// Its path from the top.
        directory: String,
    },
    Entry(Box<Entry>),
}

impl Row {
    /// What tells it from the other rows.
    pub fn key(&self) -> &str {
        match self {
            Self::Folder { directory, .. } => directory,
            Self::Entry(entry) => entry.item.id(),
        }
    }
}

pub struct Column {
    /// The folder it shows, by its path from the top.
    pub directory: String,
    pub rows: Rc<Vec<Row>>,
    pub scroll: UniformListScrollHandle,
    /// Where its rows were last drawn.
    pub bounds: Bounds<Pixels>,
}

/// Where files being dragged would go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropTarget {
    pub folder: String,
    /// The folder to open if they're held there.
    pub opens: Option<String>,
}

/// The way to use the arrow keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Up,
    Down,
    /// Into the folder.
    In,
    /// To the folder this is in.
    Out,
    First,
    Last,
}

pub struct Columns {
    /// From the top to the folder that's open. There's always the top.
    all: Vec<Column>,
    /// The row the keyboard is at: a file or a folder.
    at: String,
    /// The rows chosen, all of one column. That's the one the keyboard is at,
    /// unless there are more.
    selected: Vec<String>,
    /// Where a range of them starts.
    anchor: String,
    /// How many there's room for.
    room: usize,
}

impl Columns {
    pub fn new() -> Self {
        Self {
            all: vec![column(String::new(), Vec::new(), &[])],
            at: String::new(),
            selected: Vec::new(),
            anchor: String::new(),
            room: 1,
        }
    }

    pub fn at(&self) -> &str {
        &self.at
    }

    /// Puts the keyboard at a row, and chooses only that.
    pub fn set_at(&mut self, key: String) {
        self.selected = vec![key.clone()];
        self.anchor = key.clone();
        self.at = key;
    }

    pub fn selected(&self) -> &[String] {
        &self.selected
    }

    pub fn is_selected(&self, key: &str) -> bool {
        self.selected.iter().any(|selected| selected == key)
    }

    /// The chosen files, and the chosen folders by their path from the top.
    pub fn chosen(&self) -> (Vec<String>, Vec<String>) {
        let mut files = Vec::new();
        let mut folders = Vec::new();
        for key in &self.selected {
            let row = self
                .find(key)
                .and_then(|(column, row)| self.row(column, row));
            match row {
                Some(Row::Entry(_)) => files.push(key.clone()),
                Some(Row::Folder { .. }) => folders.push(key.clone()),
                None => {}
            }
        }
        (files, folders)
    }

    /// The rows chosen, from the top down.
    pub fn chosen_rows(&self) -> impl Iterator<Item = &Row> {
        let chosen: HashSet<&str> = self.selected.iter().map(String::as_str).collect();
        let at = self.selected.first().and_then(|key| self.find(key));
        let rows = at.map(|(column, _)| self.all[column].rows.iter());
        let rows = rows.into_iter().flatten();
        rows.filter(move |row| chosen.contains(row.key()))
    }

    /// Chooses the rows from where the last choice started to this one. In
    /// another column that starts anew.
    pub fn extend_to(&mut self, listing: &Listing, root: &str, column: usize, row: usize) {
        let anchor = self.find(&self.anchor).filter(|(at, _)| *at == column);
        let Some((_, from)) = anchor else {
            return self.press(listing, root, column, row);
        };
        let rows = self.all[column].rows.clone();
        let Some(to) = rows.get(row) else { return };
        let range = from.min(row)..=from.max(row);
        self.selected = rows[range]
            .iter()
            .map(|row| row.key().to_string())
            .collect();
        self.at = to.key().to_string();
        self.close_after(listing, root, column);
    }

    /// Adds a row to those chosen, or takes it out again. There's always one.
    pub fn toggle(&mut self, listing: &Listing, root: &str, column: usize, row: usize) {
        let same = self.find(&self.anchor).is_some_and(|(at, _)| at == column);
        let Some(key) = self.row(column, row).map(|row| row.key().to_string()) else {
            return;
        };
        if !same {
            return self.press(listing, root, column, row);
        }
        if !self.is_selected(&key) {
            self.selected.push(key.clone());
        } else if self.selected.len() > 1 {
            self.selected.retain(|selected| *selected != key);
        }
        self.at = match self.is_selected(&key) {
            true => key,
            false => self.selected.last().cloned().unwrap_or_default(),
        };
        self.anchor = self.at.clone();
        self.close_after(listing, root, column);
    }

    /// Chooses everything beside the row the keyboard is at.
    pub fn select_all(&mut self, listing: &Listing, root: &str) {
        let column = self
            .find(&self.at)
            .map_or(self.all.len() - 1, |(column, _)| column);
        let rows = self.all[column].rows.clone();
        self.selected = rows.iter().map(|row| row.key().to_string()).collect();
        self.close_after(listing, root, column);
    }

    /// Chooses only the row the keyboard is at. Returns whether there were more.
    pub fn select_one(&mut self) -> bool {
        let more = self.selected.len() > 1;
        self.set_at(self.at.clone());
        more
    }

    /// Several folders can't show what's in them, so none does.
    fn close_after(&mut self, listing: &Listing, root: &str, column: usize) {
        let directory = self.all[column].directory.clone();
        self.go(listing, root, &directory);
    }

    /// Lets go of what isn't there any more. Without any left, the keyboard goes
    /// to `instead`, or to the folder that's open.
    pub fn forget_gone(&mut self, instead: Option<&str>) {
        let gone = |key: &String| self.find(key).is_none();
        let kept = self.selected.iter().filter(|key| !gone(key));
        let kept: Vec<_> = kept.cloned().collect();
        if kept.len() == self.selected.len() {
            return;
        }
        match kept.last() {
            Some(last) if gone(&self.at) => self.at = last.clone(),
            Some(_) => {}
            None => {
                let instead = instead.filter(|key| self.find(key).is_some());
                return self.set_at(instead.unwrap_or(self.open()).to_string());
            }
        }
        self.selected = kept;
        self.anchor = self.at.clone();
    }

    /// The folder that's open, in the last column.
    pub fn open(&self) -> &str {
        self.all.last().map_or("", |column| &column.directory)
    }

    /// Whether the folder is open, or one inside it.
    pub fn leads_to(&self, directory: &str) -> bool {
        self.all.iter().any(|column| column.directory == directory)
    }

    pub fn get(&self, index: usize) -> &Column {
        &self.all[index]
    }

    pub fn set_bounds(&mut self, directory: &str, bounds: Bounds<Pixels>) {
        let mut columns = self.all.iter_mut();
        if let Some(column) = columns.find(|column| column.directory == directory) {
            column.bounds = bounds;
        }
    }

    /// Makes room for so many. Returns whether that's another number.
    pub fn set_room(&mut self, room: usize) -> bool {
        std::mem::replace(&mut self.room, room) != room
    }

    /// Those there's room for, which are the innermost.
    pub fn shown(&self) -> Range<usize> {
        self.all.len().saturating_sub(self.room.max(1))..self.all.len()
    }

    /// The folder above those shown, if there is one.
    pub fn above(&self) -> Option<&str> {
        parent(&self.all[self.shown().start].directory)
    }

    /// Opens a folder, or as much of the way there as there is.
    pub fn go(&mut self, listing: &Listing, root: &str, directory: &str) {
        let before = std::mem::take(&mut self.all);
        self.all.push(read(listing, root, "", &before));
        for (end, _) in directory.match_indices('/').chain([(directory.len(), "")]) {
            let next = &directory[..end];
            let known =
                |row: &Row| matches!(row, Row::Folder { directory, .. } if directory == next);
            if next.is_empty()
                || !self
                    .all
                    .last()
                    .is_some_and(|last| last.rows.iter().any(known))
            {
                break;
            }
            self.all.push(read(listing, root, next, &before));
        }
    }

    /// The column and place of a row.
    pub fn find(&self, key: &str) -> Option<(usize, usize)> {
        self.all.iter().enumerate().find_map(|(index, column)| {
            let row = column.rows.iter().position(|row| row.key() == key)?;
            Some((index, row))
        })
    }

    pub fn row(&self, column: usize, row: usize) -> Option<&Row> {
        self.all.get(column)?.rows.get(row)
    }

    pub fn scroll_to(&self, key: &str) {
        if let Some((column, row)) = self.find(key) {
            let scroll = &self.all[column].scroll;
            scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    /// Has the range of chosen rows reach as far as the keys lead.
    pub fn extend(&mut self, listing: &Listing, root: &str, step: Step) {
        let Some((column, row)) = self.find(&self.at) else {
            return self.step(listing, root, step);
        };
        let last = self.all[column].rows.len().saturating_sub(1);
        let to = match step {
            Step::Up => row.saturating_sub(1),
            Step::Down => (row + 1).min(last),
            Step::First => 0,
            Step::Last => last,
            Step::In | Step::Out => return,
        };
        self.extend_to(listing, root, column, to);
    }

    /// Chooses the row the keys lead to.
    pub fn step(&mut self, listing: &Listing, root: &str, step: Step) {
        let shown = self.shown();
        let at = self
            .find(&self.at)
            .filter(|(column, _)| shown.contains(column));
        // At a folder whose own column is all there's room for, that's where.
        let (column, row) = match at {
            Some((column, row)) => (column, Some(row)),
            None => (self.all.len() - 1, None),
        };
        let count = self.all[column].rows.len();
        let next = match step {
            Step::Down => row.map_or(0, |row| row + 1),
            Step::Up => row.unwrap_or(count).saturating_sub(1),
            Step::First => 0,
            Step::Last => count.saturating_sub(1),
            Step::In => {
                let folder = row.and_then(|row| self.row(column, row));
                let Some(Row::Folder { directory, .. }) = folder else {
                    return;
                };
                let directory = directory.clone();
                self.go(listing, root, &directory);
                return self.choose(listing, root, self.all.len() - 1, 0);
            }
            Step::Out => {
                let directory = self.all[column].directory.clone();
                if let Some(above) = parent(&directory) {
                    let open = if self.room > 1 { &directory } else { above };
                    self.go(listing, root, open);
                    self.set_at(directory);
                }
                return;
            }
        };
        self.choose(listing, root, column, next);
    }

    /// Puts the keyboard at a row. What's in a folder shows beside it, if
    /// there's room for both.
    fn choose(&mut self, listing: &Listing, root: &str, column: usize, row: usize) {
        let Some(chosen) = self.row(column, row) else {
            return;
        };
        let open = match chosen {
            Row::Folder { directory, .. } if self.room > 1 => directory.clone(),
            _ => self.all[column].directory.clone(),
        };
        let key = chosen.key().to_string();
        self.set_at(key);
        self.go(listing, root, &open);
    }

    /// Opens a folder, or chooses a file, as a click does.
    pub fn press(&mut self, listing: &Listing, root: &str, column: usize, row: usize) {
        let Some(pressed) = self.row(column, row) else {
            return;
        };
        let open = match pressed {
            Row::Folder { directory, .. } => directory.clone(),
            Row::Entry(_) => self.all[column].directory.clone(),
        };
        let key = pressed.key().to_string();
        self.set_at(key);
        self.go(listing, root, &open);
    }

    /// Opens a folder and puts the keyboard at it, if it's there.
    pub fn go_to_folder(&mut self, listing: &Listing, root: &str, directory: &str) -> bool {
        let before = self.open().to_string();
        self.go(listing, root, directory);
        let found = self.open() == directory;
        match found {
            true => self.set_at(directory.to_string()),
            false => self.go(listing, root, &before),
        }
        found
    }

    /// Goes to the folder the open one is in.
    pub fn go_up(&mut self, listing: &Listing, root: &str) {
        let open = self.open().to_string();
        if let Some(above) = parent(&open) {
            self.go(listing, root, above);
            self.set_at(open);
        }
    }

    /// Where files dropped at `position` go, if that's in a column: into the
    /// folder there, or else the one the column shows.
    pub fn drop_target(&self, position: Point<Pixels>) -> Option<DropTarget> {
        let mut shown = self.all[self.shown()].iter();
        let column = shown.find(|column| column.bounds.contains(&position))?;
        let scrolled = column.scroll.0.borrow().base_handle.offset().y;
        let y = position.y - column.bounds.top() - LIST_PADDING - scrolled;
        let row = (y >= px(0.)).then(|| column.rows.get((y / ROW_HEIGHT) as usize));
        Some(match row.flatten() {
            Some(Row::Folder { directory, .. }) => DropTarget {
                folder: directory.clone(),
                opens: (!self.leads_to(directory)).then(|| directory.clone()),
            },
            _ => DropTarget {
                folder: column.directory.clone(),
                opens: None,
            },
        })
    }

    /// How fast a drag at `position` scrolls the column there, if it's near an
    /// edge that has more beyond it.
    pub fn edge_speed(&self, position: Point<Pixels>) -> f32 {
        let mut shown = self.all[self.shown()].iter();
        let Some(column) = shown.find(|column| column.bounds.contains(&position)) else {
            return 0.;
        };
        let (top, bottom) = (column.bounds.top(), column.bounds.bottom());
        let speed = edge_scroll(position.y.into(), top.into(), bottom.into());
        let scroll = &column.scroll.0.borrow().base_handle;
        let (now, most) = (-scroll.offset().y, scroll.max_offset().y);
        match (speed < 0. && now <= px(0.)) || (speed > 0. && now >= most) {
            true => 0.,
            false => speed,
        }
    }

    /// Scrolls it that much.
    pub fn scroll_at_edge(&self, position: Point<Pixels>) {
        let speed = self.edge_speed(position);
        let mut shown = self.all[self.shown()].iter();
        let column = shown.find(|column| column.bounds.contains(&position));
        if let Some(column) = column.filter(|_| speed != 0.) {
            let scroll = &column.scroll.0.borrow().base_handle;
            let offset = scroll.offset();
            let y = (offset.y - px(speed)).clamp(-scroll.max_offset().y, px(0.));
            scroll.set_offset(point(offset.x, y));
        }
    }

    /// Where files dropped on the row that leads up go.
    pub fn drop_above(&self) -> Option<DropTarget> {
        Some(DropTarget {
            folder: self.above()?.to_string(),
            opens: parent(self.open()).map(str::to_string),
        })
    }
}

/// The folder a folder is in. The top isn't in any.
pub fn parent(directory: &str) -> Option<&str> {
    let folder = directory.rsplit_once('/').map_or("", |(folder, _)| folder);
    (!directory.is_empty()).then_some(folder)
}

fn read(listing: &Listing, root: &str, directory: &str, before: &[Column]) -> Column {
    let (folders, entries) = listing.inside(root, directory);
    let folders = folders
        .into_iter()
        .map(|(name, directory)| Row::Folder { name, directory });
    let entries = entries.into_iter().map(|entry| Row::Entry(Box::new(entry)));
    column(
        directory.to_string(),
        folders.chain(entries).collect(),
        before,
    )
}

/// One that's scrolled as it was, if it was there before.
fn column(directory: String, rows: Vec<Row>, before: &[Column]) -> Column {
    let old = before.iter().find(|column| column.directory == directory);
    Column {
        rows: Rc::new(rows),
        scroll: old.map_or_else(UniformListScrollHandle::new, |old| old.scroll.clone()),
        bounds: old.map_or_else(Bounds::default, |old| old.bounds),
        directory,
    }
}

#[cfg(test)]
mod tests {
    // Not everything, as that would have GPUI's `test` with it.
    use super::{Columns, DropTarget, FolderListing, Listing, Row, Step};
    use super::{LIST_PADDING, ROW_HEIGHT};
    use gpui_kit::{point, px, size, Bounds};
    use posto_core::FileEntry;
    use std::sync::Arc;

    /// a/{b/{deep.png}, one.png}, none/, z.png
    fn listing() -> Listing {
        let file = |path: &str| FileEntry {
            name: path.rsplit('/').next().unwrap().to_string(),
            path: path.to_string(),
            ..FileEntry::default()
        };
        Listing::Folder(Arc::new(FolderListing {
            files: vec![
                file("/s/a/b/deep.png"),
                file("/s/a/one.png"),
                file("/s/z.png"),
            ],
            directories: vec!["/s/a".into(), "/s/a/b".into(), "/s/none".into()],
            error: None,
            loaded: true,
        }))
    }

    fn columns(room: usize) -> Columns {
        let mut columns = Columns::new();
        columns.set_room(room);
        columns.go(&listing(), "/s", "");
        columns
    }

    /// What's shown, with the row above if there is one.
    fn shown(columns: &Columns) -> Vec<Vec<String>> {
        let name = |row: &Row| match row {
            Row::Folder { name, .. } => format!("{name}/"),
            Row::Entry(entry) => entry.name.clone(),
        };
        let mut all: Vec<Vec<String>> = columns
            .shown()
            .map(|index| columns.get(index).rows.iter().map(name).collect())
            .collect();
        if let Some(above) = columns.above() {
            all[0].insert(0, format!("^{above}"));
        }
        all
    }

    #[test]
    fn folders_open_beside_each_other() {
        let mut columns = columns(3);
        assert_eq!(shown(&columns), [["a/", "none/", "z.png"]]);
        columns.press(&listing(), "/s", 0, 0);
        columns.press(&listing(), "/s", 1, 0);
        assert_eq!(
            shown(&columns),
            [
                vec!["a/", "none/", "z.png"],
                vec!["b/", "one.png"],
                vec!["deep.png"]
            ]
        );
        // A file further up closes what's after it.
        columns.press(&listing(), "/s", 0, 2);
        assert_eq!(shown(&columns).len(), 1);
    }

    #[test]
    fn without_room_the_first_leads_up() {
        let mut columns = columns(2);
        columns.go(&listing(), "/s", "a/b");
        assert_eq!(
            shown(&columns),
            [vec!["^", "b/", "one.png"], vec!["deep.png"]]
        );
        columns.set_room(1);
        assert_eq!(shown(&columns), [["^a", "deep.png"]]);
        columns.go_up(&listing(), "/s");
        assert_eq!(shown(&columns), [["^", "b/", "one.png"]]);
        assert_eq!(columns.at, "a/b");
        columns.go_up(&listing(), "/s");
        assert_eq!(shown(&columns), [["a/", "none/", "z.png"]]);
        columns.go_up(&listing(), "/s");
        assert_eq!(columns.at, "a");
    }

    #[test]
    fn chooses_several_rows_of_a_column() {
        let mut columns = columns(3);
        let chosen = |columns: &Columns| {
            let (files, folders) = columns.chosen();
            (files.join(" "), folders.join(" "))
        };
        let is = |files: &str, folders: &str| (files.to_string(), folders.to_string());
        columns.press(&listing(), "/s", 0, 0);
        assert_eq!(chosen(&columns), is("", "a"));
        // Which closes the folder that was open.
        columns.extend_to(&listing(), "/s", 0, 2);
        assert_eq!(chosen(&columns), is("/s/z.png", "a none"));
        let rows: Vec<_> = columns.chosen_rows().map(Row::key).collect();
        assert_eq!(rows, ["a", "none", "/s/z.png"]);
        assert_eq!(columns.open(), "");
        columns.extend_to(&listing(), "/s", 0, 1);
        assert_eq!(chosen(&columns), is("", "a none"));
        columns.toggle(&listing(), "/s", 0, 2);
        columns.toggle(&listing(), "/s", 0, 1);
        assert_eq!(chosen(&columns), is("/s/z.png", "a"));
        assert!(columns.select_one());
        assert_eq!(chosen(&columns), is("/s/z.png", ""));
        // The last one stays.
        columns.toggle(&listing(), "/s", 0, 2);
        assert_eq!(chosen(&columns), is("/s/z.png", ""));
        columns.select_all(&listing(), "/s");
        assert_eq!(columns.selected().len(), 3);
        // Elsewhere it starts over.
        columns.press(&listing(), "/s", 0, 0);
        columns.extend_to(&listing(), "/s", 1, 1);
        assert_eq!(chosen(&columns), is("/s/a/one.png", ""));
    }

    #[test]
    fn keys_reach_further_from_where_they_started() {
        let mut columns = columns(1);
        columns.step(&listing(), "/s", Step::Last);
        columns.extend(&listing(), "/s", Step::Up);
        columns.extend(&listing(), "/s", Step::Up);
        assert_eq!(columns.selected(), ["a", "none", "/s/z.png"]);
        columns.extend(&listing(), "/s", Step::Down);
        assert_eq!(columns.selected(), ["none", "/s/z.png"]);
        columns.step(&listing(), "/s", Step::Up);
        assert_eq!(columns.selected(), ["a"]);
    }

    #[test]
    fn lets_go_of_what_was_deleted() {
        let mut columns = columns(2);
        columns.go(&listing(), "/s", "a");
        columns.set_at("a/gone".into());
        columns.forget_gone(Some("/s/a/one.png"));
        assert_eq!(columns.selected(), ["/s/a/one.png"]);
        columns.set_at("a/gone".into());
        columns.forget_gone(None);
        assert_eq!(columns.at(), "a");
    }

    #[test]
    fn goes_to_a_folder_once_it_is_there() {
        let mut columns = columns(3);
        columns.go(&listing(), "/s", "a");
        assert!(!columns.go_to_folder(&listing(), "/s", "a/new"));
        assert_eq!(columns.open(), "a");
        assert!(columns.go_to_folder(&listing(), "/s", "a/b"));
        assert_eq!((columns.open(), columns.at.as_str()), ("a/b", "a/b"));
    }

    #[test]
    fn a_folder_that_is_gone_is_left() {
        let mut columns = columns(3);
        columns.go(&listing(), "/s", "a/gone/deeper");
        assert_eq!(columns.open(), "a");
        columns.go(&listing(), "/s", "none");
        assert_eq!(shown(&columns)[1], Vec::<String>::new());
    }

    #[test]
    fn keys_go_through_the_columns() {
        let mut columns = columns(3);
        let mut press = |step| {
            columns.step(&listing(), "/s", step);
            (columns.at.clone(), columns.open().to_string())
        };
        let is = |at: &str, open: &str| (at.to_string(), open.to_string());
        // A folder shows what's in it at once.
        assert_eq!(press(Step::Down), is("a", "a"));
        assert_eq!(press(Step::In), is("a/b", "a/b"));
        assert_eq!(press(Step::Down), is("/s/a/one.png", "a"));
        assert_eq!(press(Step::In), is("/s/a/one.png", "a"));
        assert_eq!(press(Step::Out), is("a", "a"));
        assert_eq!(press(Step::Last), is("/s/z.png", ""));
        assert_eq!(press(Step::Out), is("/s/z.png", ""));
    }

    #[test]
    fn keys_pass_folders_with_one_column() {
        let mut columns = columns(1);
        let mut press = |step| {
            columns.step(&listing(), "/s", step);
            (columns.at.clone(), columns.open().to_string())
        };
        let is = |at: &str, open: &str| (at.to_string(), open.to_string());
        assert_eq!(press(Step::Down), is("a", ""));
        assert_eq!(press(Step::Down), is("none", ""));
        assert_eq!(press(Step::Up), is("a", ""));
        assert_eq!(press(Step::In), is("a/b", "a"));
        assert_eq!(press(Step::Out), is("a", ""));
        // After a click the folder itself isn't in view.
        columns.press(&listing(), "/s", 0, 0);
        assert_eq!((columns.at.as_str(), columns.open()), ("a", "a"));
        columns.step(&listing(), "/s", Step::Down);
        assert_eq!(columns.at, "a/b");
    }

    #[test]
    fn drops_go_into_the_folder_there() {
        let mut columns = columns(2);
        columns.go(&listing(), "/s", "a");
        let column = |x: f32| Bounds::new(point(px(x), px(0.)), size(px(200.), px(500.)));
        columns.set_bounds("", column(0.));
        columns.set_bounds("a", column(200.));
        let at = |x: f32, row: f32| {
            let y = LIST_PADDING + ROW_HEIGHT * (row + 0.5);
            columns.drop_target(point(px(x), y))
        };
        let into = |folder: &str, opens: Option<&str>| {
            Some(DropTarget {
                folder: folder.into(),
                opens: opens.map(str::to_string),
            })
        };
        // One that's open already, one that isn't, a file, and below the rows.
        assert_eq!(at(10., 0.), into("a", None));
        assert_eq!(at(210., 0.), into("a/b", Some("a/b")));
        assert_eq!(at(210., 1.), into("a", None));
        assert_eq!(at(210., 9.), into("a", None));
        assert_eq!(at(10., 9.), into("", None));
        assert_eq!(at(500., 0.), None);
        assert_eq!(columns.drop_above(), None);
    }

    #[test]
    fn finds_the_first_file_and_its_folder() {
        let first = listing().find("/s", &|_| true).unwrap();
        assert_eq!((first.0.as_str(), first.1.name.as_str()), ("", "z.png"));
        let deep = listing().find("/s", &|entry| entry.name == "deep.png");
        assert_eq!(deep.unwrap().0, "a/b");
    }
}
