//! How wide the previewed page is, to try a site at the sizes of other devices.

use super::WebPreview;
use crate::ui::{grip, icon_toggle, Glide};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, Disableable as _};
use gpui_kit::{prelude::*, *};
use std::time::Instant;

/// Page widths the edges catch on while dragging.
const DEVICES: [(f32, &str); 3] = [(MOBILE, "Mobile"), (TABLET, "Tablet"), (1024., "Laptop")];
const MOBILE: f32 = 390.;
const TABLET: f32 = 768.;
/// Below this width the toolbar has no room for all of the address.
const NARROW: f32 = 560.;
const MIN_WIDTH: f32 = 320.;
/// How near a width has to be to catch.
const CATCH: f32 = 14.;
/// The window's border, which isn't part of the page.
const BORDERS: f32 = 2.;
/// Beside the window, as a page that is always on top would cover it there.
const HANDLE_WIDTH: Pixels = px(9.);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

struct Drag {
    side: Side,
    /// From the window's edge to where it was grabbed, so it doesn't jump there.
    grab: f32,
}

/// The width chosen for the page. The window around it stays centered, so
/// pulling on one side moves the other just as far.
#[derive(Default)]
pub struct PageWidth {
    /// As wide as there is room for when `None`. See [`Self::wanted`].
    chosen: Option<f32>,
    /// Whether the page is shown without the editor beside it.
    alone: bool,
    /// Whether the page's edges can be dragged.
    draggable: bool,
    drag: Option<Drag>,
    /// On the way to the chosen width.
    glide: Option<Glide>,
    /// The width the container is getting, while it's on the move.
    coming: Option<f32>,
    container: Bounds<Pixels>,
}

impl PageWidth {
    fn available(&self) -> f32 {
        (f32::from(self.container.size.width) - BORDERS).max(0.)
    }

    /// The chosen width, if it counts here. One that no button stands for is
    /// only for the page alone: beside the editor, the page fills its pane.
    fn wanted(&self) -> Option<f32> {
        self.chosen
            .filter(|width| self.alone || [MOBILE, TABLET].contains(width))
    }

    /// The wanted width, as far as there is room for it.
    fn target(&self) -> f32 {
        let available = self.available();
        self.wanted()
            .map_or(available, |width| width.min(available))
    }

    /// The same once the container stops moving.
    fn settled(&self) -> f32 {
        let available = match self.coming {
            Some(width) => width - BORDERS,
            None => self.available(),
        };
        self.wanted()
            .map_or(available, |width| width.min(available))
    }

    /// The width the page is shown at.
    fn current(&self) -> f32 {
        match &self.glide {
            Some(glide) => glide.value.min(self.available()),
            None => self.target(),
        }
    }

    /// Says how wide the container will be once it stops moving, if it is.
    pub fn expect(&mut self, coming: Option<Pixels>) {
        self.coming = coming.map(f32::from);
    }

    /// Sets whether the page is shown without the editor, which changes what
    /// widths it can have. Say how wide the container will be before this.
    pub fn set_alone(&mut self, alone: bool, glide: bool, now: Instant) {
        let (from, before) = (self.current(), self.wanted());
        self.alone = alone;
        if self.wanted() != before {
            self.leave(from, glide, now);
        }
    }

    /// Sets whether there are handles beside the page to drag its edges by.
    pub fn set_draggable(&mut self, draggable: bool) {
        self.draggable = draggable;
        if !draggable {
            self.drag = None;
        }
    }

    /// The width to lay the page out at while the window around it grows. The
    /// page takes a moment to follow each change, which would show as a gap.
    fn layout_width(&self) -> Option<f32> {
        let target = self.settled();
        // A page that is always on top isn't cut off at the window's edge.
        (self.is_changing() && target > self.current() && !WebPreview::ALWAYS_ON_TOP)
            .then_some(target)
    }

    /// Whether the page isn't the same size or at the same place from one frame
    /// to the next.
    pub fn is_changing(&self) -> bool {
        self.glide.is_some() || self.drag.is_some() || self.coming.is_some()
    }

    /// Goes to a width from wherever the page is now, gradually if `glide`.
    fn go_to(&mut self, width: Option<f32>, glide: bool, now: Instant) {
        let from = self.current();
        self.chosen = width;
        self.drag = None;
        self.leave(from, glide, now);
    }

    /// Goes from a width to the wanted one.
    fn leave(&mut self, from: f32, glide: bool, now: Instant) {
        let target = self.settled();
        self.glide = (glide && from != target).then(|| match target > from {
            true => Glide::making_room(from, now),
            false => Glide::new(from, now),
        });
    }

