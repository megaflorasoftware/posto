//! Which of the two main panes show, and how much room each has on the way
//! from one choice to another.

use crate::theme::GUTTER;
use crate::ui::Glide;
use gpui_kit::{px, Pixels};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneView {
    Editor,
    Combined,
    Preview,
}

impl PaneView {
    pub const ALL: [Self; 3] = [Self::Editor, Self::Combined, Self::Preview];

    pub fn label(self) -> &'static str {
        match self {
            Self::Editor => "Editor",
            Self::Combined => "Combined",
            Self::Preview => "Preview",
        }
    }
}

/// Everything about the panes comes from where the line between them is: `0` is
/// the left end, with only the preview, and `1` the right end, with only the
/// editor. `split` is where it is with both.
pub struct Panes {
    view: PaneView,
    glide: Option<Glide>,
}

impl Panes {
    pub fn new() -> Self {
        Self {
            view: PaneView::Combined,
            glide: None,
        }
    }

    pub fn view(&self) -> PaneView {
        self.view
    }

    /// Changes the panes, at once unless `glide`.
    pub fn show(&mut self, view: PaneView, split: f32, glide: bool, now: Instant) {
        if self.view == view {
            return;
        }
        let from = self.line(split);
        self.view = view;
        self.glide = glide.then(|| match self.target(split) < from {
            // The preview is what gets the room.
            true => Glide::making_room(from, now),
            false => Glide::new(from, now),
        });
    }

    /// Moves the line along. Returns whether it needs another frame after this.
    pub fn advance(&mut self, split: f32, now: Instant) -> bool {
        let target = self.target(split);
        let moving = self
            .glide
            .as_mut()
            .is_some_and(|glide| glide.advance(target, now));
        if !moving {
            self.glide = None;
        }
        moving
    }

    /// Whether the panes are as in `view`, and not still on their way there.
    pub fn rests_at(&self, view: PaneView) -> bool {
        self.view == view && self.glide.is_none()
    }

    /// Where the line is now.
    pub fn line(&self, split: f32) -> f32 {
        self.glide
            .as_ref()
            .map_or(self.target(split), |glide| glide.value)
    }

    /// Where the line ends up.
    pub fn target(&self, split: f32) -> f32 {
        match self.view {
            PaneView::Editor => 1.,
            PaneView::Combined => split,
            PaneView::Preview => 0.,
        }
    }
}

/// The empty space right of the editor: its half of the gutter between the
/// panes, or a whole one at the window's edge.
pub fn editor_margin(line: f32, split: f32) -> Pixels {
    half_to_whole((line - split) / (1. - split))
}

/// The empty space left of the preview.
pub fn preview_margin(line: f32, split: f32) -> Pixels {
    half_to_whole(1. - line / split)
}

fn half_to_whole(alone: f32) -> Pixels {
    GUTTER * (0.5 + 0.5 * alone.clamp(0., 1.))
}

/// How far the sidebars' color reaches over what slides out beside them.
const SHADE: Pixels = px(44.);

/// The same for something of which `shown`, from 0 to 1, is still there. In
/// place there's none, so it covers nothing that isn't moving.
pub fn shade_width(shown: f32) -> Pixels {
    // It's there in full for all but the ends of the way.
    let near = shown.min(1. - shown).max(0.);
    SHADE * (near * 8.).min(1.)
}

/// How wide the preview's frame is. A pane keeps the width it has beside the
/// other while it slides out, rather than getting squeezed.
pub fn preview_frame(line: f32, split: f32, room: Pixels) -> Pixels {
    let width = room * (1. - line).max(1. - split);
    (width - preview_margin(line, split) - GUTTER).max(px(0.))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::GLIDE;

    #[test]
    fn both_panes_get_the_same_width_at_half() {
        let editor = px(1000.) * 0.5 - GUTTER - editor_margin(0.5, 0.5);
        assert_eq!(editor, preview_frame(0.5, 0.5, px(1000.)));
        assert_eq!(editor, px(482.));
    }

    #[test]
    fn a_pane_alone_has_a_gutter_on_both_sides() {
        assert_eq!(editor_margin(1., 0.5), GUTTER);
        assert_eq!(preview_margin(0., 0.5), GUTTER);
        assert_eq!(preview_frame(0., 0.5, px(1000.)), px(1000.) - GUTTER * 2.);
        // Out of the window, the preview is as wide as it was in it.
        assert_eq!(
            preview_frame(1., 0.5, px(1000.)),
            preview_frame(0.5, 0.5, px(1000.))
        );
    }

    #[test]
    fn shades_only_what_is_on_its_way() {
        assert_eq!(shade_width(0.), px(0.));
        assert_eq!(shade_width(1.), px(0.));
        assert_eq!(shade_width(0.5), SHADE);
        assert!(shade_width(0.05) < SHADE && shade_width(0.95) > px(0.));
    }

    #[test]
    fn moves_the_line_and_can_be_turned_around() {
        let start = Instant::now();
        let mut panes = Panes::new();
        assert_eq!(panes.line(0.5), 0.5);

        panes.show(PaneView::Editor, 0.5, true, start);
        assert_eq!(panes.line(0.5), 0.5);
        assert!(panes.advance(0.5, start + GLIDE / 2));
        let midway = panes.line(0.5);
        assert!(midway > 0.5 && midway < 1.);
        assert!(!panes.rests_at(PaneView::Editor));

        panes.show(PaneView::Preview, 0.5, true, start + GLIDE / 2);
        assert_eq!(panes.line(0.5), midway);
        assert!(!panes.advance(0.5, start + GLIDE * 2));
        assert_eq!(panes.line(0.5), 0.);
        assert!(panes.rests_at(PaneView::Preview));
    }
}
