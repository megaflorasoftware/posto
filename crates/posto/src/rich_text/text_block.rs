//! The element that draws one textblock, and the record of where each ended up.

use super::text_layout::{Inline, Paragraph, TextLayout};
use gpui_kit::{prelude::*, *};
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

/// Inline content in document order.
pub enum InlineContent {
    Text(SharedString, TextRun, Pixels),
    Element(AnyElement),
    /// An element that keeps its shape and takes the width it is given.
    Picture(AnyElement),
    Break,
}

#[derive(Clone, Copy)]
pub struct TextMetrics {
    pub font_size: Pixels,
    pub line_height: Pixels,
}

/// What to draw around the text. Ranges are offsets from the block's start.
#[derive(Default)]
pub struct Decorations {
    pub selection: Option<Range<usize>>,
    pub selection_color: Hsla,
    pub caret: Option<usize>,
    pub caret_color: Hsla,
    /// Inline code.
    pub code: Vec<Range<usize>>,
    pub code_color: Hsla,
    pub code_radius: Pixels,
    pub code_line: Option<(Pixels, Hsla)>,
    /// Search matches.
    pub matches: Vec<(Range<usize>, Hsla)>,
    /// Words the spell checker doesn't know.
    pub misspelled: Vec<Range<usize>>,
    pub misspelled_color: Hsla,
    pub placeholder: Option<(SharedString, TextRun)>,
}

/// How often blurred text is drawn, each time a bit further off.
const BLUR_COPIES: usize = 40;
/// How strong each copy is. Where they all overlap it's nearly solid.
const BLUR_STRENGTH: f32 = 0.075;

pub struct TextBlock {
    start: usize,
    metrics: TextMetrics,
    /// What most of the text is in, which the rest is lined up with.
    font: Font,
    content: Vec<InlineContent>,
    decorations: Decorations,
    boxes: TextBoxes,
    blur: Pixels,
    /// How much of the room beside each row is to its left.
    align: f32,
}

impl TextBlock {
    /// `start` is the document position where the block's content begins.
    pub fn new(
        start: usize,
        metrics: TextMetrics,
        font: Font,
        content: Vec<InlineContent>,
        decorations: Decorations,
        boxes: &TextBoxes,
    ) -> Self {
        Self {
            start,
            metrics,
            font,
            content,
            decorations,
            boxes: boxes.clone(),
            blur: px(0.),
            align: 0.,
        }
    }

    /// Moves rows by this share of the room beside them.
    pub fn aligned(mut self, share: f32) -> Self {
        self.align = share;
        self
    }

    /// Draws the text out of focus, with this for the blur's deviation, and nothing of the caret or
    /// what else marks it.
    pub fn blurred(mut self, blur: Pixels) -> Self {
        if blur <= px(0.) {
            return self;
        }
        self.blur = blur;
        for content in &mut self.content {
            if let InlineContent::Text(_, run, _) = content {
                soften(run);
            }
        }
        if let Some((_, run)) = &mut self.decorations.placeholder {
            soften(run);
        }
        self.decorations = Decorations {
            code: std::mem::take(&mut self.decorations.code),
            code_color: self.decorations.code_color,
            code_radius: self.decorations.code_radius,
            code_line: self.decorations.code_line,
            placeholder: self.decorations.placeholder.take(),
            ..Decorations::default()
        };
        self
    }

    /// Where to draw the text, relative to where it is.
    fn copies(&self) -> impl Iterator<Item = Point<Pixels>> {
        let blur = self.blur;
        let count = if blur > px(0.) { BLUR_COPIES } else { 1 };
        // Around the middle as seeds in a sunflower are, but fewer further out,
        // which is what makes it soft.
        (0..count).map(move |index| {
            let inside = (index as f32 + 0.5) / count as f32;
            let distance = blur * (-2. * (1. - inside).ln()).sqrt();
            let angle = index as f32 * 2.399_963;
            point(distance * angle.cos(), distance * angle.sin())
        })
    }
}