    /// Moves a glide along. Returns whether it needs another frame after this.
    pub fn advance(&mut self, now: Instant) -> bool {
        let target = self.settled();
        let moving = self
            .glide
            .as_mut()
            .is_some_and(|glide| glide.advance(target, now));
        if !moving {
            self.glide = None;
        }
        moving
    }

    /// Whether the page takes all the room there is.
    fn fills(&self) -> bool {
        self.wanted().is_none_or(|width| width >= self.available())
    }

    /// Whether there is room to show the page at `width`.
    fn fits(&self, width: f32) -> bool {
        width < self.available()
    }

    pub fn is_narrow(&self) -> bool {
        self.current() < NARROW
    }

    /// Returns whether what depends on the container has to be drawn again.
    fn measured(&mut self, container: Bounds<Pixels>) -> bool {
        let before = self.container.size.width;
        self.container = container;
        before != container.size.width
    }

    /// From the middle of the container out to `x`, on this side.
    fn reach(&self, side: Side, x: Pixels) -> f32 {
        let right = f32::from(x - self.container.center().x);
        match side {
            Side::Left => -right,
            Side::Right => right,
        }
    }

    fn grab(&mut self, side: Side, x: Pixels) {
        let grab = self.reach(side, x) - (self.current() + BORDERS) / 2.;
        // The page stays at the width it had got to.
        if self.glide.is_some() {
            self.chosen = Some(self.current());
            self.glide = None;
        }
        self.drag = Some(Drag { side, grab });
    }

    fn drag_to(&mut self, x: Pixels) {
        let Some(drag) = &self.drag else { return };
        let width = (self.reach(drag.side, x) - drag.grab) * 2. - BORDERS;
        self.chosen = choose(width, self.available());
    }

    /// The page's width and the device it's typical of, during a drag.
    pub fn dragged_size(&self) -> Option<SharedString> {
        self.drag.as_ref()?;
        let width = self.current().round();
        let device = DEVICES.iter().find(|(device, _)| *device == width);
        Some(match device {
            Some((_, name)) => format!("{name} · {width} px").into(),
            None => format!("{width} px").into(),
        })
    }
}

/// The width to use when an edge is pulled to `width`, or `None` to fill.
fn choose(width: f32, available: f32) -> Option<f32> {
    if width >= available - CATCH || available <= MIN_WIDTH {
        return None;
    }
    let device = DEVICES
        .iter()
        .map(|(device, _)| *device)
        .find(|device| (device - width).abs() <= CATCH && *device < available);
    Some(device.unwrap_or_else(|| width.round().max(MIN_WIDTH)))
}

