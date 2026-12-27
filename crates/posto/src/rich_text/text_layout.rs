//! Laying out one textblock: text in several styles with inline elements,
//! wrapped into rows. Offsets are document positions relative to the block's
//! content, so text counts bytes and every other inline node counts one.

use super::wrap::{self, ATOM};
use gpui_kit::*;
use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;
use unicode_segmentation::UnicodeSegmentation as _;

/// One inline node, ready to shape. Text comes with its font size.
pub enum Inline {
    Text(SharedString, TextRun, Pixels),
    /// An element of this size that the caller paints.
    Atom(Size<Pixels>),
    /// An atom that shrinks, keeping its shape, when it is wider than the block.
    Picture(Size<Pixels>),
    Break,
}

/// A textblock shaped but not yet wrapped.
pub struct Paragraph {
    lines: Vec<Line>,
    line_height: Pixels,
    len: usize,
}

/// The content between two hard breaks.
#[derive(Clone, Default)]
struct Line {
    start: usize,
    pieces: Vec<Piece>,
    /// The pieces' text, with placeholders for atoms, for finding breaks.
    text: String,
    len: usize,
}

#[derive(Clone)]
struct Piece {
    /// Offset from the block's start.
    start: usize,
    len: usize,
    /// Offset in `Line::text`.
    text_start: usize,
    text_len: usize,
    x: Pixels,
    width: Pixels,
    height: Pixels,
    kind: PieceKind,
}

#[derive(Clone)]
enum PieceKind {
    Text(Rc<ShapedLine>),
    Atom { index: usize, shrinks: bool },
    Tab,
}

pub struct Row {
    /// Offsets from the block's start. A wrapped row ends where the next
    /// starts; one that ends in a hard break stops before it.
    pub range: Range<usize>,
    pub top: Pixels,
    pub height: Pixels,
    /// More of the same line follows on the next row.
    wraps: bool,
    /// Where its content starts.
    left: Pixels,
    pieces: Vec<Piece>,
}

/// A wrapped textblock.
pub struct TextLayout {
    pub rows: Vec<Row>,
    pub size: Size<Pixels>,
    len: usize,
    line_height: Pixels,
}

impl Paragraph {
    pub fn shape(
        content: impl IntoIterator<Item = Inline>,
        line_height: Pixels,
        tab_width: Pixels,
        window: &Window,
    ) -> Self {
        let mut this = Self {
            lines: vec![Line::default()],
            line_height,
            len: 0,
        };
        let mut atoms = 0;
        // Neighbouring text is shaped together so kerning crosses style changes.
        let mut text = String::new();
        let mut runs: Vec<TextRun> = Vec::new();
        let mut font_size = px(0.);
        for inline in content {
            let shrinks = matches!(inline, Inline::Picture(_));
            match inline {
                Inline::Text(content, run, size_of_text) => {
                    if size_of_text != font_size {
                        this.flush(&mut text, &mut runs, font_size, window);
                        font_size = size_of_text;
                    }
                    for (index, part) in content.split('\n').enumerate() {
                        if index > 0 {
                            this.flush(&mut text, &mut runs, font_size, window);
                            this.break_line();
                        }
                        for (index, part) in part.split('\t').enumerate() {
                            if index > 0 {
                                this.flush(&mut text, &mut runs, font_size, window);
                                this.push(PieceKind::Tab, 1, " ", size(tab_width, px(0.)));
                            }
                            if !part.is_empty() {
                                text.push_str(part);
                                runs.push(TextRun {
                                    len: part.len(),
                                    ..run.clone()
                                });
                            }
                        }
                    }
                }
                Inline::Atom(size) | Inline::Picture(size) => {
                    this.flush(&mut text, &mut runs, font_size, window);
                    this.push(
                        PieceKind::Atom {
                            index: atoms,
                            shrinks,
                        },
                        1,
                        ATOM.encode_utf8(&mut [0; 4]),
                        size,
                    );
                    atoms += 1;
                }
                Inline::Break => {
                    this.flush(&mut text, &mut runs, font_size, window);
                    this.break_line();
                }
            }
        }
        this.flush(&mut text, &mut runs, font_size, window);
        this
    }

