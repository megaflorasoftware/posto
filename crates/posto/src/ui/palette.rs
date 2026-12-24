use gpui_kit::assets::IconName;
use gpui_kit::component::command::{Command, CommandItem, CommandState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _, WindowExt as _};
use gpui_kit::{prelude::*, *};
use posto_engine::spotlight::{highlight_ranges, spotlight_filter, SpotlightItem};
use std::rc::Rc;

type OnPick<T> = Rc<dyn Fn(&T, &mut Window, &mut App)>;
/// Draws what starts a row.
pub type DrawLeading = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;
/// What starts each row: given a row's target, how to draw its start.
type Leading<T> = Rc<dyn Fn(&T) -> DrawLeading>;

/// Makes a row of what was searched for, when that can be had as well.
type Create<T> = Rc<dyn Fn(&str, &App) -> Option<SpotlightItem<T>>>;

/// A searchable list over the window, to open or insert something by name.
pub struct Palette<T: 'static> {
    items: Vec<SpotlightItem<T>>,
    placeholder: SharedString,
    search_label: Option<SharedString>,
    nothing_found: SharedString,
    leading: Leading<T>,
    create: Option<Create<T>>,
    on_pick: OnPick<T>,
    command: Entity<CommandState>,
    query: String,
    /// Its items are still being read: a spinner stands in for "nothing found".
    loading: bool,
}

/// A [`Palette`] about to open, from [`Palette::build`].
pub struct PaletteBuilder<T: 'static> {
    items: Vec<SpotlightItem<T>>,
    placeholder: SharedString,
    search_label: Option<SharedString>,
    nothing_found: SharedString,
    leading: Leading<T>,
    create: Option<Create<T>>,
    on_pick: OnPick<T>,
    loading: bool,
}

impl<T: 'static> Palette<T> {
    pub fn build(
        placeholder: impl Into<SharedString>,
        nothing_found: impl Into<SharedString>,
        items: Vec<SpotlightItem<T>>,
        on_pick: impl Fn(&T, &mut Window, &mut App) + 'static,
    ) -> PaletteBuilder<T> {
        PaletteBuilder {
            items,
            placeholder: placeholder.into(),
            search_label: None,
            nothing_found: nothing_found.into(),
            leading: Rc::new(|_| Rc::new(|_, _| div().into_any_element())),
            create: None,
            on_pick: Rc::new(on_pick),
            loading: false,
        }
    }

    /// The items that match, and after them what could be made of the search.
    /// Only names count then, as the search may be a new one.
    fn found(&self, cx: &App) -> (Vec<&SpotlightItem<T>>, Option<SpotlightItem<T>>) {
        let mut found = spotlight_filter(&self.query, &self.items);
        let Some(create) = &self.create else {
            return (found, None);
        };
        let query = self.query.trim().to_lowercase();
        found.retain(|item| item.label.to_lowercase().contains(&query));
        (found, create(&self.query, cx))
    }

    /// Replaces what it lists, as when they have been read.
    pub fn set_items(&mut self, items: Vec<SpotlightItem<T>>, cx: &mut Context<Self>) {
        self.items = items;
        self.loading = false;
        cx.notify();
    }
}

impl<T: 'static> PaletteBuilder<T> {
    /// What VoiceOver calls the search field, when the placeholder isn't it.
    pub fn search_label(mut self, label: impl Into<SharedString>) -> Self {
        self.search_label = Some(label.into());
        self
    }

    /// Opens before all its items are read, showing a spinner while nothing
    /// it has matches; [`Palette::set_items`] brings the rest.
    pub fn loading(mut self) -> Self {
        self.loading = true;
        self
    }

    /// Offers to make something of what's searched for, below what matches.
    pub fn create(
        mut self,
        create: impl Fn(&str, &App) -> Option<SpotlightItem<T>> + 'static,
    ) -> Self {
        self.create = Some(Rc::new(create));
        self
    }

    /// Starts each row with a small muted icon.
    pub fn icon(self, icon: fn(&T) -> IconName) -> Self {
        self.leading(move |target| {
            let icon = icon(target);
            Rc::new(move |_, cx| {
                Icon::new(icon)
                    .small()
                    .text_color(cx.theme().muted_foreground)
                    .into_any_element()
            })
        })
    }

    /// Starts each row with any element, such as a picture.
    pub fn leading(mut self, leading: impl Fn(&T) -> DrawLeading + 'static) -> Self {
        self.leading = Rc::new(leading);
        self
    }

    pub fn open(self, window: &mut Window, cx: &mut App) -> Entity<Palette<T>> {
        let command = cx.new(|cx| CommandState::new(window, cx));
        let palette = cx.new(|_| Palette {
            items: self.items,
            placeholder: self.placeholder,
            search_label: self.search_label,
            nothing_found: self.nothing_found,
            leading: self.leading,
            create: self.create,
            on_pick: self.on_pick,
            command: command.clone(),
            query: String::new(),
            loading: self.loading,
        });
        window.open_dialog(cx, {
            let palette = palette.clone();
            move |dialog, _, _| {
                dialog
                    .p_0()
                    .w(px(560.))
                    .close_button(false)
                    .child(palette.clone())
            }
        });
        command.update(cx, |command, cx| command.focus(window, cx));
        palette
    }
}

impl<T: 'static> Render for Palette<T> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (found, created) = self.found(cx);
        let rows = found.into_iter().chain(&created).map(|item| {
            let leading = (self.leading)(&item.target);
            let (label, description) = (item.label.clone(), item.description.clone());
            // The query's place in the label is marked, as Mantine's
            // `highlightQuery` marked it.
            let matches = highlight_ranges(&label, &self.query);
            CommandItem::new()
                .label(item.label.clone())
                .child(move |window, cx| {
                    let muted = cx.theme().muted_foreground;
                    let mark = HighlightStyle {
                        background_color: Some(cx.theme().yellow.opacity(0.35)),
                        ..HighlightStyle::default()
                    };
                    let label = StyledText::new(label.clone())
                        .with_highlights(matches.iter().map(|range| (range.clone(), mark)));
                    h_flex()
                        .gap_2p5()
                        .w_full()
                        .child(leading(window, cx))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(div().truncate().child(label))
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
        let loading = self.loading;
        Command::new(&self.command)
            .items(rows)
            // The list is already filtered, best matches first.
            .filterable(false)
            .bordered(false)
            .placeholder(self.placeholder.clone())
            .aria_label(
                self.search_label
                    .clone()
                    .unwrap_or_else(|| self.placeholder.clone()),
            )
            // Its background would show past the dialog's corners. They are
            // rounder than this by the width of the dialog's border.
            .rounded(cx.theme().radius_lg - px(1.))
            .max_h(px(420.))
            .empty(move |_, _, cx| {
                let empty = div()
                    .p_4()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground);
                match loading {
                    true => empty.child(Spinner::new().small()),
                    false => empty.child(nothing_found.clone()),
                }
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
                            let (found, created) = this.found(cx);
                            let picked = found.get(index.row).map(|picked| picked.id.clone());
                            let picked = picked.and_then(|id| {
                                let at = this.items.iter().position(|item| item.id == id)?;
                                Some(this.items.swap_remove(at))
                            });
                            if let Some(item) = picked.or(created) {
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
