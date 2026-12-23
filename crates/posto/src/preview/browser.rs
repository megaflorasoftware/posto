//! The browser window drawn around the previewed page, after Safari's.

use super::WebPreview;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::{prelude::*, *};

pub const TOOLBAR_HEIGHT: Pixels = px(40.);
/// Of the address, when it has a row of its own.
const SECOND_ROW_HEIGHT: Pixels = px(34.);
const RADIUS: Pixels = px(10.);
const URL_WIDTH: Pixels = px(420.);

/// A window that fills its parent. `backdrop` is the color it lies on. It has no
/// shadow, because the corners drawn over the page would cut into it.
pub fn browser_window(
    toolbar: impl IntoElement,
    page: impl IntoElement,
    backdrop: Hsla,
    cx: &App,
) -> impl IntoElement {
    let border = cx.theme().border;
    v_flex()
        .relative()
        .size_full()
        .rounded_t(RADIUS)
        // A page that is always on top would cover rounded corners.
        .when(!WebPreview::ALWAYS_ON_TOP, |window| {
            window.rounded_b(RADIUS)
        })
        .border_1()
        .border_color(border)
        .bg(cx.theme().background)
        .child(toolbar)
        .child(div().flex_1().min_h_0().child(page))
        .when(!WebPreview::ALWAYS_ON_TOP, |window| {
            window.child(corners(backdrop, border))
        })
}

/// The page is a rectangle whatever it's in, so the window's corners go over it.
fn corners(backdrop: Hsla, border: Hsla) -> impl IntoElement {
    // As wide as the corners are round, so nothing of them is left uncovered.
    let around = RADIUS;
    div()
        .absolute()
        // Over the window's border as well.
        .inset(px(-1.))
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .inset(-around)
                .rounded(RADIUS + around)
                .border(around)
                .border_color(backdrop),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(RADIUS)
                .border_1()
                .border_color(border),
        )
}

/// What's in the window's toolbar, from start to end.
pub struct BrowserToolbar {
    pub branch: Option<AnyView>,
    pub views: AnyElement,
    pub home: AnyElement,
    /// Comes before `route`, in the same field.
    pub host: Option<SharedString>,
    pub route: SharedString,
    pub refresh: AnyElement,
    pub deployment: Option<AnyView>,
    pub devices: AnyElement,
    pub action: Option<AnyView>,
    /// Gives the address a row of its own.
    pub two_rows: bool,
}

impl BrowserToolbar {
    pub fn render(self, cx: &App) -> impl IntoElement {
        let address = h_flex()
            .flex_shrink(1.)
            .min_w_0()
            .when(self.two_rows, |address| address.w_full())
            .gap_1()
            .child(self.home)
            .child(
                h_flex()
                    .flex_shrink(1.)
                    .min_w_0()
                    .map(|field| match self.two_rows {
                        true => field.flex_1(),
                        false => field.w(URL_WIDTH),
                    })
                    .h(px(26.))
                    .px_2()
                    .justify_center()
                    .rounded(cx.theme().radius)
                    .bg(cx.theme().foreground.opacity(0.07))
                    .text_sm()
                    .children(self.host.map(|host| {
                        div()
                            .flex_none()
                            .text_color(cx.theme().muted_foreground)
                            .child(host)
                    }))
                    .child(div().min_w_0().truncate().child(self.route)),
            )
            .child(self.refresh)
            .children(self.deployment);
        // Both sides grow alike, which keeps the address in the middle.
        let side = || h_flex().flex_1().flex_basis(px(0.)).flex_shrink_0().gap_2();
        let start = side().children(self.branch).child(self.views);
        let end = side()
            .justify_end()
            .child(self.devices)
            .children(self.action);
        let row = h_flex().h(TOOLBAR_HEIGHT).w_full().gap_2().child(start);
        v_flex()
            .flex_none()
            .w_full()
            .px_2()
            .rounded_t(RADIUS - px(1.))
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().muted)
            .map(|toolbar| match self.two_rows {
                true => toolbar
                    .child(row.child(end))
                    .child(h_flex().h(SECOND_ROW_HEIGHT).pb_2().child(address)),
                false => toolbar.child(row.child(address).child(end)),
            })
    }
}