/// Makes text one of many copies.
fn soften(run: &mut TextRun) {
    run.color = run.color.opacity(BLUR_STRENGTH);
    for line in [&mut run.underline].into_iter().flatten() {
        line.color = line.color.map(|color| color.opacity(BLUR_STRENGTH));
    }
    run.strikethrough = None;
}

/// Shapes once, then wraps at whatever width layout settles on.
struct Wrapped {
    paragraph: Paragraph,
    align: f32,
    last: RefCell<Option<(Option<Pixels>, Rc<TextLayout>)>>,
}

impl Wrapped {
    fn at(&self, width: Option<Pixels>) -> Rc<TextLayout> {
        let mut last = self.last.borrow_mut();
        if let Some((_, layout)) = last.as_ref().filter(|(at, _)| *at == width) {
            return layout.clone();
        }
        let layout = Rc::new(self.paragraph.wrap(width).aligned(self.align));
        *last = Some((width, layout.clone()));
        layout
    }
}

pub struct TextBlockLayout {
    wrapped: Rc<Wrapped>,
    /// With the size each was measured at.
    atoms: Vec<(AnyElement, Size<Pixels>)>,
}

impl Element for TextBlock {
    type RequestLayoutState = TextBlockLayout;
    type PrepaintState = Rc<TextLayout>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut atoms = Vec::new();
        let content: Vec<Inline> = std::mem::take(&mut self.content)
            .into_iter()
            .map(|content| match content {
                InlineContent::Text(text, run, font_size) => Inline::Text(text, run, font_size),
                InlineContent::Break => Inline::Break,
                InlineContent::Element(mut element) => {
                    let size = element.layout_as_root(AvailableSpace::min_size(), window, cx);
                    atoms.push((element, size));
                    Inline::Atom(size)
                }
                InlineContent::Picture(mut element) => {
                    let size = element.layout_as_root(AvailableSpace::min_size(), window, cx);
                    atoms.push((element, size));
                    Inline::Picture(size)
                }
            })
            .collect();
        let TextMetrics {
            font_size,
            line_height,
        } = self.metrics;
        let tab_width = font_size * 2.4;
        let paragraph = Paragraph::shape(content, line_height, tab_width, window);
        let wrapped = Rc::new(Wrapped {
            paragraph,
            align: self.align,
            last: RefCell::default(),
        });
        let id = window.request_measured_layout(Style::default(), {
            let wrapped = wrapped.clone();
            move |known, available, _, _| {
                let width = known.width.or(match available.width {
                    AvailableSpace::Definite(width) => Some(width),
                    AvailableSpace::MinContent => Some(px(0.)),
                    AvailableSpace::MaxContent => None,
                });
                let natural = wrapped.paragraph.natural_width().ceil();
                let layout = wrapped.at(width);
                let width = match width {
                    // Where a row is depends on all the room there is.
                    Some(width) if wrapped.align > 0. => width,
                    width => width.map_or(natural, |width| width.min(natural)),
                };
                size(known.width.unwrap_or(width), layout.size.height)
            }
        });
        (id, TextBlockLayout { wrapped, atoms })
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let layout = state.wrapped.at(Some(bounds.size.width));
        for (index, place) in layout.atoms() {
            let (atom, measured) = &mut state.atoms[index];
            if place.size != *measured {
                atom.layout_as_root(place.size.map(AvailableSpace::Definite), window, cx);
            }
            atom.prepaint_at(bounds.origin + place.origin, window, cx);
        }
        self.boxes.push(TextBox {
            start: self.start,
            bounds,
            layout: layout.clone(),
        });
        layout
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        layout: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let origin = bounds.origin;
        // Drawing it many times over only pays where it can be seen.
        if self.blur > px(0.) && bounds.intersect(&window.content_mask().bounds).is_empty() {
            return;
        }
        let decorations = &self.decorations;
        for range in &decorations.code {
            for mut rect in layout.rects(range.clone(), px(0.)) {
                rect.origin += origin + point(px(-2.), px(2.));
                rect.size = rect.size + size(px(4.), px(-4.));
                let mut pill =
                    fill(rect, decorations.code_color).corner_radii(decorations.code_radius);
                if let Some((width, color)) = decorations.code_line {
                    pill = pill.border_widths(width).border_color(color);
                }
                window.paint_quad(pill);
            }
        }
        for (range, color) in &decorations.matches {
            for rect in layout.rects(range.clone(), px(0.)) {
                window.paint_quad(fill(rect + origin, *color).corner_radii(px(2.)));
            }
        }
        if let Some(range) = &decorations.selection {
            // Past a line's end, show that the break itself is selected.
            let tail = self.metrics.font_size * 0.35;
            for rect in layout.rects(range.clone(), tail) {
                window.paint_quad(fill(rect + origin, decorations.selection_color));
            }
        }
        if let Some((text, run)) = &decorations.placeholder {
            let TextMetrics {
                font_size,
                line_height,
            } = self.metrics;
            let line = window.text_system().shape_line(
                text.clone(),
                font_size,
                std::slice::from_ref(run),
                None,
            );
            for offset in self.copies() {
                let origin = origin + offset;
                line.paint(origin, line_height, TextAlign::Left, None, window, cx)
                    .ok();
            }
        }
        let text = cx.text_system().clone();
        let (font, size_of_text) = (text.resolve_font(&self.font), self.metrics.font_size);
        // Some systems have what's below the line as a negative number.
        let below = text.descent(font, size_of_text).abs();
        let rise = text.ascent(font, size_of_text) - below;
        let baseline = |height: Pixels| (height + rise) / 2.;
        for offset in self.copies() {
            layout.paint(origin + offset, baseline, window, cx);
        }
        for range in &decorations.misspelled {
            for rect in layout.rects(range.clone(), px(0.)) {
                let rect = rect + origin;
                paint_dots(
                    rect,
                    self.metrics.font_size,
                    decorations.misspelled_color,
                    window,
                );
            }
        }
        for (atom, _) in &mut state.atoms {
            atom.paint(window, cx);
        }
        if let Some(offset) = decorations.caret {
            let caret = caret_rect(layout.caret(offset) + origin, self.metrics.font_size);
            window.paint_quad(fill(caret, decorations.caret_color));
        }
    }
}

