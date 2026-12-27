//! What the Publish dialog shows and allows (`components/PublishModal.tsx`,
//! without its markup).

use super::cdn_plan::CdnPublishPlan;
use super::git_sync::{MediaPublishState, PublishStage};
use super::publish_notes::{
    delete_note, kept_copy_notes, plural, publish_stage_label, upload_notes,
};
use posto_backend::git::{ChangedFile, LeftOut};
use std::collections::HashSet;

/// The commit message the dialog starts with. It must match the backend's
/// fallback in `publish`.
pub const DEFAULT_COMMIT_MESSAGE: &str = "Site updates";

pub const TITLE: &str = "Publish changes";

/// A changed file's badge: label and color.
pub fn status_badge(status: &str) -> (String, &'static str) {
    if status == "??" {
        return ("new".to_string(), "green");
    }
    match status.chars().next() {
        Some('M') => ("modified".to_string(), "yellow"),
        Some('A') => ("added".to_string(), "green"),
        Some('D') => ("deleted".to_string(), "red"),
        Some('R') => ("renamed".to_string(), "blue"),
        _ => (status.to_string(), "gray"),
    }
}

/// The revert control of a row: new files are deleted, after a confirm.
pub fn revert_label(file: &ChangedFile) -> &'static str {
    if file.status == "??" {
        "Delete new file"
    } else {
        "Revert changes"
    }
}

/// The confirm button a new file's revert turns into.
pub const DELETE_NEW_FILE_CONFIRM: &str = "Delete file?";

/// What the dialog body shows above the media notes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PublishBody {
    /// "Could not read changes: …"
    Error(String),
    /// A spinner, with "Checking images…" while media is planned.
    Loading { checking_images: bool },
    /// "No other changes." or "No changes to publish."
    Empty(&'static str),
    /// The collapsed change list; see [`ChangeRow`].
    Changes {
        toggle: String,
        rows: Vec<ChangeRow>,
    },
}

/// One row of the change list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeRow {
    pub file: ChangedFile,
    pub badge: (String, &'static str),
    /// Rows the publish itself adds have nothing on disk to revert.
    pub revertible: bool,
}

