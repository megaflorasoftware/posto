//! Folders and files as cards, as many to a row as fit.

use super::{path_strings, MediaDrag};
use crate::theme::{ActiveColors as _, Token, RADIUS, RADIUS_SMALL};
use crate::ui::Thumbnail;
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex, Icon, Sizable as _};
use gpui_kit::{prelude::*, IntoElement, *};
use posto_engine::media::media_browser::{show_card_actions, CardAction, CardModes};
use posto_engine::media::media_browser::{
    AssetCard, FileMediaView, FolderCard, LibraryView, ParentCard,
};
use posto_richtext::markdown::media::{media_kind, MediaKind};
use std::ops::Range;
use std::rc::Rc;

const GAP_X: f32 = 10.;
const GAP_Y: f32 = 8.;
const NAME_HEIGHT: f32 = 20.;
const DETAIL_HEIGHT: f32 = 16.;
/// How far past the edges cards are drawn, so scrolling doesn't outrun them.
const OVERSCAN: f32 = 300.;
/// How close to the top or bottom a drag has to come to scroll the grid.
const EDGE: f32 = 48.;
/// The fastest a drag scrolls, in pixels a frame.
const EDGE_SPEED: f32 = 14.;

/// What the user did to a card.
pub enum GridEvent {
    /// Go to this folder, relative to the browser's root.
    Open(String),
    Pick(usize),
    Edit(usize),
    Delete(usize),
    Select(usize),
    SelectFolder(String),
    /// Move what was dragged into this folder.
    Drop(MediaDrag, String),
    /// Dragging this began.
    DragStart(MediaDrag),
}

type OnEvent = Rc<dyn Fn(GridEvent, &mut Window, &mut App)>;
/// Takes the files and the folder they were dropped on.
type OnFiles = Rc<dyn Fn(Vec<String>, String, &mut Window, &mut App)>;

enum Face {
    Parent,
    /// With the images inside it.
    Folder(Vec<String>),
    Image(Option<String>),
    /// A library image, or one on a CDN, which says so when it can't be shown.
    Stored(Option<String>),
    File(IconName),
}

/// What a click on a card is about.
enum Target {
    Folder {
        directory: String,
        path: String,
    },
    /// The item's place in the view the cards were made from.
    Item(usize),
}

pub struct Card {
    target: Target,
    face: Face,
    name: String,
    detail: Option<String>,
    enabled: bool,
    selected: bool,
    /// Part of what is being dragged.
    faded: bool,
    drag: Option<MediaDrag>,
}

impl Card {
    /// An image on a CDN, to pick.
    pub fn stored(index: usize, name: String, url: String) -> Self {
        Self {
            face: Face::Stored(Some(url)),
            ..Self::image(index, name, String::new(), None)
        }
    }

    /// An image to pick that isn't part of a browser.
    pub fn image(index: usize, name: String, path: String, detail: Option<String>) -> Self {
        Self {
            target: Target::Item(index),
            face: Face::Image(Some(path)),
            name,
            detail,
            enabled: true,
            selected: false,
            faded: false,
            drag: None,
        }
    }

    pub fn parent(directory: String, path: String) -> Self {
        Self {
            target: Target::Folder { directory, path },
            face: Face::Parent,
            name: "..".to_string(),
            detail: Some("Go up a directory".to_string()),
            enabled: true,
            selected: false,
            faded: false,
            drag: None,
        }
    }

