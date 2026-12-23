use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{prelude::*, *};

/// A divider position stored as a share of its container, so panes keep their
/// proportions when the window resizes.
pub struct Split {
    pub percent: f32,
    min: f32,
    max: f32,
    /// The share is of the pane right of the divider.
    from_right: bool,
    dragging: bool,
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

    /// The same in pixels, as of when the container was last drawn.
    pub fn length(&self) -> Pixels {
        self.container.size.width * (self.percent / 100.)
    }

    fn drag_to(&mut self, x: Pixels, cx: &mut Context<Self>) {
        if self.container.size.width <= px(0.) {
            return;
        }
        let length = match self.from_right {
            true => self.container.right() - x,
            false => x - self.container.left(),
        };
        let share = length / self.container.size.width * 100.;
        self.percent = share.clamp(self.min, self.max);
        cx.notify();
    }
}

/// The 1px line between two panes, with a wider area to grab. Put it inside the
/// split's container, which it measures. In the panes' own `color` it only shows
/// while it's used.
pub fn divider(id: &'static str, split: &Entity<Split>, color: Hsla, cx: &App) -> impl IntoElement {
    let dragging = split.read(cx).dragging;
    let color = if dragging {
        cx.theme().drag_border
    } else {
        color
    };
    let active = cx.theme().drag_border;
    div()
        .relative()
        .flex_none()
        .w(px(1.))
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
                    move |_, _, cx| {
                        split.update(cx, |split, cx| {
                            split.dragging = true;
                            cx.notify();
                        })
                    }
                }),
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
