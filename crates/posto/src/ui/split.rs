use crate::theme::{ActiveColors as _, Token};
use gpui_kit::{prelude::*, *};

/// A divider position stored as a share of its container, so panes keep their
/// proportions when the window resizes.
pub struct Split {
    percent: f32,
    min: f32,
    max: f32,
    /// The share is of the pane right of the divider.
    from_right: bool,
    dragging: bool,
    /// From the panes' edge to where it was grabbed, so it doesn't jump there.
    grab: Pixels,
    container: Bounds<Pixels>,
}

impl Split {
    pub fn new(percent: f32, min: f32, max: f32) -> Self {
        Self {
            percent,
            min,
            max,
            from_right: false,
            dragging: false,
            grab: px(0.),
            container: Bounds::default(),
        }
    }

    /// Sizes the pane right of the divider instead of the one left of it.
    pub fn sizing_right(mut self) -> Self {
        self.from_right = true;
        self
    }

    pub fn sizes_right(&self) -> bool {
        self.from_right
    }

    pub fn width(&self) -> DefiniteLength {
        relative(self.percent / 100.)
    }

    /// The same as a number from 0 to 1.
    pub fn share(&self) -> f32 {
        self.percent / 100.
    }

    /// The same in pixels, as of when the container was last drawn.
    pub fn length(&self) -> Pixels {
        self.container.size.width * (self.percent / 100.)
    }

    /// The width of both panes together, as of when they were last drawn.
    pub fn room(&self) -> Pixels {
        self.container.size.width
    }

    /// How far `x` is from the container's edge that the size counts from.
    fn reach(&self, x: Pixels) -> Pixels {
        match self.from_right {
            true => self.container.right() - x,
            false => x - self.container.left(),
        }
    }

    fn grab(&mut self, x: Pixels, cx: &mut Context<Self>) {
        self.dragging = true;
        self.grab = self.reach(x) - self.length();
        cx.notify();
    }

    fn drag_to(&mut self, x: Pixels, cx: &mut Context<Self>) {
        if self.container.size.width <= px(0.) {
            return;
        }
        let share = (self.reach(x) - self.grab) / self.container.size.width * 100.;
        self.percent = share.clamp(self.min, self.max);
        cx.notify();
    }
}

/// The width of a [`divider`].
pub const DIVIDER: Pixels = px(1.);

/// The 1px line between two panes, with a wider area to grab. Put it inside the
/// split's container, which it measures. In the panes' own `color` it only shows
/// while it's used.
pub fn divider(id: &'static str, split: &Entity<Split>, color: Hsla, cx: &App) -> impl IntoElement {
    let dragging = split.read(cx).dragging;
    let color = if dragging {
        cx.color(Token::InteractiveAccent)
    } else {
        color
    };
    let active = cx.color(Token::InteractiveAccent);
    div()
        .relative()
        .flex_none()
        .w(DIVIDER)
        .h_full()
        .bg(color)
        .child(
            div()
                .id(id)
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(-3.))
                .w(px(7.))
                .cursor_col_resize()
                .occlude()
                .group(id)
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(2.))
                        .w(px(3.))
                        .when(dragging, |line| line.bg(active))
                        .group_hover(id, move |style| style.bg(active)),
                )
                .on_mouse_down(MouseButton::Left, {
                    let split = split.clone();
                    move |event, _, cx| {
                        split.update(cx, |split, cx| split.grab(event.position.x, cx))
                    }
                }),
        )
}

/// A grip to move the split by, for the empty space of `width` between two
/// panes. Put it inside the split's container, over the panes.
pub fn split_handle(
    id: &'static str,
    split: &Entity<Split>,
    width: Pixels,
    cx: &App,
) -> impl IntoElement {
    let state = split.read(cx);
    let split = split.clone();
    grip(id, state.dragging, cx)
        .left(state.width())
        .ml(-width / 2.)
        .w(width)
        .on_mouse_down(MouseButton::Left, move |event, _, cx| {
            split.update(cx, |split, cx| split.grab(event.position.x, cx))
        })
}

/// A short bar in the middle of a strip as high as its parent, to drag
/// sideways. The caller gives it its place and width.
pub fn grip(id: &'static str, dragging: bool, cx: &App) -> Stateful<Div> {
    let active = cx.color(Token::InteractiveAccent);
    let color = match dragging {
        true => active,
        false => cx.color(Token::BackgroundModifierBorderHover),
    };
    div()
        .id(id)
        .group(id)
        .absolute()
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .justify_center()
        .cursor_col_resize()
        .occlude()
        .child(
            div()
                .w(px(4.))
                .h(px(40.))
                .rounded_full()
                .bg(color)
                .group_hover(id, move |bar| bar.bg(active)),
        )
}

/// Measures the split's container and, during a drag, covers it so panes that
/// capture the mouse (the preview's web page) can't swallow the motion.
pub fn drag_layer(split: &Entity<Split>, cx: &App) -> impl IntoElement {
    let measured = split.clone();
    let dragging = split.read(cx).dragging;
    let moved = split.clone();
    let released = split.clone();
    div()
        .absolute()
        .inset_0()
        .child(
            canvas(
                move |bounds, _, cx| measured.update(cx, |split, _| split.container = bounds),
                |_, _, _, _| {},
            )
            .size_full(),
        )
        .when(dragging, |layer| {
            layer
                .occlude()
                .cursor_col_resize()
                .on_mouse_move(move |event, _, cx| {
                    moved.update(cx, |split, cx| split.drag_to(event.position.x, cx))
                })
                .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                    released.update(cx, |split, cx| {
                        split.dragging = false;
                        cx.notify();
                    })
                })
        })
}