    pub fn folder(directory: String, path: String, name: String, previews: Vec<String>) -> Self {
        Self {
            target: Target::Folder { directory, path },
            face: Face::Folder(previews),
            name,
            detail: Some("Directory".to_string()),
            enabled: true,
            selected: false,
            faded: false,
            drag: None,
        }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    fn height(&self, width: f32) -> f32 {
        let detail = if self.detail.is_some() {
            DETAIL_HEIGHT
        } else {
            0.
        };
        width * 0.75 + 4. + NAME_HEIGHT + detail
    }
}

fn folder_cards(parent: &Option<ParentCard>, folders: &[FolderCard]) -> Vec<Card> {
    let parent = parent
        .iter()
        .map(|parent| Card::parent(parent.directory.clone(), parent.path.clone()));
    let folders = folders.iter().map(|folder| {
        Card::folder(
            folder.directory.clone(),
            folder.path.clone(),
            folder.name.clone(),
            folder.previews.clone(),
        )
    });
    parent.chain(folders).collect()
}

/// The icon for a file that isn't an image.
pub fn file_icon(path: &str) -> IconName {
    match media_kind(path) {
        MediaKind::Image => IconName::Image,
        MediaKind::Audio => IconName::FileMusic,
        MediaKind::Video => IconName::FilePlay,
        _ if path.to_lowercase().ends_with(".pdf") => IconName::FileText,
        _ => IconName::File,
    }
}

/// How an item or folder looks in the browser around it.
#[derive(Default)]
pub struct CardState {
    pub selected: bool,
    /// Part of what is being dragged.
    pub faded: bool,
    pub drag: Option<MediaDrag>,
}

pub fn file_cards(
    view: &FileMediaView,
    folder: impl Fn(&FolderCard) -> CardState,
    file: impl Fn(&posto_core::FileEntry) -> CardState,
) -> Vec<Card> {
    let mut cards = folder_cards(&view.parent, &view.folders);
    style_folders(&mut cards, &view.parent, &view.folders, folder);
    cards.extend(view.files.iter().enumerate().map(|(index, entry)| {
        let state = file(entry);
        Card {
            target: Target::Item(index),
            face: match media_kind(&entry.path) {
                MediaKind::Image => Face::Image(Some(entry.path.clone())),
                _ => Face::File(file_icon(&entry.path)),
            },
            name: entry.name.clone(),
            detail: None,
            enabled: true,
            selected: state.selected,
            faded: state.faded,
            drag: state.drag,
        }
    }));
    cards
}

pub fn library_cards(
    view: &LibraryView,
    folder: impl Fn(&FolderCard) -> CardState,
    asset: impl Fn(&AssetCard) -> CardState,
) -> Vec<Card> {
    let mut cards = folder_cards(&view.parent, &view.folders);
    style_folders(&mut cards, &view.parent, &view.folders, folder);
    cards.extend(view.assets.iter().enumerate().map(|(index, entry)| {
        let state = asset(entry);
        Card {
            target: Target::Item(index),
            face: Face::Stored(entry.preview.clone()),
            name: entry.name.clone(),
            detail: entry.problems.clone(),
            enabled: entry.valid,
            selected: state.selected,
            faded: state.faded,
            drag: state.drag.filter(|_| entry.valid),
        }
    }));
    cards
}

fn style_folders(
    cards: &mut [Card],
    parent: &Option<ParentCard>,
    folders: &[FolderCard],
    state: impl Fn(&FolderCard) -> CardState,
) {
    let first = usize::from(parent.is_some());
    for (card, folder) in cards[first..].iter_mut().zip(folders) {
        let state = state(folder);
        card.selected = state.selected;
        card.faded = state.faded;
        card.drag = state.drag;
    }
}

/// A scrolling grid of cards. Only those near the visible part are drawn, so
/// a big library doesn't load every image at once.
#[derive(IntoElement)]
pub struct CardGrid {
    id: ElementId,
    cards: Vec<Card>,
    scroll: ScrollHandle,
    min_width: f32,
    modes: CardModes,
    /// Hides the edit and delete buttons, as while things are selected.
    hide_actions: bool,
    /// Which dragged media folders take.
    scope: Option<String>,
    /// What is being dragged, so the folders that take it can say so.
    dragging: Option<MediaDrag>,
    /// Where files dropped from outside the app go.
    on_files: Option<OnFiles>,
    on_event: OnEvent,
}

impl CardGrid {
    pub fn new(
        id: impl Into<ElementId>,
        cards: Vec<Card>,
        scroll: &ScrollHandle,
        on_event: impl Fn(GridEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            cards,
            scroll: scroll.clone(),
            min_width: 150.,
            modes: CardModes::default(),
            hide_actions: false,
            scope: None,
            dragging: None,
            on_files: None,
            on_event: Rc::new(on_event),
        }
    }

    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }

    pub fn modes(mut self, modes: CardModes) -> Self {
        self.modes = modes;
        self
    }

    pub fn hide_actions(mut self, hide: bool) -> Self {
        self.hide_actions = hide;
        self
    }

    pub fn accepts(mut self, scope: String) -> Self {
        self.scope = Some(scope);
        self
    }

    pub fn dragging(mut self, drag: Option<MediaDrag>) -> Self {
        self.dragging = drag;
        self
    }

    /// Whether a folder takes what is being dragged.
    fn takes(&self, path: &str) -> bool {
        let (Some(scope), Some(drag)) = (&self.scope, &self.dragging) else {
            return false;
        };
        accepts_drag(scope, path, drag)
    }

