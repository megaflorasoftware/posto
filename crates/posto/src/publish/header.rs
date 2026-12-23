//! The preview toolbar's git controls: the deployment ring, the branch
//! chooser (`DeploymentControl.tsx`, `BranchChooser.tsx`) and the Publish
//! or Fetch Changes button.

use super::controller::SiteGit;
use crate::ui::{header_button, icon_button};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::progress::ProgressCircle;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, ColorName, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::{prelude::*, IntoElement, *};
use posto_core::github::deployment::DeploymentRing;
use posto_engine::publish::branches::{
    branch_choices, branch_title, chooser_label, create_label, pick_switches, BranchPick,
    CHOOSER_PLACEHOLDER, NO_BRANCHES,
};
use posto_engine::publish::deployment::{ring_color, ring_tooltip, RingColor, CONTROL_LABEL};
use posto_engine::publish::git_sync::{HeaderAction, FETCH_LABEL, PUBLISH_LABEL};

/// A ring color as the theme draws it.
pub fn ring_hsla(color: RingColor, cx: &App) -> Hsla {
    let scale = if cx.theme().is_dark() { 400 } else { 600 };
    match color {
        RingColor::Blue => ColorName::Blue.scale(scale),
        RingColor::Gray => ColorName::Gray.scale(scale),
        RingColor::Teal => ColorName::Teal.scale(scale),
        RingColor::Red => ColorName::Red.scale(scale),
    }
}

/// The check or cross inside a finished ring.
pub fn ring_mark(ring: &DeploymentRing, size: Pixels, cx: &App) -> Option<AnyElement> {
    ring.done.then(|| {
        let (icon, color) = if ring.success {
            (IconName::Check, RingColor::Teal)
        } else {
            (IconName::X, RingColor::Red)
        };
        Icon::new(icon)
            .with_size(size)
            .text_color(ring_hsla(color, cx))
            .into_any_element()
    })
}

const BRANCH_NAME_WIDTH: Pixels = px(140.);

/// The branch, and a menu to switch to another.
pub struct BranchChooser {
    git: Entity<SiteGit>,
    /// How wide the branch's name may get. Without room there's just the icon.
    name_width: Pixels,
    chooser_open: bool,
    query: Entity<InputState>,
}

impl BranchChooser {
    pub fn new(git: Entity<SiteGit>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&git, |_, _, cx| cx.notify()).detach();
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(CHOOSER_PLACEHOLDER));
        cx.subscribe_in(&query, window, |this, _, event, window, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { .. } => {
                let pick = this.choices(cx).on_enter();
                if let Some(pick) = pick {
                    this.choose(pick, window, cx);
                }
            }
            _ => {}
        })
        .detach();
        Self {
            git,
            name_width: BRANCH_NAME_WIDTH,
            chooser_open: false,
            query,
        }
    }

    fn choices(&self, cx: &App) -> posto_engine::publish::branches::BranchChoices {
        branch_choices(
            &self.query.read(cx).value(),
            &self.git.read(cx).branches.branches,
        )
    }

    /// Limits the branch's name to the room there is, from the next frame.
    pub fn set_room(&mut self, room: Pixels) {
        self.name_width = room.min(BRANCH_NAME_WIDTH);
    }

    /// Whether the branch menu, which hangs over the preview, is open.
    pub fn is_open(&self) -> bool {
        self.chooser_open
    }

    fn set_chooser_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.chooser_open = open;
        if open {
            self.query
                .update(cx, |query, cx| query.set_value("", window, cx));
            self.query.update(cx, |query, cx| query.focus(window, cx));
            self.git.update(cx, |git, cx| git.load_branches(cx));
        }
        cx.notify();
    }

    fn choose(&mut self, pick: BranchPick, window: &mut Window, cx: &mut Context<Self>) {
        self.chooser_open = false;
        cx.notify();
        let current = self.git.read(cx).branches.branch.clone();
        if pick_switches(current.as_deref(), &pick) {
            self.git
                .update(cx, |git, cx| git.select_branch(pick, window, cx));
        }
    }

    fn render_branches(&self, branch: SharedString, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let switching = self.git.read(cx).branches.switching;
        let choices = self.choices(cx);
        let query = self.query.clone();
        let trigger = Button::new("branch-chooser")
            .ghost()
            .text_color(cx.theme().muted_foreground)
            .small()
            .compact()
            .icon(Icon::new(IconName::GitBranch).with_size(px(12.)))
            .loading(switching)
            .accessibility_label(chooser_label(&branch))
            .tooltip(branch.clone())
            .when(self.name_width >= px(20.), |trigger| {
                trigger.child(
                    div()
                        .max_w(self.name_width)
                        .truncate()
                        .child(branch.clone()),
                )
            });
        Popover::new("branch-chooser-popover")
            .open(self.chooser_open)
            .on_open_change({
                let this = this.clone();
                move |open, window, cx| {
                    let open = *open;
                    this.update(cx, |this, cx| this.set_chooser_open(open, window, cx))
                        .ok();
                }
            })
            .trigger(trigger)
            .content(move |_, _, cx| {
                let muted = cx.theme().muted_foreground;
                let row = |id: ElementId| {
                    h_flex()
                        .id(id)
                        .role(Role::ListBoxOption)
                        .w_full()
                        .gap_2()
                        .px_2()
                        .py_1p5()
                        .text_sm()
                        .rounded(cx.theme().radius)
                        .cursor_pointer()
                        .hover(|row| row.bg(cx.theme().accent))
                };
                let rows = choices.shown.iter().enumerate().map(|(index, info)| {
                    let pick = BranchPick {
                        name: info.name.clone(),
                        create: false,
                    };
                    let this = this.clone();
                    let icon = if info.local {
                        IconName::Laptop
                    } else {
                        IconName::Cloud
                    };
                    row(("branch", index).into())
                        .aria_label(branch_title(info))
                        .aria_selected(info.current)
                        .tooltip({
                            let title = SharedString::from(branch_title(info));
                            move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(title.clone())
                                    .build(window, cx)
                            }
                        })
                        .child(Icon::new(icon).with_size(px(13.)).text_color(muted))
                        .child(div().flex_1().min_w_0().truncate().child(info.name.clone()))
                        .when(info.current, |row| {
                            row.child(Icon::new(IconName::Check).with_size(px(13.)))
                        })
                        .on_click(move |_, window, cx| {
                            this.update(cx, |this, cx| this.choose(pick.clone(), window, cx))
                                .ok();
                        })
                });
                let create = choices.create.clone().map(|name| {
                    let this = this.clone();
                    let pick = BranchPick {
                        name: name.clone(),
                        create: true,
                    };
                    row("create-branch".into())
                        .role(Role::Button)
                        .aria_label(create_label(&name))
                        .child(
                            Icon::new(IconName::Plus)
                                .with_size(px(13.))
                                .text_color(muted),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(create_label(&name)),
                        )
                        .on_click(move |_, window, cx| {
                            this.update(cx, |this, cx| this.choose(pick.clone(), window, cx))
                                .ok();
                        })
                });
                let empty = (choices.shown.is_empty() && choices.create.is_none()).then(|| {
                    div()
                        .px_2()
                        .py_1p5()
                        .text_sm()
                        .text_color(muted)
                        .child(NO_BRANCHES)
                });
                v_flex()
                    .w(px(280.))
                    .gap_1()
                    .child(Input::new(&query).small().aria_label(CHOOSER_PLACEHOLDER))
                    .child(
                        v_flex()
                            .id("branch-options")
                            .role(Role::ListBox)
                            .max_h(px(240.))
                            .overflow_y_scroll()
                            .children(rows)
                            .children(create)
                            .children(empty),
                    )
            })
    }
}

