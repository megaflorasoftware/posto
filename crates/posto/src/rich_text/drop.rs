//! Where something dragged over the document would land.

use super::text_block::TextBoxes;
use gpui_kit::*;
use posto_richtext::commands::media::is_draggable_body_node;
use posto_richtext::model::{Node, NodeKind};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

const CARET: Pixels = px(3.);
/// How much of a container's top and bottom is still beside it, not in it.
const EDGE: Pixels = px(12.);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropLocation {
    pub position: usize,
    /// Between two blocks, rather than in a line of text.
    pub block_boundary: bool,
    /// The line to draw there, in window coordinates.
    pub caret: Bounds<Pixels>,
}

#[derive(Clone, Copy, Default)]
struct NodeBox {
    bounds: Bounds<Pixels>,
    /// A card's header. The rest of the card belongs to what is inside it.
    header: Option<Bounds<Pixels>>,
}

/// Where the draggable nodes are in the last frame, by document position.
#[derive(Clone, Default)]
pub struct NodeBoxes(Rc<RefCell<BTreeMap<usize, NodeBox>>>);

impl NodeBoxes {
    /// Call before drawing a new frame.
    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    /// Put inside a node's element to record where it is.
    pub fn record(&self, position: usize, header: bool) -> impl IntoElement {
        let boxes = self.0.clone();
        let record = move |bounds: Bounds<Pixels>, _: &mut Window, _: &mut App| {
            let mut boxes = boxes.borrow_mut();
            let node = boxes.entry(position).or_default();
            if header {
                node.header = Some(bounds);
            } else {
                node.bounds = bounds;
            }
        };
        canvas(record, |_, _, _, _| {}).absolute().inset_0()
    }

    pub fn bounds(&self, position: usize) -> Option<Bounds<Pixels>> {
        self.0.borrow().get(&position).map(|node| node.bounds)
    }

    #[cfg(test)]
    fn put(&self, position: usize, bounds: Bounds<Pixels>) {
        let node = NodeBox {
            bounds,
            header: None,
        };
        self.0.borrow_mut().insert(position, node);
    }

    fn area(&self, range: &Range<usize>) -> Option<Bounds<Pixels>> {
        let boxes = self.0.borrow();
        let nodes = boxes.range(range.clone()).map(|(_, node)| node.bounds);
        nodes.reduce(|a, b| a.union(&b))
    }
}

/// A draggable node that something can be dropped beside.
#[derive(Clone, Debug)]
struct Neighbor {
    range: Range<usize>,
    bounds: Bounds<Pixels>,
    /// The part that counts as being over the node.
    hit: Bounds<Pixels>,
    /// For a node that stands on its own, the block it fills.
    block: Option<Range<usize>>,
    /// The depth and start of what holds it.
    parent: (usize, usize),
}

/// `source` is the node being dragged, when it comes from this document.
pub fn locate(
    doc: &Arc<Node>,
    nodes: &NodeBoxes,
    text: &TextBoxes,
    content: Bounds<Pixels>,
    pointer: Point<Pixels>,
    source: Option<usize>,
) -> Option<DropLocation> {
    let neighbors: Vec<_> = nodes
        .0
        .borrow()
        .iter()
        .filter(|(position, _)| Some(**position) != source)
        .filter_map(|(position, node)| neighbor(doc, *position, node))
        .collect();
    let blank = |range: Range<usize>| {
        let between = doc.text_between(range.start, range.end, Some("\n"), Some("\u{FFFC}"));
        between.replace('\u{FFFC}', "").trim().is_empty()
    };
    if let Some(location) = beside_node(&neighbors, pointer, content, blank) {
        return Some(location);
    }
    let position = text.position_at(pointer).unwrap_or(doc.content_size());
    let dragged = source.and_then(|source| doc.node_at(source));
    if let Some(node) = dragged.filter(|node| node.is_block()) {
        let area = |range: Range<usize>| match (nodes.area(&range), text.area(&range)) {
            (Some(a), Some(b)) => Some(a.union(&b)),
            (a, b) => a.or(b),
        };
        if let Some(location) = nearest_boundary(doc, position, node.kind, pointer.y, content, area)
        {
            return Some(location);
        }
    }
    let line = text.caret(position)?;
    Some(DropLocation {
        position,
        block_boundary: false,
        caret: Bounds::new(line.origin, size(CARET, line.size.height.max(px(18.)))),
    })
}