/// A row of round dots under a word, as macOS marks one misspelled. The
/// text sits in the middle of its row, so the dots go just below it.
fn paint_dots(word: Bounds<Pixels>, font_size: Pixels, color: Hsla, window: &mut Window) {
    const SIZE: Pixels = px(2.5);
    const STEP: Pixels = px(4.);
    let top = word.center().y + font_size * 0.5;
    let mut left = word.left();
    while left + SIZE <= word.right() {
        let dot = Bounds::new(point(left, top), size(SIZE, SIZE));
        window.paint_quad(fill(dot, color).corner_radii(SIZE / 2.));
        left += STEP;
    }
}

/// The caret is a little taller than the text, not the full line height.
fn caret_rect(line: Bounds<Pixels>, font_size: Pixels) -> Bounds<Pixels> {
    let height = (font_size * 1.3).min(line.size.height);
    let top = line.top() + (line.size.height - height) / 2.;
    Bounds::new(point(line.left() - px(0.5), top), size(px(1.5), height))
}

/// A textblock's place on screen in the last frame.
pub struct TextBox {
    pub start: usize,
    pub bounds: Bounds<Pixels>,
    pub layout: Rc<TextLayout>,
}

impl TextBox {
    fn range(&self) -> Range<usize> {
        self.start..self.start + self.layout.len()
    }

    fn position_at(&self, point: Point<Pixels>) -> usize {
        self.start + self.layout.closest(point - self.bounds.origin)
    }
}

