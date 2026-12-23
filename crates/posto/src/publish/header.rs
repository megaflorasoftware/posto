//! The git controls at the window's right: the deployment ring, the branch
//! chooser (`DeploymentControl.tsx`, `BranchChooser.tsx`) and the Publish
//! or Fetch Changes button.

use super::controller::SiteGit;
use crate::ui::{icon_button, plain_button, strip_button, Palette, ICON};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::progress::ProgressCircle;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, ColorName, Disableable as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, IntoElement, *};
use posto_backend::git::BranchInfo;
use posto_core::github::deployment::DeploymentRing;
use posto_engine::publish::branches::{
    branch_choices, chooser_label, create_label, pick_switches, BranchPick, CHOOSER_PLACEHOLDER,
    NO_BRANCHES,
};
use posto_engine::publish::deployment::{ring_color, ring_tooltip, RingColor, CONTROL_LABEL};
use posto_engine::publish::git_sync::{HeaderAction, FETCH_LABEL, PUBLISH_LABEL};
use posto_engine::spotlight::SpotlightItem;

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

/// Opens the dialog to switch branches. There's none without a branch.
pub fn branch_button(git: &Entity<SiteGit>, cx: &App) -> Option<Button> {
    let branches = &git.read(cx).branches;
    let label = chooser_label(branches.branch.as_ref()?);
    let button = icon_button("branch-chooser", IconName::GitBranch, label);
    let git = git.clone();
    Some(
        strip_button(button, false, cx)
            .disabled(branches.switching)
            .on_click(move |_, window, cx| choose_branch(&git, window, cx)),
    )
}

/// A branch to switch to, and the icon it has in the dialog.
type BranchRow = (BranchPick, IconName);

fn branch_rows(git: &Entity<SiteGit>, cx: &App) -> Vec<SpotlightItem<BranchRow>> {
    let branches = &git.read(cx).branches.branches;
    let row = |branch: &BranchInfo| {
        let (description, icon) = match (branch.current, branch.local) {
            (true, _) => ("Current branch", IconName::Check),
            (false, true) => ("On this device", IconName::Laptop),
            (false, false) => ("On GitHub only", IconName::Cloud),
        };
        let pick = BranchPick {
            name: branch.name.clone(),
            create: false,
        };
        SpotlightItem {
            id: branch.name.clone(),
            label: branch.name.clone(),
            description: description.to_string(),
            target: (pick, icon),
        }
    };
    branches.iter().map(row).collect()
}

fn choose_branch(git: &Entity<SiteGit>, window: &mut Window, cx: &mut App) {
    let rows = branch_rows(git, cx);
    let known = !rows.is_empty();
    let picked = git.clone();
    let listed = git.clone();
    let palette = Palette::build(
        CHOOSER_PLACEHOLDER,
        NO_BRANCHES,
        rows,
        move |(pick, _): &BranchRow, window, cx| {
            picked.update(cx, |git, cx| {
                if pick_switches(git.branches.branch.as_deref(), pick) {
                    git.select_branch(pick.clone(), window, cx);
                }
            })
        },
    )
    .icon(|(_, icon)| *icon)
    .create(move |query, cx| {
        let name = branch_choices(query, &listed.read(cx).branches.branches).create?;
        Some(SpotlightItem {
            id: format!("create:{name}"),
            label: create_label(&name),
            description: "From the current branch".to_string(),
            target: (BranchPick { name, create: true }, IconName::Plus),
        })
    });
    let palette = match known {
        true => palette,
        false => palette.loading(),
    };
    let palette = palette.open(window, cx);
    palette.update(cx, |_, cx| {
        cx.observe(git, |palette, git, cx| {
            palette.set_items(branch_rows(&git, cx), cx)
        })
        .detach();
    });
    git.update(cx, |git, cx| git.load_branches(cx));
}

/// Shows how the latest deployment is doing, and is `on` while the sidebar
/// with the rest is open.
pub fn deployment_tab(git: &Entity<SiteGit>, on: bool, cx: &App) -> Button {
    let deployment = &git.read(cx).deployment;
    let button = if deployment.has_ring() {
        let ring = deployment.ring();
        let color = ring_hsla(ring_color(ring.state), cx);
        let tooltip = ring_tooltip(&ring);
        // Finished ones look like the icons around them, unless they failed.
        if ring.done && ring.success {
            strip_button(
                icon_button("deployment-ring", IconName::CircleCheck, tooltip),
                on,
                cx,
            )
        } else if ring.done {
            strip_button(
                icon_button("deployment-ring", IconName::CircleX, tooltip),
                on,
                cx,
            )
            .text_color(color)
        } else {
            strip_button(plain_button("deployment-ring", tooltip), on, cx).child(
                ProgressCircle::new("deployment-ring-progress")
                    .size(ICON)
                    .value(ring.value as f32)
                    .color(color),
            )
        }
    } else {
        strip_button(
            icon_button("deployment-status", IconName::CirclePlay, CONTROL_LABEL),
            on,
            cx,
        )
    };
    button.accessibility_label(CONTROL_LABEL)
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
        let (id, icon, label, loading) = match self.git.read(cx).sync.header_action() {
            HeaderAction::FetchChanges { loading } => (
                "fetch-changes",
                IconName::CloudDownload,
                FETCH_LABEL,
                loading,
            ),
            HeaderAction::Publish { loading, .. } => {
                ("publish", IconName::CloudUpload, PUBLISH_LABEL, loading)
            }
        };
        let button = match loading {
            true => plain_button(id, label)
                .child(Spinner::new().with_size(ICON))
                .disabled(true),
            false => icon_button(id, icon, label),
        };
        let button = match self.git.read(cx).sync.header_action() {
            // Filled teal, as the old app's; the kit's success button is a tint.
            HeaderAction::FetchChanges { .. } => button
                .success()
                .bg(cx.theme().success)
                .text_color(cx.theme().success_foreground)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.git.update(cx, |git, cx| git.fetch_changes(window, cx))
                })),
            HeaderAction::Publish { enabled, .. } => button
                .primary()
                .disabled(!enabled || loading)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.git.update(cx, |git, cx| git.open_publish(window, cx))
                })),
        };
        div().flex_none().child(button)
    }
}
