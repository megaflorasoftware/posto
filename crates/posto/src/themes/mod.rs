//! Choosing what Posto looks like: the themes sidebar, and the dialog it opens
//! to import others.

mod credits;
mod import;
mod search;

use crate::theme::{self, hsla, ActiveColors as _, Token, RADIUS, RADIUS_SMALL};
use crate::ui::{notify_error, row_action_hover, row_muted, RowStates as _};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tooltip::Tooltip;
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

    /// Light, dark or as the system is. A theme that's only one of them says so
    /// instead, as there's nothing to choose.
    fn render_appearance(&self, cx: &App) -> AnyElement {
        let theme = theme::chosen(cx);
        if !(theme.has(false) && theme.has(true)) {
            let (icon, side) = match theme.has(true) {
                true => (IconName::Moon, "dark"),
                false => (IconName::Sun, "light"),
            };
            return h_flex()
                .flex_none()
                .gap_1p5()
                .text_xs()
                .text_color(cx.color(Token::TextMuted))
                .child(Icon::new(icon).with_size(px(13.)).flex_none())
                .child(format!("{} is always {side}", theme.name))
                .into_any_element();
        }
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
            .into_any_element()
    }

    fn render_themes(&self, cx: &App) -> impl IntoElement {
        let chosen = &theme::chosen(cx).id;
        let rows = theme::all(cx).iter();
        let rows = rows.filter(|theme| theme.has_any());
        let rows: Vec<_> = rows
            .map(|theme| theme_row(theme, theme.id == *chosen, cx).into_any_element())
            .collect();
        v_flex()
            .id("themes")
            .role(Role::RadioGroup)
            .aria_label(TITLE)
            .flex_none()
            .w_full()
            .gap_0p5()
            .children(rows)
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
                    .child(self.render_themes(cx)),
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

fn theme_row(theme: &ThemeFile, on: bool, cx: &App) -> Stateful<Div> {
    let group = SharedString::from(format!("theme-{}", theme.id));
    let (id, name) = (theme.id.clone(), SharedString::from(theme.name.clone()));
    let remove = theme::is_imported(&theme.id).then(|| {
        let id = theme.id.clone();
        row_button("remove", IconName::X, format!("Remove {name}"), on, cx)
            // Not `invisible`, which would keep the keyboard from it.
            .opacity(0.)
            .group_hover(group.clone(), |button| button.opacity(1.))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                let saved = theme::remove(id.clone(), cx);
                report(saved, window, cx);
            })
    });
    let about = match credits::has_any(theme) {
        true => {
            let theme = theme.clone();
            row_button("about", IconName::Info, format!("About {name}"), on, cx)
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    credits::open(theme.clone(), window, cx);
                })
                .into_any_element()
        }
        // What's before it is in line with that of the others.
        false => div().flex_none().size_5().into_any_element(),
    };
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
        .pr_1p5()
        .gap_2()
        .rounded(RADIUS)
        .border_1()
        .border_color(transparent_black())
        .focus_visible(move |row| row.border_color(ring))
        .cursor_pointer()
        .text_sm()
        .row_states(on, cx)
        .child(sample(theme, cx))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().truncate().child(name))
                .children((!theme.author.is_empty()).then(|| {
                    div()
                        .truncate()
                        .text_xs()
                        .text_color(row_muted(on, cx))
                        .child(format!("by {}", theme.author))
                })),
        )
        .children(remove)
        .when(on, |row| {
            row.child(Icon::new(IconName::Check).with_size(px(14.)).flex_none())
        })
        .child(about)
        .on_click(move |_, window, cx| {
            let saved = theme::choose(id.clone(), cx);
            report(saved, window, cx);
        })
}

/// A small button at the end of a theme's row.
fn row_button(
    id: &'static str,
    icon: IconName,
    label: String,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let label = SharedString::from(label);
    let (hover, foreground) = row_action_hover(on, cx);
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size_5()
        .rounded(RADIUS_SMALL)
        .text_color(row_muted(on, cx))
        .focusable()
        .tab_index(0)
        .focus_visible(move |button| button.opacity(1.).bg(hover).text_color(foreground))
        .hover(move |button| button.bg(hover).text_color(foreground))
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
        .child(Icon::new(icon).with_size(px(13.)))
}

/// A theme in small: a page of it in light, and one in dark.
fn sample(theme: &ThemeFile, cx: &App) -> impl IntoElement {
    let sides = [false, true].map(|dark| theme.colors(dark));
    h_flex()
        .flex_none()
        .w(px(60.))
        .h(px(32.))
        .rounded(RADIUS_SMALL)
        .border_1()
        .border_color(cx.color(Token::BackgroundModifierBorder))
        .overflow_hidden()
        .children(sides.into_iter().flatten().map(|colors| page(&colors)))
}

/// A heading, text and a button.
fn page(colors: &ThemeColors) -> impl IntoElement {
    let color = |token| hsla(colors.get(token));
    let line = |width: f32, height: f32, token| {
        div()
            .h(px(height))
            .w(relative(width))
            .rounded_full()
            .bg(color(token))
    };
    v_flex()
        .flex_1()
        .h_full()
        .justify_center()
        .px(px(6.))
        .gap(px(3.))
        .bg(color(Token::BackgroundPrimary))
        .child(line(0.6, 2., Token::H1Color))
        .child(line(1., 2., Token::TextMuted))
        .child(line(0.5, 6., Token::InteractiveAccent))
}