/// Centers the page's `window` at the chosen width, with a handle on each side
/// if it can be dragged.
pub fn resizable(
    page_width: &Entity<PageWidth>,
    window: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    let state = page_width.read(cx);
    let measured = page_width.clone();
    let dragging = state.drag.is_some();
    div()
        .relative()
        .size_full()
        .flex()
        .justify_center()
        .child(
            canvas(
                move |bounds, _, cx| {
                    if measured.update(cx, |width, _| width.measured(bounds)) {
                        // Not while the window is being drawn.
                        cx.defer(move |cx| measured.update(cx, |_, cx| cx.notify()));
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .child(
            div()
                .relative()
                .flex_none()
                .h_full()
                .max_w_full()
                .map(|frame| match state.wanted() {
                    _ if state.glide.is_some() => frame.w(px(state.current() + BORDERS)),
                    Some(width) => frame.w(px(width + BORDERS)),
                    None => frame.w_full(),
                })
                .child(window)
                .when(state.draggable, |frame| {
                    frame
                        .child(handle(page_width, Side::Left, cx))
                        .child(handle(page_width, Side::Right, cx))
                }),
        )
        .when(dragging, |area| area.child(drag_layer(page_width)))
}

/// The page as it goes inside the window.
pub fn fitted(page_width: &Entity<PageWidth>, page: impl IntoElement, cx: &App) -> Div {
    let width = page_width.read(cx).layout_width();
    div().size_full().overflow_hidden().child(
        div()
            .h_full()
            .map(|area| match width {
                Some(width) => area.w(px(width)),
                None => area.w_full(),
            })
            .child(page),
    )
}

/// Buttons for the common sizes. Those there is no room for are disabled.
pub fn device_buttons(page_width: &Entity<PageWidth>, cx: &App) -> impl IntoElement {
    let state = page_width.read(cx);
    let button = |id, icon, label, width: Option<f32>| {
        let on = match width {
            Some(_) => state.wanted() == width && !state.fills(),
            None => state.fills(),
        };
        let page_width = page_width.clone();
        icon_toggle(id, icon, label, on, cx)
            .disabled(width.is_some_and(|width| !state.fits(width)))
            .on_click(move |_, _, cx| {
                page_width.update(cx, |page_width, cx| {
                    page_width.go_to(width, !cx.reduce_motion(), Instant::now());
                    cx.notify();
                })
            })
    };
    h_flex()
        .flex_none()
        .gap_0p5()
        .child(button(
            "page-mobile",
            IconName::Smartphone,
            "Mobile",
            Some(MOBILE),
        ))
        .child(button(
            "page-tablet",
            IconName::Tablet,
            "Tablet",
            Some(TABLET),
        ))
        .child(button("page-desktop", IconName::Monitor, "Desktop", None))
}

fn handle(page_width: &Entity<PageWidth>, side: Side, cx: &App) -> impl IntoElement {
    let dragging = page_width
        .read(cx)
        .drag
        .as_ref()
        .is_some_and(|drag| drag.side == side);
    let id = match side {
        Side::Left => "page-width-left",
        Side::Right => "page-width-right",
    };
    let page_width = page_width.clone();
    grip(id, dragging, cx)
        .w(HANDLE_WIDTH)
        .map(|handle| match side {
            Side::Left => handle.left(-HANDLE_WIDTH),
            Side::Right => handle.right(-HANDLE_WIDTH),
        })
        .on_mouse_down(MouseButton::Left, move |event, _, cx| {
            page_width.update(cx, |width, cx| {
                if event.click_count == 2 {
                    width.go_to(None, !cx.reduce_motion(), Instant::now());
                } else {
                    width.grab(side, event.position.x);
                }
                cx.notify();
            })
        })
}

/// Follows the pointer anywhere in the window during a drag. It also covers the
/// page, which would keep the motion to itself.
fn drag_layer(page_width: &Entity<PageWidth>) -> impl IntoElement {
    let page_width = page_width.clone();
    div()
        .absolute()
        .inset_0()
        .occlude()
        .cursor_col_resize()
        .child(
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    let moved = page_width.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        moved.update(cx, |width, cx| {
                            if event.dragging() {
                                width.drag_to(event.position.x);
                            } else {
                                // Released where the window wasn't told of it.
                                width.drag = None;
                            }
                            cx.notify();
                        })
                    });
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                            page_width.update(cx, |width, cx| {
                                width.drag = None;
                                cx.notify();
                            })
                        }
                    });
                },
            )
            .size_full(),
        )
}

#[cfg(test)]
mod tests {
    use super::{choose, PageWidth, Side, MIN_WIDTH, MOBILE, TABLET};
    use crate::ui::GLIDE;
    use gpui_kit::{point, px, size, Bounds};
    use std::time::Instant;

    /// A container from 100 to 1302, which leaves 1200 for the page.
    fn page_width() -> PageWidth {
        PageWidth {
            container: Bounds::new(point(px(100.), px(0.)), size(px(1202.), px(800.))),
            alone: true,
            ..PageWidth::default()
        }
    }

    #[test]
    fn either_side_narrows_the_page_twice_as_far() {
        let mut width = page_width();
        width.grab(Side::Left, px(95.));
        width.drag_to(px(195.));
        assert_eq!(width.current(), 1000.);

        let mut width = page_width();
        width.grab(Side::Left, px(95.));
        width.drag_to(px(245.));
        assert_eq!(width.current(), 900.);

        let mut width = page_width();
        width.grab(Side::Right, px(1307.));
        width.drag_to(px(1157.));
        assert_eq!(width.current(), 900.);
    }

    #[test]
    fn grabbing_an_edge_does_not_move_it() {
        let mut width = page_width();
        width.chosen = Some(900.);
        width.grab(Side::Right, px(1157.));
        width.drag_to(px(1157.));
        assert_eq!(width.current(), 900.);
    }

    #[test]
    fn catches_on_devices_and_on_filling() {
        assert_eq!(choose(380., 1200.), Some(390.));
        assert_eq!(choose(775., 1200.), Some(768.));
        assert_eq!(choose(600.4, 1200.), Some(600.));
        assert_eq!(choose(1190., 1200.), None);
        assert_eq!(choose(1500., 1200.), None);
    }