/// Where a dragged component would land.
///
/// Only places between whole blocks count, never one in a line of text or in
/// the text of another component: those take components, but nobody means
/// them. What's around the pointer decides which container it is, and the
/// nearest child in there on which side of it. Returns the container too, to
/// show where that is.
pub fn locate_block(
    doc: &Arc<Node>,
    nodes: &NodeBoxes,
    text: &TextBoxes,
    content: Bounds<Pixels>,
    pointer: Point<Pixels>,
    source: usize,
    is_container: impl Fn(&Node) -> bool,
) -> Option<(DropLocation, Option<Bounds<Pixels>>)> {
    let dragged = doc.node_at(source)?;
    let moving = source..source + dragged.node_size();
    let area = |range: Range<usize>| match (nodes.area(&range), text.area(&range)) {
        (Some(a), Some(b)) => Some(a.union(&b)),
        (a, b) => a.or(b),
    };
    let mut holder: (&Node, usize, Option<Bounds<Pixels>>) = (doc, 0, None);
    'inner: loop {
        let mut position = holder.1;
        for child in &holder.0.content {
            let here = position;
            position += child.node_size();
            if child.kind != NodeKind::MdxComponent || !is_container(child) || here == source {
                continue;
            }
            let Some(bounds) = area(here..position) else {
                continue;
            };
            // Its edges still count as outside of it.
            let inner = Bounds::from_corners(
                point(content.left(), bounds.top() + EDGE),
                point(content.right(), bounds.bottom() - EDGE),
            );
            if !inner.contains(&pointer) {
                continue;
            }
            let mut start = here + 1;
            let mut slots = Vec::new();
            for slot in &child.content {
                if slot.can_replace_with(0, 0, dragged.kind, None) {
                    let area = area(start..start + slot.node_size());
                    let away = area.map_or(f32::MAX, |area| {
                        let y = pointer.y;
                        (area.top() - y).max(y - area.bottom()).max(px(0.)).as_f32()
                    });
                    slots.push((away, slot, start + 1));
                }
                start += slot.node_size();
            }
            // The one the pointer is on, or else the nearest.
            let nearest = slots.into_iter().min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((_, slot, start)) = nearest {
                holder = (slot, start, Some(bounds));
                continue 'inner;
            }
        }
        break;
    }
    let (parent, start, bounds) = holder;
    let mut position = start;
    let mut children = Vec::with_capacity(parent.content.len());
    for child in &parent.content {
        let range = position..position + child.node_size();
        position = range.end;
        if let Some(bounds) = area(range.clone()) {
            children.push((range, bounds));
        }
    }
    let distance = |bounds: &Bounds<Pixels>| {
        let past = |value: Pixels, low: Pixels, high: Pixels| {
            (low - value).max(value - high).max(px(0.)).as_f32()
        };
        let x = past(pointer.x, bounds.left(), bounds.right());
        let y = past(pointer.y, bounds.top(), bounds.bottom());
        x * x + y * y
    };
    let nearest = (0..children.len())
        .min_by(|a, b| distance(&children[*a].1).total_cmp(&distance(&children[*b].1)))?;
    let (range, near) = &children[nearest];
    let beside = |other: Option<&(Range<usize>, Bounds<Pixels>)>| {
        other.is_some_and(|(_, other)| {
            let overlap = other.bottom().min(near.bottom()) - other.top().max(near.top());
            overlap > near.size.height * 0.5
        })
    };
    let previous = nearest.checked_sub(1).and_then(|index| children.get(index));
    let next = children.get(nearest + 1);
    let across = beside(previous) || beside(next);
    let before = match across {
        true => pointer.x < near.center().x,
        false => pointer.y < near.center().y,
    };
    let position = if before { range.start } else { range.end };
    let other = if before { previous } else { next };
    let caret = if across {
        let edge = if before { near.left() } else { near.right() };
        let x = match other.filter(|_| beside(other)) {
            Some((_, other)) if before => (other.right() + edge) / 2.,
            Some((_, other)) => (other.left() + edge) / 2.,
            None if before => edge - px(5.),
            None => edge + px(5.),
        };
        Bounds::new(
            point(x - CARET / 2., near.top()),
            size(CARET, near.size.height),
        )
    } else {
        let edge = if before { near.top() } else { near.bottom() };
        let y = match other {
            Some((_, other)) if before => (other.bottom() + edge) / 2.,
            Some((_, other)) => (other.top() + edge) / 2.,
            None => edge,
        };
        horizontal(*near, y, content)
    };
    // Back where it is, there's nothing to show.
    let stays = moving.start <= position && position <= moving.end;
    let location = DropLocation {
        position,
        block_boundary: true,
        caret: if stays { Bounds::default() } else { caret },
    };
    Some((location, bounds))
}