    fn flush(
        &mut self,
        text: &mut String,
        runs: &mut Vec<TextRun>,
        font_size: Pixels,
        window: &Window,
    ) {
        if text.is_empty() {
            return;
        }
        let content = std::mem::take(text);
        let runs = std::mem::take(runs);
        let line = window
            .text_system()
            .shape_line(content.clone().into(), font_size, &runs, None);
        let size = size(line.width(), px(0.));
        self.push(
            PieceKind::Text(Rc::new(line)),
            content.len(),
            &content,
            size,
        );
    }

    fn push(&mut self, kind: PieceKind, len: usize, text: &str, size: Size<Pixels>) {
        let start = self.len;
        self.len += len;
        let line = self.lines.last_mut().expect("there is always a line");
        let x = line
            .pieces
            .last()
            .map_or(px(0.), |piece| piece.x + piece.width);
        line.pieces.push(Piece {
            start,
            len,
            text_start: line.text.len(),
            text_len: text.len(),
            x,
            width: size.width,
            height: size.height,
            kind,
        });
        line.text.push_str(text);
        line.len += len;
    }

    fn break_line(&mut self) {
        self.len += 1;
        self.lines.push(Line {
            start: self.len,
            ..Line::default()
        });
    }

    /// Width with no wrapping at all.
    pub fn natural_width(&self) -> Pixels {
        self.lines
            .iter()
            .filter_map(|line| line.pieces.last())
            .map(|piece| piece.x + piece.width)
            .fold(px(0.), Pixels::max)
    }

    pub fn wrap(&self, width: Option<Pixels>) -> TextLayout {
        let mut rows = Vec::new();
        let mut top = px(0.);
        for line in &self.lines {
            let line = &line.fitted(width);
            let starts = width.map_or_else(Vec::new, |width| {
                wrap::row_starts(&line.text, width.as_f32(), |offset| {
                    line.x_at(offset).as_f32()
                })
            });
            let mut begin = 0;
            for end in starts.iter().copied().chain([line.text.len()]) {
                let last = end == line.text.len();
                let pieces = line.cut(begin..end);
                let height = pieces
                    .iter()
                    .map(|piece| piece.height)
                    .fold(self.line_height, Pixels::max)
                    .ceil();
                let start = pieces.first().map_or(line.start, |piece| piece.start);
                let stop = if last {
                    line.start + line.len
                } else {
                    pieces.last().map_or(start, |piece| piece.start + piece.len)
                };
                rows.push(Row {
                    range: start..stop,
                    top,
                    height,
                    wraps: !last,
                    left: px(0.),
                    pieces,
                });
                top += height;
                begin = end;
            }
        }
        let width = width.unwrap_or_else(|| self.natural_width());
        TextLayout {
            rows,
            size: size(width, top),
            len: self.len,
            line_height: self.line_height,
        }
    }
}

impl Line {
    /// The line with its pictures no wider than the block.
    fn fitted(&self, width: Option<Pixels>) -> Cow<'_, Self> {
        let too_wide = |piece: &Piece| {
            let shrinks = matches!(piece.kind, PieceKind::Atom { shrinks: true, .. });
            width.filter(|width| shrinks && piece.width > *width)
        };
        if !self.pieces.iter().any(|piece| too_wide(piece).is_some()) {
            return Cow::Borrowed(self);
        }
        let mut line = self.clone();
        let mut x = px(0.);
        for piece in &mut line.pieces {
            if let Some(width) = too_wide(piece) {
                piece.height *= width / piece.width;
                piece.width = width;
            }
            piece.x = x;
            x += piece.width;
        }
        Cow::Owned(line)
    }

    fn x_at(&self, offset: usize) -> Pixels {
        let Some(piece) = self
            .pieces
            .iter()
            .find(|piece| offset < piece.text_start + piece.text_len)
        else {
            return self
                .pieces
                .last()
                .map_or(px(0.), |piece| piece.x + piece.width);
        };
        piece.x + piece.x_within(offset - piece.text_start)
    }

    /// The pieces covering a byte range of `text`, with the first at x 0.
    fn cut(&self, range: Range<usize>) -> Vec<Piece> {
        let origin = self.x_at(range.start);
        self.pieces
            .iter()
            .filter_map(|piece| {
                let from = range.start.max(piece.text_start);
                let to = range.end.min(piece.text_start + piece.text_len);
                (from < to).then(|| {
                    let mut piece = piece.cut(from - piece.text_start..to - piece.text_start);
                    piece.x -= origin;
                    piece
                })
            })
            .collect()
    }
}

