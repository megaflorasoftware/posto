//! The dialog that searches Obsidian's community themes.

use super::import::fetch;
use super::report;
use crate::backend::{backend, run};
use crate::theme::{self, ActiveColors as _, Token};
use crate::ui::ThemedField as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::Button;
use gpui_kit::component::dialog::DialogId;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Icon, Sizable as _, WindowExt as _};
use gpui_kit::{prelude::*, IntoElement, *};
use posto_backend::{block_on, themes};
use posto_engine::theme::community::{
    read_list, repository, search, CommunityTheme, DOWNLOADS_URL, LIST_URL,
};
use std::future::Future;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const TITLE: &str = "Install a theme";
const PLACEHOLDER: &str = "Search themes, or paste a GitHub repository";
const NOTHING_FOUND: &str = "No theme found";
/// How long the list waits for how often each was downloaded.
const COUNTS_TIME: Duration = Duration::from_secs(3);
const ROW_HEIGHT: Pixels = px(76.);
const LIST_HEIGHT: Pixels = px(420.);

pub fn open(window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| ThemeSearch::new(window, cx));
    let query = view.read(cx).query.clone();
    let id = window.open_dialog(cx, {
        let view = view.clone();
        move |dialog, _, _| dialog.title(TITLE).w(px(560.)).child(view.clone())
    });
    view.update(cx, |view, _| view.dialog = Some(id));
    query.update(cx, |query, cx| query.focus(window, cx));
}

enum Listing {
    Loading,
    Ready(Vec<CommunityTheme>),
    Failed(SharedString),
}

struct ThemeSearch {
    /// The one it's in.
    dialog: Option<DialogId>,
    /// Tells it from others before it, whose pictures may have failed.
    opened: Instant,
    query: Entity<InputState>,
    listing: Listing,
    /// The places in the list of those that match.
    found: Vec<usize>,
    /// A repository that was asked for and isn't in the list.
    unlisted: Option<CommunityTheme>,
    /// The repository being installed.
    importing: Option<String>,
    error: Option<SharedString>,
    scroll: UniformListScrollHandle,
}