    #[test]
    fn stays_usable_when_pulled_past_the_middle_or_out_of_room() {
        assert_eq!(choose(-200., 1200.), Some(MIN_WIDTH));
        assert_eq!(choose(100., 300.), None);

        let mut width = page_width();
        width.chosen = Some(768.);
        width.container.size.width = px(502.);
        assert_eq!(width.current(), 500.);
    }

    #[test]
    fn names_the_size_only_during_a_drag() {
        let mut width = page_width();
        width.chosen = Some(768.);
        assert_eq!(width.dragged_size(), None);
        width.grab(Side::Left, px(300.));
        assert_eq!(width.dragged_size(), Some("Tablet · 768 px".into()));
        width.chosen = Some(700.);
        assert_eq!(width.dragged_size(), Some("700 px".into()));
    }

    #[test]
    fn lets_go_once_the_edges_cannot_be_dragged() {
        let mut width = page_width();
        width.set_draggable(true);
        width.grab(Side::Right, px(1307.));
        width.drag_to(px(1157.));
        width.set_draggable(false);
        width.drag_to(px(1057.));
        assert!(!width.is_changing());
        assert_eq!(width.current(), 900.);
    }

    #[test]
    fn beside_the_editor_only_the_buttons_sizes_count() {
        let now = Instant::now();
        let mut width = page_width();
        width.chosen = Some(500.);
        width.set_alone(false, false, now);
        assert!(width.fills());
        assert_eq!(width.current(), 1200.);

        // It's still there for the page alone.
        width.set_alone(true, false, now);
        assert_eq!(width.current(), 500.);

        for device in [MOBILE, TABLET] {
            width.go_to(Some(device), false, now);
            width.set_alone(false, true, now);
            assert!(width.glide.is_none());
            assert_eq!(width.current(), device);
            width.set_alone(true, true, now);
        }
    }

    #[test]
    fn grows_no_wider_than_its_pane_while_that_narrows() {
        let start = Instant::now();
        let mut width = page_width();
        width.chosen = Some(500.);
        width.expect(Some(px(602.)));
        width.set_alone(false, true, start);
        let mut last = width.current();
        assert_eq!(last, 500.);
        for step in 1..10 {
            assert!(width.advance(start + GLIDE * step / 10));
            assert!(width.current() >= last && width.current() <= 600.);
            last = width.current();
        }
        width.container.size.width = px(602.);
        width.expect(None);
        assert!(!width.advance(start + GLIDE * 2));
        assert_eq!(width.current(), 600.);
    }

    #[test]
    fn a_size_without_room_for_it_fills() {
        let mut width = page_width();
        width.chosen = Some(TABLET);
        assert!(width.fits(TABLET) && !width.fills());

        let mut container = width.container;
        container.size.width = px(700.);
        assert!(width.measured(container));
        assert!(width.fits(MOBILE) && !width.fits(TABLET) && width.fills());
        assert!(!width.measured(container));
    }

    #[test]
    fn glides_to_a_clicked_size() {
        let start = Instant::now();
        let mut width = page_width();
        width.go_to(Some(MOBILE), true, start);
        assert_eq!(width.current(), 1200.);

        let mut last = 1200.;
        for step in 1..10 {
            assert!(width.advance(start + GLIDE * step / 10));
            assert!(width.current() < last && width.current() > MOBILE);
            last = width.current();
        }
        assert!(!width.advance(start + GLIDE));
        assert_eq!(width.current(), MOBILE);
        assert_eq!(width.layout_width(), None);

        width.go_to(None, false, start);
        assert_eq!(width.current(), 1200.);
    }

    #[test]
    fn a_glide_can_be_turned_around_or_grabbed_midway() {
        let start = Instant::now();
        let mut width = page_width();
        width.go_to(Some(MOBILE), true, start);
        width.advance(start + GLIDE / 4);
        let midway = width.current();

        width.go_to(None, true, start + GLIDE / 4);
        assert_eq!(width.current(), midway);
        width.advance(start + GLIDE / 2);
        assert!(width.current() > midway);
        #[cfg(target_os = "macos")]
        assert_eq!(width.layout_width(), Some(1200.));

        let midway = width.current();
        width.grab(Side::Right, px(1100.));
        assert!(!width.advance(start + GLIDE));
        assert_eq!(width.current(), midway);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn lays_the_page_out_ahead_of_growth() {
        let mut width = page_width();
        width.expect(Some(px(1502.)));
        assert_eq!(width.layout_width(), Some(1500.));
        width.expect(Some(px(902.)));
        assert_eq!(width.layout_width(), None);
        width.expect(Some(px(1502.)));
        width.chosen = Some(MOBILE);
        assert_eq!(width.layout_width(), None);
    }
}