impl Piece {
    /// Distance from this piece's start to an offset in it.
    fn x_within(&self, offset: usize) -> Pixels {
        match &self.kind {
            PieceKind::Text(line) => line.x_for_index(offset),
            _ if offset == 0 => px(0.),
            _ => self.width,
        }
    }

    fn cut(&self, range: Range<usize>) -> Piece {
        let PieceKind::Text(line) = &self.kind else {
            return self.clone();
        };
        if range == (0..self.len) {
            return self.clone();
        }
        let (head, _) = line.split_at(range.end);
        let (_, part) = head.split_at(range.start);
        Piece {
            start: self.start + range.start,
            len: range.len(),
            text_start: self.text_start + range.start,
            text_len: range.len(),
            x: self.x + line.x_for_index(range.start),
            width: part.width(),
            height: self.height,
            kind: PieceKind::Text(Rc::new(part)),
        }
    }

    fn closest(&self, x: Pixels) -> usize {
        let PieceKind::Text(line) = &self.kind else {
            return self.start + if x > self.width / 2. { self.len } else { 0 };
        };
        let mut previous = (0, px(0.));
        for (offset, grapheme) in line.text.grapheme_indices(true) {
            let end = offset + grapheme.len();
            let end_x = line.x_for_index(end);
            if end_x >= x {
                return self.start
                    + if x - previous.1 < end_x - x {
                        previous.0
                    } else {
                        end
                    };
            }
            previous = (end, end_x);
        }
        self.start + self.len
    }
}

impl Row {
    fn x_for(&self, offset: usize) -> Pixels {
        match self
            .pieces
            .iter()
            .find(|piece| offset < piece.start + piece.len)
        {
            Some(piece) => piece.x + piece.x_within(offset.saturating_sub(piece.start)),
            None => self.width(),
        }
    }

    /// Where its content ends.
    fn width(&self) -> Pixels {
        self.pieces
            .last()
            .map_or(self.left, |piece| piece.x + piece.width)
    }

    fn closest(&self, x: Pixels) -> usize {
        let Some(piece) = self
            .pieces
            .iter()
            .find(|piece| x < piece.x + piece.width)
            .or(self.pieces.last())
        else {
            return self.range.start;
        };
        let offset = piece.closest(x - piece.x);
        // A wrapped row's end is the next row's start, so stay before the last
        // character, which is usually the space the row broke at.
        if self.wraps && offset >= self.range.end {
            self.last_offset()
        } else {
            offset
        }
    }

    /// The furthest offset the caret can sit at on this row.
    fn last_offset(&self) -> usize {
        if !self.wraps {
            return self.range.end;
        }
        match self.pieces.last() {
            Some(Piece {
                kind: PieceKind::Text(line),
                start,
                ..
            }) => {
                let last = line.text.grapheme_indices(true).next_back();
                start + last.map_or(0, |(offset, _)| offset)
            }
            Some(piece) => piece.start,
            None => self.range.start,
        }
    }
}

impl TextLayout {
    /// Moves every row to the right by this share of the room it leaves: half of it
    /// for the middle.
    pub fn aligned(mut self, share: f32) -> Self {
        for row in &mut self.rows {
            // The space a row broke at doesn't show.
            let end = row.x_for(row.last_offset());
            row.left = ((self.size.width - end) * share).max(px(0.));
            for piece in &mut row.pieces {
                piece.x += row.left;
            }
        }
        self
    }

    pub fn len(&self) -> usize {
        self.len
    }

    /// The row holding an offset. One where a line wraps is on the later row.
    pub fn row_of(&self, offset: usize) -> usize {
        self.rows
            .iter()
            .rposition(|row| row.range.start <= offset)
            .unwrap_or(0)
    }

    /// Where the caret goes, relative to the block: as tall as a line of text,
    /// however tall the row is.
    pub fn caret(&self, offset: usize) -> Bounds<Pixels> {
        let row = &self.rows[self.row_of(offset)];
        let top = row.top + (row.height - self.line_height) / 2.;
        Bounds::new(
            point(row.x_for(offset), top),
            size(px(0.), self.line_height),
        )
    }

    /// The caret offset nearest to a point relative to the block.
    pub fn closest(&self, position: Point<Pixels>) -> usize {
        let row = self
            .rows
            .iter()
            .find(|row| position.y < row.top + row.height)
            .or(self.rows.last())
            .expect("a layout has at least one row");
        row.closest(position.x)
    }