impl ThemeSearch {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(PLACEHOLDER));
        cx.subscribe(&query, |this, _, event, cx| {
            if let InputEvent::Change = event {
                this.search(cx);
            }
        })
        .detach();
        let mut view = Self {
            dialog: None,
            opened: Instant::now(),
            query,
            listing: Listing::Loading,
            found: Vec::new(),
            unlisted: None,
            importing: None,
            error: None,
            scroll: UniformListScrollHandle::new(),
        };
        view.load(cx);
        view
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.listing = Listing::Loading;
        let list = run(cx, |_| block_on(themes::download(LIST_URL.to_string())));
        let downloads = run(cx, |_| {
            block_on(themes::download_within(
                DOWNLOADS_URL.to_string(),
                COUNTS_TIME,
            ))
        });
        cx.spawn(async move |this, cx| {
            let list = match list.await {
                Ok(Some(list)) => {
                    // Only what order they are in depends on these.
                    let downloads = downloads.await.ok().flatten();
                    read_list(&list, downloads.as_deref())
                }
                Ok(None) => Err("Obsidian's list of themes is gone".to_string()),
                Err(error) => Err(error),
            };
            this.update(cx, |this, cx| {
                this.listing = match list {
                    Ok(list) => Listing::Ready(list),
                    Err(error) => Listing::Failed(error.into()),
                };
                this.search(cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().to_string();
        self.found = match &self.listing {
            Listing::Ready(themes) => search(themes, &query),
            _ => Vec::new(),
        };
        self.unlisted = repository(&query)
            .filter(|_| self.found.is_empty())
            .map(from_repository);
        self.error = None;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn import(&mut self, theme: CommunityTheme, window: &mut Window, cx: &mut Context<Self>) {
        if self.importing.is_some() {
            return;
        }
        let listed = self.unlisted.as_ref() != Some(&theme);
        self.importing = Some(theme.repo.clone());
        self.error = None;
        let fetched = run(cx, {
            let theme = theme.clone();
            move |_| fetch(&theme, listed)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = fetched.await;
            this.update_in(cx, |this, window, cx| {
                this.importing = None;
                match result {
                    Ok((theme, fonts)) => {
                        let saved = theme::import(theme, fonts, cx);
                        report(saved, window, cx);
                        // Another may have opened over it.
                        if let Some(id) = this.dialog {
                            window.close_dialog_by_id(id, cx);
                        }
                    }
                    Err(error) => {
                        let message = format!("Could not install {}. {error}", theme.name);
                        this.error = Some(message.into());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn render_row(
        &self,
        index: usize,
        theme: &CommunityTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let importing = self.importing.as_ref() == Some(&theme.repo);
        let here = theme::from_repository(&theme.repo, cx);
        let muted = cx.color(Token::TextMuted);
        let mode = |on: bool, icon| on.then(|| Icon::new(icon).with_size(px(12.)));
        let downloads = (theme.downloads > 0).then(|| {
            let count = readable_count(theme.downloads);
            div().flex_none().child(format!("{count} downloads"))
        });
        let details = h_flex()
            .gap_2()
            .text_xs()
            .text_color(muted)
            .child(div().min_w_0().truncate().child(theme.author.clone()))
            .children(downloads)
            .child(
                h_flex()
                    .flex_none()
                    .gap_1()
                    .children(mode(theme.light, IconName::Sun))
                    .children(mode(theme.dark, IconName::Moon)),
            );
        let (label, included) = match here {
            Some(here) if !theme::is_imported(&here.id) => ("Included", true),
            Some(_) => ("Install Again", false),
            None => ("Install", false),
        };
        let button = Button::new(("install", index))
            .small()
            .flex_none()
            .label(label)
            .accessibility_label(format!("{label}: {}", theme.name))
            .loading(importing)
            .disabled(included || self.importing.is_some())
            .on_click(cx.listener({
                let theme = theme.clone();
                move |this, _, window, cx| this.import(theme.clone(), window, cx)
            }));
        h_flex()
            .id(("theme", index))
            .w_full()
            .h(ROW_HEIGHT)
            .gap_3()
            .pr_2()
            .child(Picture(theme.screenshot.clone(), self.opened))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(theme.name.clone()),
                    )
                    .child(details),
            )
            .child(button)
            .into_any_element()
    }

    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let message = |content: AnyElement| {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(cx.color(Token::TextMuted))
                .child(content)
                .into_any_element()
        };
        if let Some(theme) = &self.unlisted {
            return self.render_row(0, theme, cx);
        }
        match &self.listing {
            Listing::Loading => message(Spinner::new().into_any_element()),
            Listing::Failed(error) => v_flex()
                .gap_3()
                .items_start()
                .child(Alert::error("list-error", error.clone()))
                .child(
                    Button::new("retry")
                        .label("Try Again")
                        .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
                )
                .into_any_element(),
            Listing::Ready(_) if self.found.is_empty() => message(NOTHING_FOUND.into_any_element()),
            Listing::Ready(_) => uniform_list(
                "community-themes",
                self.found.len(),
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    let Listing::Ready(themes) = &this.listing else {
                        return Vec::new();
                    };
                    let rows = range.filter_map(|index| Some((index, *this.found.get(index)?)));
                    rows.map(|(index, theme)| this.render_row(index, &themes[theme], cx))
                        .collect()
                }),
            )
            .track_scroll(&self.scroll)
            .size_full()
            .into_any_element(),
        }
    }
}

impl Render for ThemeSearch {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let error = self.error.clone();
        v_flex()
            .w_full()
            .gap_3()
            .child(Input::new(&self.query).themed(cx).aria_label(PLACEHOLDER))
            .children(error.map(|error| Alert::error("install-error", error)))
            .child(div().w_full().h(LIST_HEIGHT).child(self.render_list(cx)))
    }
}

/// What's known of a theme that only a link was pasted to.
fn from_repository(repo: String) -> CommunityTheme {
    let (owner, name) = repo.split_once('/').unwrap_or(("", &repo));
    CommunityTheme {
        name: name.to_string(),
        author: owner.to_string(),
        screenshot: None,
        light: false,
        dark: false,
        downloads: 0,
        repo: repo.clone(),
    }
}

fn readable_count(count: u64) -> String {
    match count {
        0..1_000 => count.to_string(),
        1_000..1_000_000 => format!("{}k", count / 1_000),
        _ => format!("{:.1}M", count as f64 / 1_000_000.),
    }
}

/// A theme's picture, or an icon until it's there.
#[derive(IntoElement)]
struct Picture(Option<String>, Instant);

impl RenderOnce for Picture {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let file = self.0.and_then(|url| {
            window
                .use_asset::<SmallPicture>(&(url, self.1), cx)
                .flatten()
        });
        let color = cx.color(Token::TextFaint);
        let waiting = move || {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(IconName::Palette).text_color(color))
                .into_any_element()
        };
        div()
            .flex_none()
            .w(px(104.))
            .h(px(64.))
            .overflow_hidden()
            .rounded(cx.radius_small())
            .border_1()
            .border_color(cx.color(Token::BackgroundModifierBorder))
            .bg(cx.color(Token::BackgroundPrimaryAlt))
            .map(|frame| match file {
                Some(file) => frame.child(
                    img(file)
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .with_loading(waiting),
                ),
                None => frame.child(waiting()),
            })
    }
}

enum SmallPicture {}

impl Asset for SmallPicture {
    /// The dialog's time as well, so that the next one tries again.
    type Source = (String, Instant);
    type Output = Option<PathBuf>;

    fn load(
        (url, _): Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = Option<PathBuf>> + Send + 'static {
        let backend = backend(cx);
        // On the runtime, as waiting for these would keep other work waiting.
        let picture = posto_backend::runtime::spawn(themes::picture(backend, url));
        async move { picture.await.ok()?.ok() }
    }
}

#[cfg(test)]
mod tests {
    use super::{from_repository, readable_count};

    #[test]
    fn counts_are_short() {
        for (count, text) in [
            (7, "7"),
            (1_999, "1k"),
            (585_478, "585k"),
            (2_853_603, "2.9M"),
        ] {
            assert_eq!(readable_count(count), text);
        }
    }

    #[test]
    fn names_a_pasted_repository() {
        let theme = from_repository("kepano/flexoki-obsidian".to_string());
        assert_eq!(theme.name, "flexoki-obsidian");
        assert_eq!(theme.author, "kepano");
    }
}