impl Render for BranchChooser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let branch = self.git.read(cx).branches.branch.clone();
        div()
            .flex_none()
            // Clicks here use the control rather than moving the window.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(branch.map(|branch| self.render_branches(branch.into(), cx)))
    }
}

/// How the latest deployment is doing. Opens the list of them.
pub struct DeploymentStatus {
    git: Entity<SiteGit>,
}

impl DeploymentStatus {
    pub fn new(git: Entity<SiteGit>, cx: &mut Context<Self>) -> Self {
        cx.observe(&git, |_, _, cx| cx.notify()).detach();
        Self { git }
    }
}

impl Render for DeploymentStatus {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let deployment = &self.git.read(cx).deployment;
        let muted = cx.theme().muted_foreground;
        let button = if deployment.has_ring() {
            let ring = deployment.ring();
            let color = ring_hsla(ring_color(ring.state), cx);
            let tooltip = ring_tooltip(&ring);
            // Finished ones look like the icons around them, unless they failed.
            if ring.done && ring.success {
                icon_button("deployment-ring", IconName::CircleCheck, tooltip).text_color(muted)
            } else if ring.done {
                icon_button("deployment-ring", IconName::CircleX, tooltip).text_color(color)
            } else {
                Button::new("deployment-ring")
                    .ghost()
                    .with_size(px(26.))
                    .size(px(26.))
                    .p_0()
                    .tooltip(tooltip)
                    .child(
                        ProgressCircle::new("deployment-ring-progress")
                            .size(px(16.))
                            .value(ring.value as f32)
                            .color(color),
                    )
            }
        } else {
            icon_button("deployment-status", IconName::CirclePlay, CONTROL_LABEL).text_color(muted)
        };
        div()
            .flex_none()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                button
                    .accessibility_label(CONTROL_LABEL)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.git.update(cx, |git, cx| git.open_drawer(window, cx))
                    })),
            )
    }
}

/// Publish… while there's something to publish; Fetch Changes while
/// someone published from elsewhere.
pub struct GitAction {
    git: Entity<SiteGit>,
}

impl GitAction {
    pub fn new(git: Entity<SiteGit>, cx: &mut Context<Self>) -> Self {
        cx.observe(&git, |_, _, cx| cx.notify()).detach();
        Self { git }
    }
}

impl Render for GitAction {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let button = match self.git.read(cx).sync.header_action() {
            // Filled teal, as the old app's; the kit's success button is a tint.
            HeaderAction::FetchChanges { loading } => header_button("fetch-changes", FETCH_LABEL)
                .success()
                .bg(cx.theme().success)
                .text_color(cx.theme().success_foreground)
                .loading(loading)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.git.update(cx, |git, cx| git.fetch_changes(window, cx))
                })),
            HeaderAction::Publish { loading, enabled } => header_button("publish", PUBLISH_LABEL)
                .primary()
                .loading(loading)
                .disabled(!enabled)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.git.update(cx, |git, cx| git.open_publish(window, cx))
                })),
        };
        div()
            .flex_none()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(button)
    }
}