    /// The offset nearest to `x` on a given row, for moving up and down.
    pub fn closest_on_row(&self, row: usize, x: Pixels) -> usize {
        self.rows[row].closest(x)
    }

    /// Start and end of the row holding an offset, for Home and End.
    pub fn row_ends(&self, offset: usize) -> Range<usize> {
        let row = &self.rows[self.row_of(offset)];
        row.range.start..row.last_offset()
    }

    /// Rectangles covering a range, one per row. `tail` extends a range that
    /// continues past a line's end, so selected blank lines are visible.
    pub fn rects(&self, range: Range<usize>, tail: Pixels) -> Vec<Bounds<Pixels>> {
        let mut rects = Vec::new();
        for row in &self.rows {
            if range.end < row.range.start || range.start > row.range.end || range.is_empty() {
                continue;
            }
            let from = row.x_for(range.start.max(row.range.start));
            let continues = range.end > row.range.end;
            let to = if range.end >= row.range.end {
                row.width()
            } else {
                row.x_for(range.end)
            };
            let to = if continues && !row.wraps {
                to + tail
            } else {
                to
            };
            if to > from {
                rects.push(Bounds::new(
                    point(from, row.top),
                    size(to - from, row.height),
                ));
            }
        }
        rects
    }

    /// Each atom's number and where it goes.
    pub fn atoms(&self) -> impl Iterator<Item = (usize, Bounds<Pixels>)> + '_ {
        self.rows.iter().flat_map(|row| {
            row.pieces.iter().filter_map(move |piece| match piece.kind {
                PieceKind::Atom { index, .. } => Some((
                    index,
                    Bounds::new(
                        point(piece.x, row.top + (row.height - piece.height) / 2.),
                        size(piece.width, piece.height),
                    ),
                )),
                _ => None,
            })
        })
    }

    /// `baseline` is how far below the top of a row of a height text is to stand.
    pub fn paint(
        &self,
        origin: Point<Pixels>,
        baseline: impl Fn(Pixels) -> Pixels,
        window: &mut Window,
        cx: &mut App,
    ) {
        for row in &self.rows {
            for piece in &row.pieces {
                if let PieceKind::Text(line) = &piece.kind {
                    // Text of another size or font would be in the middle of the row
                    // on its own, and not stand where the words beside it do.
                    let own = (row.height + line.ascent - line.descent) / 2.;
                    let off = baseline(row.height) - own;
                    let off = if off.abs() > px(1.) { off } else { px(0.) };
                    let at = origin + point(piece.x, row.top + off);
                    line.paint(at, row.height, TextAlign::Left, None, window, cx)
                        .ok();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Inline, Paragraph, TextLayout};
    use gpui_kit::{
        div, font, point, px, size, Bounds, Context, IntoElement, Render, TestAppContext, TextRun,
        VisualTestContext, Window,
    };

    struct Blank;

    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    fn text(text: &str) -> Inline {
        Inline::Text(
            text.to_string().into(),
            TextRun {
                len: text.len(),
                font: font(".SystemUIFont"),
                color: gpui_kit::Hsla::default(),
                background_color: None,
                underline: None,
                strikethrough: None,
            },
            px(10.),
        )
    }

    fn paragraph(content: Vec<Inline>, cx: &mut TestAppContext) -> Paragraph {
        let (_, cx): (_, &mut VisualTestContext) = cx.add_window_view(|_, _| Blank);
        cx.update(|window, _| Paragraph::shape(content, px(20.), px(24.), window))
    }

    /// Every offset's caret, hit-tested, must lead back to the same offset.
    fn check_round_trip(layout: &TextLayout, offsets: impl IntoIterator<Item = usize>) {
        for offset in offsets {
            let caret = layout.caret(offset);
            assert_eq!(
                layout.closest(caret.center()),
                offset,
                "offset {offset} at {caret:?}"
            );
        }
    }

    #[gpui_kit::test]
    fn empty_block_has_one_row(cx: &mut TestAppContext) {
        let layout = paragraph(vec![], cx).wrap(Some(px(100.)));
        assert_eq!(layout.rows.len(), 1);
        assert_eq!(layout.size.height, px(20.));
        assert_eq!(layout.closest(point(px(50.), px(10.))), 0);
    }

    #[gpui_kit::test]
    fn maps_positions_both_ways(cx: &mut TestAppContext) {
        let content = vec![
            text("héllo "),
            Inline::Atom(size(px(30.), px(40.))),
            text(" world 日本"),
        ];
        let paragraph = paragraph(content, cx);
        let offsets = [0, 1, 3, 4, 5, 6, 7, 8, 9, 14, 15, 18, 21];
        check_round_trip(&paragraph.wrap(None), offsets);
        for width in [40., 65., 90.] {
            check_round_trip(&paragraph.wrap(Some(px(width))), offsets);
        }
    }

    #[gpui_kit::test]
    fn breaks_start_new_rows(cx: &mut TestAppContext) {
        let layout = paragraph(vec![text("a\n\nb"), Inline::Break], cx).wrap(None);
        let ranges: Vec<_> = layout.rows.iter().map(|row| row.range.clone()).collect();
        assert_eq!(ranges, [0..1, 2..2, 3..4, 5..5]);
        check_round_trip(&layout, 0..=5);
    }

    #[gpui_kit::test]
    fn clicking_past_a_wrapped_row_stays_on_it(cx: &mut TestAppContext) {
        let paragraph = paragraph(vec![text("one two")], cx);
        let width = paragraph.natural_width() - px(1.);
        let layout = paragraph.wrap(Some(width));
        assert_eq!(layout.rows.len(), 2);
        let offset = layout.closest(point(px(500.), px(5.)));
        assert_eq!(layout.row_of(offset), 0);
        assert_eq!(layout.row_ends(0), 0..3);
    }

    #[gpui_kit::test]
    fn tall_atoms_make_room(cx: &mut TestAppContext) {
        let layout =
            paragraph(vec![text("a"), Inline::Atom(size(px(30.), px(50.)))], cx).wrap(None);
        assert_eq!(layout.size.height, px(50.));
        assert_eq!(layout.caret(0).size.height, px(20.));
        assert_eq!(layout.atoms().count(), 1);
    }

    #[gpui_kit::test]
    fn wide_pictures_shrink_to_fit(cx: &mut TestAppContext) {
        let content = vec![
            text("ab"),
            Inline::Picture(size(px(400.), px(200.))),
            text("cd"),
        ];
        let paragraph = paragraph(content, cx);
        let layout = paragraph.wrap(Some(px(100.)));
        let (_, picture) = layout.atoms().next().unwrap();
        assert_eq!(
            picture,
            Bounds::new(point(px(0.), px(20.)), size(px(100.), px(50.)))
        );
        assert_eq!(layout.size.height, px(90.));
        check_round_trip(&layout, 0..=5);
        let (_, picture) = paragraph.wrap(None).atoms().next().unwrap();
        assert_eq!(picture.size, size(px(400.), px(200.)));
    }

    #[gpui_kit::test]
    fn selection_covers_blank_lines(cx: &mut TestAppContext) {
        let layout = paragraph(vec![text("a\n\nb")], cx).wrap(None);
        assert_eq!(layout.rects(0..4, px(5.)).len(), 3);
        assert_eq!(layout.rects(0..1, px(5.)).len(), 1);
        assert!(layout.rects(2..2, px(5.)).is_empty());
    }

    #[gpui_kit::test]
    fn rows_stand_in_the_middle(cx: &mut TestAppContext) {
        let shaped = paragraph(vec![text("aa bbbb cc"), Inline::Break, Inline::Break], cx);
        let width = shaped.natural_width() * 0.6;
        let plain = shaped.wrap(Some(width));
        let layout = shaped.wrap(Some(width)).aligned(0.5);
        assert!(layout.rows.len() >= 4);
        for (row, plain) in layout.rows.iter().zip(&plain.rows) {
            let start = layout.caret(row.range.start).left();
            let end = layout.caret(row.last_offset()).left();
            // As much room on one side as on the other.
            assert!((start - (width - end)).abs() < px(0.01));
            let wide = plain.x_for(plain.last_offset());
            assert!((end - start - wide).abs() < px(0.01));
            // Beside it, the nearest place is at its end or start.
            let row = layout.row_of(row.range.start);
            assert_eq!(
                layout.closest_on_row(row, px(0.)),
                layout.rows[row].range.start
            );
        }
    }
}