    pub fn on_files(
        mut self,
        on_files: impl Fn(Vec<String>, String, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_files = Some(Rc::new(on_files));
        self
    }

    fn card(&self, index: usize, width: f32, actions: bool, cx: &mut App) -> Stateful<Div> {
        let card = &self.cards[index];
        let modes = self.modes;
        let (primary, border, muted) = (
            cx.color(Token::InteractiveAccent),
            cx.color(Token::BackgroundModifierBorder),
            cx.color(Token::TextMuted),
        );
        let chosen = cx.color(Token::BackgroundModifierActiveHover);
        let group = SharedString::from(format!("{}-{index}", self.id));
        let interactive = card.enabled
            && match card.target {
                Target::Folder { .. } => true,
                Target::Item(_) => {
                    modes.can_pick
                        || modes.can_edit
                        || modes.can_delete
                        || modes.selection_mode
                        || modes.inline_selection
                }
            };
        let takes = match &card.target {
            Target::Folder { path, .. } => self.takes(path),
            Target::Item(_) => false,
        };
        let preview = div()
            .relative()
            .w_full()
            .h(px(width * 0.75))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .rounded(RADIUS)
            .border_1()
            .border_color(if card.selected { primary } else { border })
            .when(takes && !card.selected, |preview| {
                preview.border_dashed().border_color(primary)
            })
            .when(card.faded, |preview| preview.opacity(0.45))
            .bg(cx.color(Token::BackgroundPrimaryAlt))
            .text_color(muted)
            .when(interactive, |preview| {
                preview.group_hover(group.clone(), move |preview| preview.border_color(primary))
            })
            .child(self.face(card, cx))
            .children(self.selection_mark(index, &group, cx))
            .when(
                actions && matches!(card.target, Target::Item(_)) && card.enabled,
                |preview| preview.children(self.actions(index, &group, cx)),
            );
        let click = {
            let on_event = self.on_event.clone();
            let target = match &card.target {
                Target::Folder { directory, path } => Target::Folder {
                    directory: directory.clone(),
                    path: path.clone(),
                },
                Target::Item(item) => Target::Item(*item),
            };
            let parent = matches!(card.face, Face::Parent);
            move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
                let shift = event.modifiers().shift;
                let event = match &target {
                    Target::Folder { path, .. }
                        if !parent && (modes.selection_mode || modes.inline_selection && shift) =>
                    {
                        GridEvent::SelectFolder(path.clone())
                    }
                    Target::Folder { directory, .. } => GridEvent::Open(directory.clone()),
                    Target::Item(item) => {
                        use posto_engine::media::media_browser::file_card_click;
                        match file_card_click(modes, shift) {
                            CardAction::ToggleSelection => GridEvent::Select(*item),
                            CardAction::Pick => GridEvent::Pick(*item),
                            CardAction::Edit => GridEvent::Edit(*item),
                            CardAction::Nothing => return,
                        }
                    }
                };
                on_event(event, window, cx);
            }
        };
        v_flex()
            .id(group.clone())
            .group(group.clone())
            .w(px(width))
            .flex_none()
            .when(!card.enabled, |card| card.opacity(0.5))
            .child(preview)
            .child(
                div()
                    .pt_1()
                    .h(px(NAME_HEIGHT + 4.))
                    .w_full()
                    .truncate()
                    .text_xs()
                    .line_height(px(NAME_HEIGHT))
                    .child(card.name.clone()),
            )
            .children(card.detail.clone().map(|detail| {
                div()
                    .h(px(DETAIL_HEIGHT))
                    .w_full()
                    .truncate()
                    .text_xs()
                    .line_height(px(DETAIL_HEIGHT))
                    .text_color(muted)
                    .child(detail)
            }))
            .when(interactive, |element| {
                element
                    .role(Role::Button)
                    .aria_label(self.label(card))
                    .focusable()
                    .tab_index(0)
                    .cursor_pointer()
                    .rounded(RADIUS)
                    .focus_visible(|card| card.bg(chosen))
                    .on_click(click)
            })
            .when_some(card.drag.clone(), |element, drag| {
                let on_event = self.on_event.clone();
                element.on_drag(drag, move |drag, _, window, cx| {
                    cx.stop_propagation();
                    on_event(GridEvent::DragStart(drag.clone()), window, cx);
                    let drag = drag.clone();
                    cx.new(|_| drag)
                })
            })
            .map(|element| match &card.target {
                Target::Folder { path, .. } => self.drop_target(element, path, cx),
                Target::Item(_) => element,
            })
    }