/// The dialog's state, worked out from what the app holds.
#[derive(Clone, Debug, PartialEq)]
pub struct PublishDialog {
    pub body: PublishBody,
    /// Lines about CDN media: uploads, deletes, blockers and kept copies.
    pub media_notes: MediaNotes,
    pub publish_error: Option<String>,
    /// Whether the Publish button is enabled, given the message typed.
    pub can_publish: bool,
    /// The progress line, and upload percentage when uploading.
    pub progress: Option<(String, Option<f64>)>,
    pub scope: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaNotes {
    /// "Could not check images: …"
    pub plan_error: Option<String>,
    pub uploads: Vec<String>,
    pub deletes: Option<String>,
    pub blockers: Vec<String>,
    pub kept_copies: Vec<String>,
}

fn media_notes(media: &MediaPublishState) -> MediaNotes {
    if let Some(error) = &media.plan_error {
        return MediaNotes {
            plan_error: Some(format!("Could not check images: {error}")),
            ..MediaNotes::default()
        };
    }
    let Some(plan) = media.plan.as_ref().filter(|plan| {
        !(plan.uploads.is_empty() && plan.deletes.is_empty() && plan.blockers.is_empty())
    }) else {
        return MediaNotes::default();
    };
    MediaNotes {
        plan_error: None,
        uploads: upload_notes(plan, &media.sources),
        deletes: delete_note(plan),
        blockers: plan.blockers.clone(),
        kept_copies: kept_copy_notes(&plan.warnings),
    }
}

fn pending_uploads(plan: Option<&CdnPublishPlan>) -> usize {
    plan.map_or(0, |plan| plan.uploads.len() + plan.deletes.len())
}

/// Works out the dialog. `changes` and `error` are the working tree's own
/// change list and its read error; `media` is `None` for apps without CDN
/// publishing.
pub fn publish_dialog(
    changes: Option<&[ChangedFile]>,
    error: Option<&str>,
    media: Option<&MediaPublishState>,
    publishing: bool,
    commit_message: &str,
    scope_label: Option<&str>,
) -> PublishDialog {
    let plan = media.and_then(|media| media.plan.as_ref());
    let planning = media.is_some_and(|media| media.planning);
    // The end state: the plan's rewrites and removals applied.
    let shown = media
        .and_then(|media| media.preview_changes.as_deref())
        .or(changes);
    let pending = pending_uploads(plan);
    let nothing_to_publish = shown.is_none_or(|shown| shown.is_empty() && pending == 0);
    let blocked = plan.is_some_and(|plan| !plan.blockers.is_empty()) || planning;
    let body = if let Some(error) = error {
        PublishBody::Error(format!("Could not read changes: {error}"))
    } else {
        match shown {
            Some(shown) if !(planning && !publishing) => {
                if shown.is_empty() {
                    PublishBody::Empty(if pending > 0 {
                        "No other changes."
                    } else {
                        "No changes to publish."
                    })
                } else {
                    let actual: HashSet<(String, String)> = changes
                        .unwrap_or_default()
                        .iter()
                        .map(|file| (file.status.clone(), file.path.clone()))
                        .collect();
                    PublishBody::Changes {
                        toggle: plural(shown.len(), "changed file", "changed files"),
                        rows: shown
                            .iter()
                            .map(|file| ChangeRow {
                                badge: status_badge(&file.status),
                                revertible: actual
                                    .contains(&(file.status.clone(), file.path.clone())),
                                file: file.clone(),
                            })
                            .collect(),
                    }
                }
            }
            _ => PublishBody::Loading {
                checking_images: planning,
            },
        }
    };
    let progress = media
        .and_then(|media| media.stage.as_ref())
        .filter(|_| publishing)
        .map(|stage| {
            let percent = match stage {
                PublishStage::Uploading { completed, total } => Some(if *total > 0 {
                    *completed as f64 / *total as f64 * 100.0
                } else {
                    0.0
                }),
                _ => None,
            };
            (publish_stage_label(stage), percent)
        });
    PublishDialog {
        body,
        media_notes: media.map(media_notes).unwrap_or_default(),
        publish_error: media.and_then(|media| media.publish_error.clone()),
        can_publish: !nothing_to_publish && !blocked && !commit_message.trim().is_empty(),
        progress,
        scope: scope_label.map(|label| format!("Showing changes in {label}")),
    }
}

/// What the dialog says about files that aren't published because the site's
/// tools wrote them. Its details stay folded away until asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftOutNote {
    pub toggle: String,
    pub paths: Vec<String>,
}

pub const LEFT_OUT_REASON: &str = "Your site's tools wrote this, and write it again when the \
     site is built, so Posto doesn't publish it. If your site does need it in its repository, \
     commit it once with Git, and Posto will publish it from then on.";

pub const IGNORE_LEFT_OUT: &str = "Add to .gitignore";

/// `None` when nothing is left out.
pub fn left_out_note(left_out: &[LeftOut]) -> Option<LeftOutNote> {
    let toggle = match left_out {
        [] => return None,
        [only] => format!("{} is left out", only.path),
        several => format!("{} generated items are left out", several.len()),
    };
    Some(LeftOutNote {
        toggle,
        paths: left_out.iter().map(|item| item.path.clone()).collect(),
    })
}

/// What closing the dialog does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseAction {
    /// Dismissing the password form cancels the publish.
    CancelCredential,
    Close,
    /// It can't be dismissed while a publish runs.
    Stay,
}

pub fn close_action(media: Option<&MediaPublishState>, publishing: bool) -> CloseAction {
    if media.is_some_and(|media| media.credential_request.is_some()) {
        CloseAction::CancelCredential
    } else if publishing {
        CloseAction::Stay
    } else {
        CloseAction::Close
    }
}

/// The message Publish sends: trimmed.
pub fn commit_message_to_send(typed: &str) -> String {
    typed.trim().to_string()
}
