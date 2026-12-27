//! Choosing what Posto looks like: the themes sidebar, and the dialog it opens
//! to import others.

mod import;
mod search;

use crate::theme::{self, hsla, ActiveColors as _, Token, RADIUS, RADIUS_SMALL};
use crate::ui::{notify_error, row_muted, RowStates as _};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{h_flex, v_flex, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_backend::settings::Appearance;
use posto_engine::theme::{ThemeColors, ThemeFile};

const TITLE: &str = "Themes";
const IMPORT: &str = "Import Theme…";

const APPEARANCES: [(Appearance, &str); 3] = [
    (Appearance::System, "System"),
    (Appearance::Light, "Light"),
    (Appearance::Dark, "Dark"),
];

/// Says so if a change to the themes couldn't be saved. It's in use anyway.
fn report(saved: Task<Result<(), String>>, window: &mut Window, cx: &mut App) {
    window
        .spawn(cx, async move |cx| {
            if let Err(error) = saved.await {
                let message = format!("Could not save the theme: {error}");
                cx.update(|window, cx| notify_error(message, window, cx))
                    .ok();
            }
        })
        .detach();
}

/// The themes sidebar. What's chosen applies to every window, which are all
/// drawn again when it changes.
pub struct ThemesPanel;

impl ThemesPanel {
    pub fn new(_: &mut Context<Self>) -> Self {
        Self
    }

    fn render_appearance(&self, cx: &App) -> impl IntoElement {
        let now = theme::appearance(cx);
        let selected = APPEARANCES.iter().position(|(choice, _)| *choice == now);
        TabBar::new("appearance")
            .segmented()
            .small()
            .w_full()
            .selected_index(selected.unwrap_or_default())
            .children(APPEARANCES.map(|(_, label)| Tab::new().flex_1().label(label)))
            .on_click(|index: &usize, window, cx| {
                let saved = theme::set_appearance(APPEARANCES[*index].0, cx);
                report(saved, window, cx);
            })
    }

    fn render_side(&self, dark: bool, cx: &App) -> impl IntoElement {
        let chosen = &theme::chosen(dark, cx).id;
        let rows: Vec<_> = theme::available(dark, cx)
            .map(|theme| theme_row(theme, dark, theme.id == *chosen, cx).into_any_element())
            .collect();
        let (title, icon) = match dark {
            true => ("Dark theme", IconName::Moon),
            false => ("Light theme", IconName::Sun),
        };
        let in_use = theme::uses_dark(cx) == dark;
        v_flex()
            .flex_none()
            .w_full()
            .gap_1p5()
            .child(
                h_flex()
                    .gap_1p5()
                    .text_xs()
                    .text_color(cx.color(Token::TextMuted))
                    .child(Icon::new(icon).with_size(px(13.)))
                    .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(title))
                    .children(in_use.then_some("In use now")),
            )
            .child(
                v_flex()
                    .id(title)
                    .role(Role::RadioGroup)
                    .aria_label(title)
                    .w_full()
                    .gap_0p5()
                    .children(rows),
            )
    }
}

impl Render for ThemesPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .pb_3()
            .gap_4()
            .child(
                div()
                    .flex_none()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(TITLE),
            )
            .child(
                v_flex()
                    .id("themes-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_4()
                    .child(self.render_appearance(cx))
                    .child(self.render_side(false, cx))
                    .child(self.render_side(true, cx)),
            )
            .child(
                Button::new("import-theme")
                    .outline()
                    .flex_none()
                    .w_full()
                    .icon(IconName::Download)
                    .label(IMPORT)
                    .on_click(|_, window, cx| search::open(window, cx)),
            )
    }
}

fn theme_row(theme: &ThemeFile, dark: bool, on: bool, cx: &App) -> Stateful<Div> {
    let side = if dark { "dark" } else { "light" };
    let group = SharedString::from(format!("theme-{side}-{}", theme.id));
    let (id, name) = (theme.id.clone(), SharedString::from(theme.name.clone()));
    let remove = theme::is_imported(&theme.id).then(|| {
        let id = theme.id.clone();
        let label = SharedString::from(format!("Remove {name}"));
        let (hover, muted) = (cx.color(Token::BackgroundModifierHover), row_muted(on, cx));
        div()
            .id("remove")
            .role(Role::Button)
            .aria_label(label.clone())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size_5()
            .rounded(RADIUS_SMALL)
            .text_color(muted)
            .focusable()
            .tab_index(0)
            .invisible()
            .group_hover(group.clone(), |button| button.visible())
            .focus_visible(|button| button.visible())
            .hover(move |button| button.bg(hover))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx)
            })
            .child(Icon::new(IconName::X).with_size(px(13.)))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                let saved = theme::remove(id.clone(), cx);
                report(saved, window, cx);
            })
    });
    let ring = cx.color(Token::BackgroundModifierBorderFocus);
    h_flex()
        .id(group.clone())
        .group(group)
        .role(Role::RadioButton)
        .aria_label(name.clone())
        .aria_toggled(on.into())
        .focusable()
        .tab_index(0)
        .w_full()
        .p_1()
        .pr_2()
        .gap_2()
        .rounded(RADIUS)
        .border_1()
        .border_color(transparent_black())
        .focus_visible(move |row| row.border_color(ring))
        .cursor_pointer()
        .text_sm()
        .row_states(on, cx)
        .children(theme.colors(dark).map(|colors| sample(&colors)))
        .child(div().flex_1().min_w_0().truncate().child(name))
        .children(remove)
        .when(on, |row| {
            row.child(Icon::new(IconName::Check).with_size(px(14.)).flex_none())
        })
        .on_click(move |_, window, cx| {
            let saved = theme::choose(dark, id.clone(), cx);
            report(saved, window, cx);
        })
}

/// A theme in small: a window with a sidebar, a heading, text and a button.
fn sample(colors: &ThemeColors) -> impl IntoElement {
    let color = |token| hsla(colors.get(token));
    let line = |width: f32, token| div().h(px(2.)).w(px(width)).rounded_full().bg(color(token));
    h_flex()
        .flex_none()
        .w(px(46.))
        .h(px(30.))
        .rounded(RADIUS_SMALL)
        .border_1()
        .border_color(color(Token::BackgroundModifierBorder))
        .bg(color(Token::BackgroundSecondary))
        .overflow_hidden()
        .child(
            v_flex()
                .w(px(12.))
                .h_full()
                .pt(px(5.))
                .pl(px(3.))
                .gap(px(3.))
                .child(line(6., Token::TextMuted))
                .child(line(6., Token::TextFaint)),
        )
        .child(
            v_flex()
                .flex_1()
                .h_full()
                .pt(px(5.))
                .pl(px(4.))
                .gap(px(3.))
                .bg(color(Token::BackgroundPrimary))
                .child(line(12., Token::H1Color))
                .child(line(22., Token::TextNormal))
                .child(
                    div()
                        .h(px(6.))
                        .w(px(11.))
                        .rounded_full()
                        .bg(color(Token::InteractiveAccent)),
                ),
        )
}