fn neighbor(doc: &Arc<Node>, position: usize, node_box: &NodeBox) -> Option<Neighbor> {
    let node = doc.node_at(position)?;
    if !is_draggable_body_node(node.kind) {
        return None;
    }
    let range = position..position + node.node_size();
    let resolved = doc.resolve(position).ok()?;
    let (parent, depth) = (resolved.parent(), resolved.depth());
    let alone = parent.kind == NodeKind::Paragraph && parent.child_count() == 1;
    let (block, depth) = if node.is_block() {
        (Some(range.clone()), depth)
    } else if alone {
        let paragraph = resolved.before(depth)..resolved.after(depth);
        (Some(paragraph), depth.saturating_sub(1))
    } else {
        (None, depth)
    };
    Some(Neighbor {
        range,
        bounds: node_box.bounds,
        hit: node_box.header.unwrap_or(node_box.bounds),
        block,
        parent: (depth, resolved.start(depth)),
    })
}

/// Next to a node, or between two that have nothing but space between them.
fn beside_node(
    nodes: &[Neighbor],
    pointer: Point<Pixels>,
    content: Bounds<Pixels>,
    blank: impl Fn(Range<usize>) -> bool,
) -> Option<DropLocation> {
    let mut siblings: BTreeMap<(usize, usize), Vec<&Neighbor>> = BTreeMap::new();
    for node in nodes {
        siblings.entry(node.parent).or_default().push(node);
    }
    let mut best: Option<(usize, Pixels, DropLocation)> = None;
    for ((depth, _), siblings) in siblings {
        for pair in siblings.windows(2) {
            let (left, right) = (pair[0], pair[1]);
            if !blank(left.range.end..right.range.start) {
                continue;
            }
            let Some((distance, location)) = between(left, right, pointer, content) else {
                continue;
            };
            // What is nested deepest wins, then what is nearest.
            let better = best
                .as_ref()
                .is_none_or(|(at, nearest, _)| depth > *at || distance < *nearest);
            if better {
                best = Some((depth, distance, location));
            }
        }
    }
    if let Some((_, _, location)) = best {
        return Some(location);
    }
    let area = |node: &Neighbor| node.bounds.size.width.as_f32() * node.bounds.size.height.as_f32();
    let over = nodes
        .iter()
        .filter(|node| node.hit.contains(&pointer))
        .min_by(|a, b| {
            let depths = b.parent.0.cmp(&a.parent.0);
            depths.then(area(a).total_cmp(&area(b)))
        })?;
    let bounds = over.bounds;
    if over.block.is_some() || bounds.size.width >= content.size.width * 0.45 {
        let before = pointer.y < over.hit.center().y;
        let place = over.block.as_ref().unwrap_or(&over.range);
        return Some(DropLocation {
            position: if before { place.start } else { place.end },
            block_boundary: over.block.is_some(),
            caret: horizontal(
                bounds,
                if before {
                    bounds.top()
                } else {
                    bounds.bottom()
                },
                content,
            ),
        });
    }
    let before = pointer.x < bounds.center().x;
    let x = if before {
        bounds.left()
    } else {
        bounds.right()
    };
    Some(DropLocation {
        position: if before {
            over.range.start
        } else {
            over.range.end
        },
        block_boundary: false,
        caret: Bounds::new(
            point(x, bounds.top()),
            size(CARET, bounds.size.height.max(px(18.))),
        ),
    })
}

/// The place between two neighbours if the pointer is there, and how far off it
/// is.
fn between(
    left: &Neighbor,
    right: &Neighbor,
    pointer: Point<Pixels>,
    content: Bounds<Pixels>,
) -> Option<(Pixels, DropLocation)> {
    let within = |value: Pixels, a: Pixels, b: Pixels, slack: Pixels| {
        value >= a.min(b) - slack && value <= a.max(b) + slack
    };
    let (a, b) = (left.bounds, right.bounds);
    let both = a.union(&b);
    let overlap = a.bottom().min(b.bottom()) - a.top().max(b.top());
    if overlap >= a.size.height.min(b.size.height) * 0.4 {
        // In one row.
        let x = (a.right() + b.left()) / 2.;
        let here = within(pointer.x, a.center().x, b.center().x, px(0.))
            && within(pointer.y, both.top(), both.bottom(), px(12.));
        return here.then(|| {
            let location = DropLocation {
                position: right.range.start,
                block_boundary: false,
                caret: Bounds::new(point(x, both.top()), size(CARET, both.size.height)),
            };
            ((pointer.x - x).abs(), location)
        });
    }
    let y = (a.bottom() + b.top()) / 2.;
    let here = within(pointer.y, a.center().y, b.center().y, px(0.))
        && within(pointer.x, both.left(), both.right(), px(24.));
    here.then(|| {
        let block = right.block.as_ref();
        let location = DropLocation {
            position: block.map_or(right.range.start, |block| block.start),
            block_boundary: block.is_some(),
            caret: horizontal(both, y, content),
        };
        ((pointer.y - y).abs(), location)
    })
}

