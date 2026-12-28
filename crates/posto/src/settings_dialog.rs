//! The Settings dialog. Ported from the `Modal` at the end of `App.tsx`.

use crate::backend::run;
use crate::formatting::tell;
use crate::preferences::{self, Preferences};
use crate::ui::{notify_error, ThemedField as _};
use gpui_kit::component::searchable_list::{SearchableListItem, SearchableVec};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex, WindowExt as _};
use gpui_kit::{prelude::*, *};
use posto_backend::format::{self, Formatter, Trouble};
use posto_backend::settings;

/// `root` is the open site's, if there is one.
pub fn open(root: Option<String>, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| SettingsView::new(root, window, cx));
    window.open_dialog(cx, move |dialog, _, _| {
        dialog.title("Settings").w(px(440.)).child(view.clone())
    });
}

/// What a site is formatted with: a formatter, or what it's set up for, which the
/// label says.
#[derive(Clone, PartialEq)]
struct Choice {
    formatter: Option<Formatter>,
    label: SharedString,
}

impl SearchableListItem for Choice {
    type Value = Option<Formatter>;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.formatter
    }
}

fn choices(configured: &[Formatter], usable: Vec<Formatter>) -> Vec<Choice> {
    let found: Vec<_> = configured.iter().map(|one| one.label()).collect();
    let found = match found.is_empty() {
        true => "none found".to_string(),
        false => found.join(", "),
    };
    let automatic = Choice {
        formatter: None,
        label: format!("Automatic ({found})").into(),
    };
    let others = usable.into_iter().map(|formatter| Choice {
        formatter: Some(formatter),
        label: formatter.label().into(),
    });
    std::iter::once(automatic).chain(others).collect()
}

struct SettingsView {
    root: Option<String>,
    formatter: Entity<SelectState<SearchableVec<Choice>>>,
    _preferences: Subscription,
}

impl SettingsView {
    fn new(root: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Another window may change the setting while this one shows it.
        let preferences = cx.observe_global::<Preferences>(|_, cx| cx.notify());
        let formatter =
            cx.new(|cx| SelectState::new(SearchableVec::new(Vec::new()), None, window, cx));
        cx.subscribe_in(
            &formatter,
            window,
            |this, _, SelectEvent::Confirm(value), window, cx| {
                this.choose(value.flatten(), window, cx);
            },
        )
        .detach();
        let this = Self {
            root,
            formatter,
            _preferences: preferences,
        };
        this.list_formatters(window, cx);
        this
    }

    fn list_formatters(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let listed = run(cx, move |backend| {
            let choices = choices(&format::configured(&root), format::usable(&root));
            (choices, settings::get_formatter(&backend, &root))
        });
        cx.spawn_in(window, async move |this, cx| {
            let (mut choices, chosen) = listed.await;
            // It may have been removed from the site since it was chosen.
            if let Some(formatter) = chosen {
                if choices.iter().all(|choice| choice.formatter != chosen) {
                    choices.push(Choice {
                        formatter: chosen,
                        label: formatter.label().into(),
                    });
                }
            }
            this.update_in(cx, |this, window, cx| {
                this.formatter.update(cx, |state, cx| {
                    state.set_items(SearchableVec::new(choices), window, cx);
                    state.set_selected_value(&chosen, window, cx);
                });
            })
            .ok();
        })
        .detach();
    }

    fn choose(&self, formatter: Option<Formatter>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let saved = run(cx, {
            let root = root.clone();
            move |backend| settings::set_formatter(&backend, &root, formatter)
        });
        save_and_check(saved, Some(root), window, cx);
    }
}

fn not_saved(error: String) -> String {
    format!("Could not save settings: {error}")
}

/// Says so if the setting couldn't be saved, or if the site's formatter doesn't work
/// with it.
fn save_and_check(
    saved: Task<Result<(), String>>,
    root: Option<String>,
    window: &mut Window,
    cx: &mut App,
) {
    window
        .spawn(cx, async move |cx| {
            let trouble = match (saved.await, root.clone()) {
                (Err(error), _) => Some(Trouble::Failed(not_saved(error))),
                (Ok(()), None) => None,
                (Ok(()), Some(root)) => {
                    let check = move |backend| format::check(&backend, &root).err();
                    let Ok(checked) = cx.update(|_, cx| run(cx, check)) else {
                        return;
                    };
                    checked.await
                }
            };
            if let Some(trouble) = trouble {
                let root = root.unwrap_or_default();
                cx.update(|window, cx| tell(&trouble, root, window, cx))
                    .ok();
            }
        })
        .detach();
}

/// Says so if a change didn't work out.
fn report(done: Task<Result<(), String>>, window: &mut Window, cx: &mut App) {
    window
        .spawn(cx, async move |cx| {
            if let Err(error) = done.await {
                cx.update(|window, cx| notify_error(error, window, cx)).ok();
            }
        })
        .detach();
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let formats = preferences::format_on_save(cx);
        let root = self.root.clone();
        v_flex()
            .pb_2()
            .gap_4()
            .child(
                h_flex()
                    .h_8()
                    .gap_3()
                    .justify_between()
                    .child(
                        Switch::new("format-on-save")
                            .label("Format on save")
                            .checked(formats)
                            .on_change(move |enabled, window, cx| {
                                let saved = preferences::set_format_on_save(*enabled, cx);
                                save_and_check(saved, root.clone(), window, cx);
                            }),
                    )
                    .when(formats && self.root.is_some(), |row| {
                        row.child(
                            div().w(px(200.)).child(
                                Select::new(&self.formatter)
                                    .themed(cx)
                                    .accessibility_label("Formatter for this site"),
                            ),
                        )
                    }),
            )
            .child(
                Switch::new("developer-mode")
                    .label("Enable developer mode")
                    .checked(preferences::developer_mode(cx))
                    .on_change(|enabled, window, cx| {
                        let saved = preferences::set_developer_mode(*enabled, cx);
                        let saved = cx.spawn(async move |_| saved.await.map_err(not_saved));
                        report(saved, window, cx);
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{choices, Formatter};

    #[test]
    fn automatic_says_what_it_comes_down_to() {
        let labels = |configured: &[Formatter], usable| -> Vec<String> {
            let choices = choices(configured, usable).into_iter();
            choices.map(|choice| choice.label.to_string()).collect()
        };
        assert_eq!(
            labels(
                &[Formatter::Biome, Formatter::Prettier],
                vec![Formatter::Prettier, Formatter::Biome]
            ),
            ["Automatic (Biome, Prettier)", "Prettier", "Biome"]
        );
        assert_eq!(
            labels(&[], vec![Formatter::Prettier]),
            ["Automatic (none found)", "Prettier"]
        );
    }
}
