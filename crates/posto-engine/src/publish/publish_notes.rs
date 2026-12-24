//! The words the Publish dialog uses for media (`packages/editor/src/publishNotes.ts`).

use super::cdn_plan::{CdnPlanWarning, CdnPublishPlan};
use super::git_sync::PublishStage;
use crate::media::ordered_map::OrderedMap;
use posto_core::CdnSource;

/// "1 image", "3 images".
pub fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The line shown while a publish runs.
pub fn publish_stage_label(stage: &PublishStage) -> String {
    match stage {
        PublishStage::Planning => "Checking images…".to_string(),
        PublishStage::Credentials => "Waiting for storage credentials…".to_string(),
        PublishStage::Uploading { completed, total } => format!(
            "Uploading {} ({completed} done)…",
            plural(*total, "image", "images")
        ),
        PublishStage::Applying | PublishStage::Committing => "Saving changes…".to_string(),
        PublishStage::Pushing => "Publishing…".to_string(),
        PublishStage::Finishing => "Finishing…".to_string(),
    }
}

fn add(counts: &mut OrderedMap<usize>, key: &str) {
    let next = counts.get(key).copied().unwrap_or(0) + 1;
    counts.set(key.to_string(), next);
}

/// `error.replace(/\.?$/, ".")`: ends a sentence with exactly one period.
fn sentence(error: &str) -> String {
    format!("{}.", error.strip_suffix('.').unwrap_or(error))
}

/// Explains, grouped by cause, why some images keep their local copy or
/// don't upload.
pub fn kept_copy_notes(warnings: &[CdnPlanWarning]) -> Vec<String> {
    let mut referenced = OrderedMap::new();
    let mut unreadable = OrderedMap::new();
    let mut outside = 0;
    for warning in warnings {
        match warning {
            CdnPlanWarning::Referenced { by, .. } => add(&mut referenced, by),
            CdnPlanWarning::OutsideLibrary { .. } => outside += 1,
            CdnPlanWarning::Unreadable { error, .. } => add(&mut unreadable, error),
        }
    }
    let copies = |count: usize| {
        if count == 1 {
            "The local copy of 1 image".to_string()
        } else {
            format!("Local copies of {count} images")
        }
    };
    let mut notes: Vec<String> = referenced
        .iter()
        .map(|(by, count)| {
            format!(
                "{} will stay after uploading, because {by} still mentions {}.",
                copies(*count),
                if *count == 1 { "it" } else { "them" }
            )
        })
        .collect();
    if outside > 0 {
        notes.push(format!(
            "{} will stay after uploading, because {} outside the library's folder.",
            copies(outside),
            if outside == 1 { "it's" } else { "they're" }
        ));
    }
    notes.extend(unreadable.iter().map(|(error, count)| {
        format!(
            "{} couldn't be read and won't upload: {}",
            plural(*count, "image", "images"),
            sentence(error)
        )
    }));
    notes
}

/// How many images go to each CDN source, named by its label.
pub fn upload_notes(plan: &CdnPublishPlan, sources: &[CdnSource]) -> Vec<String> {
    let mut counts = OrderedMap::new();
    for upload in &plan.uploads {
        add(&mut counts, &upload.source_name);
    }
    counts
        .iter()
        .map(|(name, count)| {
            let label = sources
                .iter()
                .find(|source| source.name == *name)
                .and_then(|source| source.label.as_deref())
                .unwrap_or(name);
            format!(
                "{} will be uploaded to {label}",
                plural(*count, "image", "images")
            )
        })
        .collect()
}

/// The note about recorded CDN deletes, when there are any.
pub fn delete_note(plan: &CdnPublishPlan) -> Option<String> {
    (!plan.deletes.is_empty()).then(|| {
        format!(
            "{} will be removed from the CDN after publishing.",
            plural(plan.deletes.len(), "deleted image", "deleted images")
        )
    })
}
