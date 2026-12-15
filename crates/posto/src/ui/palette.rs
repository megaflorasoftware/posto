use gpui_kit::assets::IconName;
use gpui_kit::component::command::{Command, CommandItem, CommandState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _, WindowExt as _};
use gpui_kit::{prelude::*, *};
use posto_engine::spotlight::{spotlight_filter, SpotlightItem};
use std::rc::Rc;

type OnPick<T> = Rc<dyn Fn(&T, &mut Window, &mut App)>;

/// A searchable list over the window, to open or insert something by name.
pub struct Palette<T: 'static> {
    items: Vec<SpotlightItem<T>>,
    placeholder: SharedString,
    nothing_found: SharedString,
    icon: fn(&T) -> IconName,
    on_pick: OnPick<T>,
    command: Entity<CommandState>,
    query: String,
}

impl<T: 'static> Palette<T> {
    pub fn open(
        placeholder: impl Into<SharedString>,
        nothing_found: impl Into<SharedString>,
        items: Vec<SpotlightItem<T>>,
        icon: fn(&T) -> IconName,
        on_pick: impl Fn(&T, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let command = cx.new(|cx| CommandState::new(window, cx));
        let palette = cx.new(|_| Self {
            items,
            placeholder: placeholder.into(),
            nothing_found: nothing_found.into(),
            icon,
            on_pick: Rc::new(on_pick),
            command: command.clone(),
            query: String::new(),
        });
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .p_0()
                .w(px(560.))
                .close_button(false)
                .child(palette.clone())
        });
        command.update(cx, |command, cx| command.focus(window, cx));
    }
}

impl<T: 'static> Render for Palette<T> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let found = spotlight_filter(&self.query, &self.items);
        let rows = found.iter().map(|item| {
            let icon = (self.icon)(&item.target);
            let (label, description) = (item.label.clone(), item.description.clone());
            CommandItem::new()
                .label(item.label.clone())
                .child(move |_, cx| {
                    let muted = cx.theme().muted_foreground;
                    h_flex()
                        .gap_2p5()
                        .w_full()
                        .child(Icon::new(icon.clone()).small().text_color(muted))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(div().truncate().child(label.clone()))
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(description.clone()),
                                ),
                        )
                })
        });
        let nothing_found = self.nothing_found.clone();
        Command::new(&self.command)
            .items(rows)
            // The list is already filtered, best matches first.
            .filterable(false)
            .bordered(false)
            .placeholder(self.placeholder.clone())
            .max_h(px(420.))
            .empty(move |_, _, cx| {
                div()
                    .p_4()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(nothing_found.clone())
            })
            .on_query({
                let this = cx.weak_entity();
                move |query, _, cx| {
                    this.update(cx, |this, cx| {
                        this.query = query.to_string();
                        cx.notify();
                    })
                    .ok();
                }
            })
            .on_confirm({
                let this = cx.entity();
                move |index, window, cx| {
                    window.close_dialog(cx);
                    let this = this.clone();
                    // Once the dialog has given the keyboard back, so what's
                    // picked can take it.
                    window.defer(cx, move |window, cx| {
                        let on_pick = this.read(cx).on_pick.clone();
                        this.update(cx, |this, cx| {
                            let picked = spotlight_filter(&this.query, &this.items)
                                .get(index.row)
                                .and_then(|picked| {
                                    this.items.iter().position(|item| item.id == picked.id)
                                });
                            if let Some(picked) = picked {
                                let item = this.items.swap_remove(picked);
                                cx.defer_in(window, move |_, window, cx| {
                                    on_pick(&item.target, window, cx)
                                });
                            }
                        });
                    });
                }
            })
    }
}