/// Every textblock drawn in the last frame, in document order.
#[derive(Clone, Default)]
pub struct TextBoxes(Rc<RefCell<Vec<TextBox>>>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vertical {
    Up,
    Down,
}

impl TextBoxes {
    /// Call before drawing a new frame.
    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    fn push(&self, text_box: TextBox) {
        self.0.borrow_mut().push(text_box);
    }

    fn with_box<R>(&self, position: usize, f: impl FnOnce(&TextBox) -> R) -> Option<R> {
        let boxes = self.0.borrow();
        boxes
            .iter()
            .find(|text_box| {
                let range = text_box.range();
                range.start <= position && position <= range.end
            })
            .map(f)
    }

    /// Whether a point is on text, rather than what's around it.
    pub fn contains(&self, point: Point<Pixels>) -> bool {
        let boxes = self.0.borrow();
        boxes.iter().any(|text| text.bounds.contains(&point))
    }

    /// The start of the first textblock drawn after a position, or the end of
    /// the last one before it.
    pub fn next_to(&self, position: usize, after: bool) -> Option<usize> {
        let boxes = self.0.borrow();
        let mut ranges = boxes.iter().map(TextBox::range);
        match after {
            true => ranges
                .filter(|text| text.start >= position)
                .map(|text| text.start)
                .min(),
            false => ranges
                .by_ref()
                .filter(|text| text.end < position)
                .map(|text| text.end)
                .max(),
        }
    }

    /// The area of the textblocks that start in a range.
    pub fn area(&self, range: &Range<usize>) -> Option<Bounds<Pixels>> {
        let boxes = self.0.borrow();
        let inside = boxes
            .iter()
            .filter(|text_box| range.contains(&text_box.start));
        inside
            .map(|text_box| text_box.bounds)
            .reduce(|a, b| a.union(&b))
    }

    /// Where the caret is drawn for a position inside a textblock.
    pub fn caret(&self, position: usize) -> Option<Bounds<Pixels>> {
        self.with_box(position, |text_box| {
            text_box.layout.caret(position - text_box.start) + text_box.bounds.origin
        })
    }

    /// The document position nearest to a point, favoring the block level with it.
    pub fn position_at(&self, point: Point<Pixels>) -> Option<usize> {
        let boxes = self.0.borrow();
        let distance = |text_box: &TextBox| {
            let Bounds { origin, .. } = text_box.bounds;
            let corner = text_box.bounds.bottom_right();
            let gap = |value: Pixels, low: Pixels, high: Pixels| {
                (low - value).max(value - high).max(px(0.)).as_f32()
            };
            (
                gap(point.y, origin.y, corner.y),
                gap(point.x, origin.x, corner.x),
            )
        };
        boxes
            .iter()
            .min_by(|a, b| {
                distance(a)
                    .partial_cmp(&distance(b))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|text_box| text_box.position_at(point))
    }

    /// Moves one visual row within the same textblock, keeping to `x`.
    /// `None` when the row is the block's first or last.
    pub fn move_within_block(
        &self,
        position: usize,
        x: Pixels,
        direction: Vertical,
    ) -> Option<usize> {
        self.with_box(position, |text_box| {
            let row = text_box.layout.row_of(position - text_box.start);
            let row = match direction {
                Vertical::Up => row.checked_sub(1)?,
                Vertical::Down => Some(row + 1).filter(|row| *row < text_box.layout.rows.len())?,
            };
            let x = x - text_box.bounds.left();
            Some(text_box.start + text_box.layout.closest_on_row(row, x))
        })?
    }

    /// Enters the textblock starting at `start` from above or below, keeping to `x`.
    pub fn enter_block(&self, start: usize, x: Pixels, direction: Vertical) -> Option<usize> {
        self.with_box(start, |text_box| {
            let row = match direction {
                Vertical::Up => text_box.layout.rows.len() - 1,
                Vertical::Down => 0,
            };
            text_box.start
                + text_box
                    .layout
                    .closest_on_row(row, x - text_box.bounds.left())
        })
    }

    /// Both ends of the visual row holding a position.
    pub fn row_ends(&self, position: usize) -> Option<Range<usize>> {
        self.with_box(position, |text_box| {
            let ends = text_box.layout.row_ends(position - text_box.start);
            text_box.start + ends.start..text_box.start + ends.end
        })
    }

    /// The area a range covers, for placing menus and the input method's window.
    pub fn range_bounds(&self, range: Range<usize>) -> Option<Bounds<Pixels>> {
        let from = self.caret(range.start)?;
        let to = self.caret(range.end)?;
        Some(from.union(&to))
    }
}