/// The closest place between blocks that takes this kind of node.
fn nearest_boundary(
    doc: &Arc<Node>,
    position: usize,
    kind: NodeKind,
    y: Pixels,
    content: Bounds<Pixels>,
    area: impl Fn(Range<usize>) -> Option<Bounds<Pixels>>,
) -> Option<DropLocation> {
    let resolved = doc.resolve(position).ok()?;
    (0..=resolved.depth()).rev().find_map(|depth| {
        let parent = resolved.node(depth);
        let index = resolved
            .index(depth)
            .min(parent.child_count().checked_sub(1)?);
        let start = resolved.pos_at_index(index, depth);
        let bounds = area(start..start + parent.content[index].node_size())?;
        let before = y < bounds.center().y;
        let index = if before { index } else { index + 1 };
        parent
            .can_replace_with(index, index, kind, None)
            .then(|| DropLocation {
                position: resolved.pos_at_index(index, depth),
                block_boundary: true,
                caret: horizontal(
                    bounds,
                    if before {
                        bounds.top()
                    } else {
                        bounds.bottom()
                    },
                    content,
                ),
            })
    })
}

/// A line across `span`, no wider than the document.
fn horizontal(span: Bounds<Pixels>, y: Pixels, content: Bounds<Pixels>) -> Bounds<Pixels> {
    let left = span.left().max(content.left());
    let right = span.right().min(content.right());
    Bounds::new(
        point(left, y - CARET / 2.),
        size((right - left).max(px(24.)), CARET),
    )
}

#[cfg(test)]
mod tests {
    use super::{beside_node, locate_block, nearest_boundary, Neighbor, NodeBoxes, TextBoxes};
    use gpui_kit::{point, px, size, Bounds, Pixels};
    use posto_richtext::document::LoadedBody;
    use posto_richtext::markdown::BodySyntax;
    use posto_richtext::model::NodeKind;
    use std::ops::Range;