    fn label(&self, card: &Card) -> String {
        let action = match card.target {
            Target::Folder { .. } => "Open",
            Target::Item(_) if self.modes.selection_mode => "Select",
            Target::Item(_) if self.modes.can_pick => "Choose",
            Target::Item(_) if self.modes.can_edit => "Edit",
            Target::Item(_) => "Delete",
        };
        match card.face {
            Face::Parent => "Go up a directory".to_string(),
            _ => format!("{action} {}", card.name),
        }
    }

    fn face(&self, card: &Card, cx: &App) -> AnyElement {
        let icon = |icon: IconName| Icon::new(icon).with_size(px(28.)).into_any_element();
        match &card.face {
            Face::Parent => icon(IconName::FolderUp),
            Face::File(name) => icon(*name),
            Face::Image(path) => Thumbnail::new(path.clone(), 480)
                .contain()
                .into_any_element(),
            Face::Stored(path) => Thumbnail::new(path.clone(), 480)
                .contain()
                .missing_text("No preview")
                .into_any_element(),
            Face::Folder(previews) if previews.is_empty() => icon(IconName::Folder),
            Face::Folder(previews) => {
                let picture = |path: &String| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_hidden()
                        .child(Thumbnail::new(Some(path.clone()), 320))
                };
                let half = previews.len().div_ceil(2);
                let rows: Vec<&[String]> = match previews.len() {
                    1 | 2 => vec![previews.as_slice()],
                    _ => vec![&previews[..half], &previews[half..]],
                };
                v_flex()
                    .size_full()
                    .gap(px(2.))
                    .p(px(2.))
                    .children(rows.into_iter().map(|row| {
                        h_flex()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .gap(px(2.))
                            .children(row.iter().map(picture))
                    }))
                    .child(
                        div()
                            .absolute()
                            .right(px(5.))
                            .bottom(px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(24.))
                            .rounded_full()
                            .border_1()
                            .border_color(cx.color(Token::BackgroundModifierBorder))
                            .bg(cx.color(Token::BackgroundModifierMessage))
                            .child(Icon::new(IconName::Folder).small()),
                    )
                    .into_any_element()
            }
        }
    }

    /// The circle that selects a card: always there while selecting, on hover
    /// otherwise.
    fn selection_mark(&self, index: usize, group: &SharedString, cx: &App) -> Option<AnyElement> {
        let card = &self.cards[index];
        let selectable = self.modes.selection_mode || self.modes.inline_selection;
        if !selectable || !card.enabled || matches!(card.face, Face::Parent) {
            return None;
        }
        let event = match &card.target {
            Target::Folder { path, .. } => Err(path.clone()),
            Target::Item(item) => Ok(*item),
        };
        let on_event = self.on_event.clone();
        let (selected, primary) = (card.selected, cx.color(Token::InteractiveAccent));
        let on_picture = cx.color_on(Token::BackgroundModifierMessage);
        let verb = if selected { "Deselect" } else { "Select" };
        Some(
            div()
                .id(SharedString::from(format!("{group}-select")))
                .role(Role::CheckBox)
                .aria_label(format!("{verb} {}", card.name))
                .absolute()
                .top(px(6.))
                .left(px(6.))
                .size(px(18.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_2()
                .border_color(if selected { primary } else { on_picture })
                .bg(if selected {
                    primary
                } else {
                    cx.color(Token::BackgroundModifierMessage).opacity(0.4)
                })
                .text_color(cx.color(Token::TextOnAccent))
                .when(!selected && !self.modes.selection_mode, |mark| {
                    mark.invisible()
                        .group_hover(group.clone(), |mark| mark.visible())
                })
                .when(selected, |mark| {
                    mark.child(Icon::new(IconName::Check).with_size(px(11.)))
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    let event = match &event {
                        Ok(item) => GridEvent::Select(*item),
                        Err(path) => GridEvent::SelectFolder(path.clone()),
                    };
                    on_event(event, window, cx);
                })
                .into_any_element(),
        )
    }

    fn actions(&self, index: usize, group: &SharedString, cx: &App) -> Vec<AnyElement> {
        let card = &self.cards[index];
        let Target::Item(item) = card.target else {
            return Vec::new();
        };
        let button = |name: &str, icon: IconName, color: Token, event: fn(usize) -> GridEvent| {
            let on_event = self.on_event.clone();
            div()
                .id(SharedString::from(format!("{group}-{name}")))
                .role(Role::Button)
                .aria_label(format!("{name} {}", card.name))
                .absolute()
                .right(px(5.))
                .size(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(RADIUS_SMALL)
                .bg(cx.color(color))
                .text_color(cx.color_on(color))
                .shadow_sm()
                .invisible()
                .group_hover(group.clone(), |button| button.visible())
                .hover(|button| button.opacity(0.85))
                .child(Icon::new(icon).with_size(px(14.)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    on_event(event(item), window, cx);
                })
        };
        let mut buttons = Vec::new();
        if self.modes.can_edit {
            let color = Token::BackgroundModifierMessage;
            let edit = button("Edit", IconName::Pencil, color, GridEvent::Edit);
            buttons.push(edit.top(px(5.)).into_any_element());
        }
        if self.modes.can_delete {
            let red = Token::BackgroundModifierError;
            let delete = button("Delete", IconName::Trash, red, GridEvent::Delete);
            buttons.push(delete.bottom(px(5.)).into_any_element());
        }
        buttons
    }

    fn drop_target(&self, element: Stateful<Div>, path: &str, cx: &App) -> Stateful<Div> {
        let highlight = cx.color(Token::BackgroundModifierActiveHover);
        element
            .when_some(self.scope.clone(), |element, scope| {
                let (on_event, path) = (self.on_event.clone(), path.to_string());
                let into = path.clone();
                element
                    .can_drop(move |dragged, _, _| {
                        dragged
                            .downcast_ref::<MediaDrag>()
                            .is_none_or(|drag| accepts_drag(&scope, &into, drag))
                    })
                    .drag_over::<MediaDrag>(move |element, _, _, _| element.bg(highlight))
                    .on_drop(move |drag: &MediaDrag, window, cx| {
                        cx.stop_propagation();
                        on_event(GridEvent::Drop(drag.clone(), path.clone()), window, cx);
                    })
            })
            .when_some(self.on_files.clone(), |element, on_files| {
                let path = path.to_string();
                element
                    .drag_over::<ExternalPaths>(move |element, _, _, _| element.bg(highlight))
                    .on_drop(move |files: &ExternalPaths, window, cx| {
                        cx.stop_propagation();
                        on_files(path_strings(files.paths()), path.clone(), window, cx);
                    })
            })
    }
}

/// Whether a folder at `path`, in a browser of `scope`, takes a drag. A
/// folder can't go into itself.
fn accepts_drag(scope: &str, path: &str, drag: &MediaDrag) -> bool {
    drag.scope == scope && drag.selection.items.iter().all(|item| item.id != path)
}

/// How fast, and which way, a drag at `y` scrolls a grid from `top` to
/// `bottom`: faster the closer it is to an edge, and not at all away from them.
pub fn edge_scroll(y: f32, top: f32, bottom: f32) -> f32 {
    let zone = EDGE.min((bottom - top) / 4.);
    if zone <= 0. || y < top - EDGE || y > bottom + EDGE {
        return 0.;
    }
    let speed = |depth: f32| EDGE_SPEED * (depth / zone).clamp(0., 1.);
    if y < top + zone {
        -speed(top + zone - y)
    } else if y > bottom - zone {
        speed(y - (bottom - zone))
    } else {
        0.
    }
}

/// Columns that fit, and how wide each is.
fn columns(available: f32, min_width: f32) -> (usize, f32) {
    let count = ((available + GAP_X) / (min_width + GAP_X)).floor().max(1.);
    (count as usize, (available - GAP_X * (count - 1.)) / count)
}

/// Which rows touch the visible part, given each row's height.
fn visible_rows(heights: &[f32], top: f32, bottom: f32) -> (Range<usize>, f32) {
    let (mut first, mut offset) = (0, 0.);
    while first < heights.len() && offset + heights[first] + GAP_Y < top {
        offset += heights[first] + GAP_Y;
        first += 1;
    }
    let (mut last, mut end) = (first, offset);
    while last < heights.len() && end < bottom {
        end += heights[last] + GAP_Y;
        last += 1;
    }
    (first..last, offset)
}

impl RenderOnce for CardGrid {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let bounds = self.scroll.bounds();
        let available = f32::from(bounds.size.width);
        let (count, width) = columns(available, self.min_width);
        let width = width.max(1.);
        let heights: Vec<f32> = self
            .cards
            .chunks(count)
            .map(|row| row.iter().map(|card| card.height(width)).fold(0., f32::max))
            .collect();
        let total: f32 = heights.iter().map(|height| height + GAP_Y).sum();
        let top = -f32::from(self.scroll.offset().y);
        let (rows, offset) = visible_rows(
            &heights,
            top - OVERSCAN,
            top + f32::from(bounds.size.height) + OVERSCAN,
        );
        let actions = show_card_actions(self.modes, window.modifiers().shift) && !self.hide_actions;
        // Nothing is known about the space until it has been laid out once.
        let rows: Vec<_> = if available > 0. {
            rows.map(|row| {
                let cards = row * count..((row + 1) * count).min(self.cards.len());
                h_flex()
                    .items_start()
                    .gap(px(GAP_X))
                    .pb(px(GAP_Y))
                    .h(px(heights[row] + GAP_Y))
                    .children(cards.map(|index| self.card(index, width, actions, cx)))
            })
            .collect()
        } else {
            Vec::new()
        };
        let scroll = self.scroll.clone();
        // How fast a drag near an edge is scrolling the grid, in a grid that
        // takes drags.
        let edge = self.scope.is_some().then(|| {
            let key = SharedString::from(format!("{}-edge-scroll", self.id));
            window.use_keyed_state(key, cx, |_, _| 0f32)
        });
        let scrolling = edge.clone();
        div()
            .id(self.id.clone())
            .relative()
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            // Holding Shift turns clicks into selecting.
            .on_modifiers_changed(|_, window, _| window.refresh())
            .when_some(edge, |grid, edge| {
                grid.on_drag_move(move |event: &DragMoveEvent<MediaDrag>, _, cx| {
                    let (position, bounds) = (event.event.position, event.bounds);
                    let across = position.x >= bounds.left() && position.x <= bounds.right();
                    let speed = match across {
                        true => edge_scroll(
                            f32::from(position.y),
                            f32::from(bounds.top()),
                            f32::from(bounds.bottom()),
                        ),
                        false => 0.,
                    };
                    edge.update(cx, |edge, _| *edge = speed);
                })
            })
            .child(
                canvas(
                    move |_, window, cx| {
                        if scroll.bounds().size != bounds.size {
                            window.request_animation_frame();
                        }
                        let Some(edge) = &scrolling else { return };
                        let speed = *edge.read(cx);
                        if speed == 0. {
                            return;
                        }
                        if !cx.has_active_drag() {
                            edge.update(cx, |edge, _| *edge = 0.);
                            return;
                        }
                        // The pointer may rest by the edge, so this goes on
                        // frame by frame rather than as it moves.
                        let offset = scroll.offset();
                        let lowest = -f32::from(scroll.max_offset().y);
                        let y = (f32::from(offset.y) - speed).clamp(lowest.min(0.), 0.);
                        scroll.set_offset(point(offset.x, px(y)));
                        window.request_animation_frame();
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_0(),
            )
            .child(v_flex().w_full().h(px(total)).pt(px(offset)).children(rows))
    }
}

#[cfg(test)]
mod tests {
    use super::{columns, edge_scroll, visible_rows, EDGE_SPEED};

    #[test]
    fn cards_fill_the_width() {
        assert_eq!(columns(320., 100.), (3, 100.));
        assert_eq!(columns(90., 100.), (1, 90.));
    }

    #[test]
    fn drags_near_an_edge_scroll_toward_it() {
        assert_eq!(edge_scroll(300., 0., 600.), 0.);
        assert_eq!(edge_scroll(0., 0., 600.), -EDGE_SPEED);
        assert_eq!(edge_scroll(600., 0., 600.), EDGE_SPEED);
        assert!(edge_scroll(24., 0., 600.) < 0. && edge_scroll(24., 0., 600.) > -EDGE_SPEED);
        assert!(edge_scroll(580., 0., 600.) > 0.);
        // Just past an edge still scrolls; far from the grid doesn't.
        assert_eq!(edge_scroll(-10., 0., 600.), -EDGE_SPEED);
        assert_eq!(edge_scroll(-200., 0., 600.), 0.);
        assert_eq!(edge_scroll(50., 40., 40.), 0.);
    }

    #[test]
    fn draws_the_rows_in_view() {
        let heights = [92.; 10];
        assert_eq!(visible_rows(&heights, -50., 150.), (0..2, 0.));
        assert_eq!(visible_rows(&heights, 250., 450.), (2..5, 200.));
        assert_eq!(visible_rows(&heights, 5000., 6000.), (10..10, 1000.));
    }
}