    fn rect(left: f32, top: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(left), px(top)), size(px(width), px(height)))
    }

    fn inline(range: Range<usize>, bounds: Bounds<Pixels>) -> Neighbor {
        Neighbor {
            range,
            bounds,
            hit: bounds,
            block: None,
            parent: (0, 0),
        }
    }

    fn block(range: Range<usize>, bounds: Bounds<Pixels>, parent: (usize, usize)) -> Neighbor {
        Neighbor {
            block: Some(range.clone()),
            parent,
            ..inline(range, bounds)
        }
    }

    #[test]
    fn drops_between_images_in_a_row() {
        let images = [
            inline(2..3, rect(10., 20., 80., 60.)),
            inline(3..4, rect(110., 20., 80., 60.)),
        ];
        let content = rect(0., 0., 220., 200.);
        let at = point(px(100.), px(50.));
        let location = beside_node(&images, at, content, |_| true).unwrap();
        assert_eq!(location.position, 3);
        assert_eq!(location.caret, rect(100., 20., 3., 60.));
        assert!(!location.block_boundary);
        // With text between them, the gap isn't theirs.
        assert_eq!(beside_node(&images, at, content, |_| false), None);
    }

    #[test]
    fn drops_between_stacked_images() {
        let images = [
            inline(2..3, rect(10., 20., 180., 80.)),
            inline(3..4, rect(10., 120., 180., 80.)),
        ];
        let content = rect(0., 0., 220., 240.);
        let location = beside_node(&images, point(px(100.), px(110.)), content, |_| true).unwrap();
        assert_eq!(location.position, 3);
        assert_eq!(location.caret, rect(10., 108.5, 180., 3.));
    }

    #[test]
    fn prefers_the_innermost_gap() {
        let card = Neighbor {
            hit: rect(0., 0., 220., 32.),
            ..block(1..31, rect(0., 0., 220., 300.), (0, 0))
        };
        let nodes = [
            card,
            block(3..8, rect(20., 60., 180., 70.), (2, 2)),
            block(8..13, rect(20., 150., 180., 70.), (2, 2)),
        ];
        let content = rect(0., 0., 220., 320.);
        let location = beside_node(&nodes, point(px(110.), px(140.)), content, |_| true).unwrap();
        assert_eq!(location.position, 8);
        assert!(location.block_boundary);
        // A card takes drops around it only by its header.
        let around = |y| beside_node(&nodes[..1], point(px(110.), px(y)), content, |_| true);
        assert_eq!(around(5.).unwrap().position, 1);
        assert_eq!(around(28.).unwrap().position, 31);
        assert_eq!(around(100.), None);
    }

    #[test]
    fn small_images_are_dropped_beside_and_wide_ones_around() {
        let content = rect(0., 0., 220., 200.);
        let at = |bounds, x, y| {
            let image = [inline(4..5, bounds)];
            beside_node(&image, point(px(x), px(y)), content, |_| true).unwrap()
        };
        let small = rect(10., 10., 40., 40.);
        assert_eq!(at(small, 15., 45.).position, 4);
        assert_eq!(at(small, 45., 15.).position, 5);
        let wide = rect(10., 10., 200., 40.);
        assert_eq!(at(wide, 15., 45.).position, 5);
        assert_eq!(at(wide, 205., 15.).position, 4);
    }

    fn holds(node: &posto_richtext::model::Node) -> bool {
        posto_engine::body::components::is_container(node, false)
    }

    /// Two cards side by side in a grid, with a third below the grid.
    fn grid() -> (std::sync::Arc<posto_richtext::model::Node>, NodeBoxes) {
        let options = &BodySyntax::for_path("post.mdx");
        let body =
            "<Grid>\n<Card>\n\none\n\n</Card>\n\n<Card>\n\ntwo\n\n</Card>\n</Grid>\n\n<Card />";
        let doc = LoadedBody::load(body, options).doc;
        let boxes = NodeBoxes::default();
        let grid = doc.content[0].node_size();
        let card = doc.content[0].content[0].content[0].node_size();
        boxes.put(0, rect(0., 0., 210., 100.));
        boxes.put(2, rect(0., 0., 100., 100.));
        boxes.put(2 + card, rect(110., 0., 100., 100.));
        boxes.put(grid, rect(0., 120., 210., 40.));
        (doc, boxes)
    }

    #[test]
    fn components_land_beside_others_in_a_grid() {
        let (doc, boxes) = grid();
        let outside = doc.content[0].node_size();
        let card = doc.content[0].content[0].content[0].node_size();
        let content = rect(0., 0., 210., 200.);
        let at = |x, y| {
            let text = TextBoxes::default();
            let at = point(px(x), px(y));
            locate_block(&doc, &boxes, &text, content, at, outside, holds).unwrap()
        };
        let (left, holder) = at(10., 50.);
        assert_eq!(left.position, 2);
        assert_eq!(holder, Some(rect(0., 0., 210., 100.)));
        // Between the two, whichever is nearer, and never in their text.
        assert_eq!(at(90., 50.).0.position, 2 + card);
        assert_eq!(at(120., 50.).0.position, 2 + card);
        assert_eq!(at(120., 50.).0.caret, rect(103.5, 0., 3., 100.));
        assert_eq!(at(200., 50.).0.position, 2 + 2 * card);
        // The grid's own edge is outside of it.
        assert_eq!((at(10., 5.).0.position, at(10., 5.).1), (0, None));
    }

    #[test]
    fn a_component_over_itself_stays() {
        let (doc, boxes) = grid();
        let content = rect(0., 0., 210., 200.);
        let text = TextBoxes::default();
        let over = point(px(20.), px(50.));
        let (location, _) = locate_block(&doc, &boxes, &text, content, over, 2, holds).unwrap();
        assert_eq!(location.caret, Bounds::default());
    }

    #[test]
    fn blocks_land_between_blocks() {
        let options = &BodySyntax::for_path("post.md");
        let doc = LoadedBody::load("one\n\n- two\n- three\n\nfour", options).doc;
        let list = doc.content[0].node_size();
        let content = rect(0., 0., 200., 400.);
        // Each position is ten pixels down.
        let area = |range: Range<usize>| {
            let (top, bottom) = (range.start as f32 * 10., range.end as f32 * 10.);
            Some(rect(0., top, 200., bottom - top))
        };
        let drop = |position: usize| {
            let y = px(position as f32 * 10.);
            let kind = NodeKind::BlockImage;
            nearest_boundary(&doc, position, kind, y, content, area).unwrap()
        };
        assert_eq!(drop(1).position, 0);
        assert_eq!(drop(4).position, list);
        // An item can't start with an image, but it can end with one.
        let first_item = list + 1;
        let end = first_item + doc.content[1].content[0].node_size() - 1;
        assert_eq!(drop(end - 1).position, end);
    }
}
