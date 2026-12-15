//! The branch chooser: the current branch, the list, and switching with a
//! safe-then-confirm-force flow (`hooks/useBranches.ts` and
//! `components/BranchConflictDialog.tsx`).
//!
//! As with [`super::git_sync`], [`Branches`] holds what the header reads and
//! the functions block; the app runs them off the UI thread and reports back
//! with the root they were for.

use crate::media::image_library_references::JS_SPACE;
use posto_backend::git::{BranchInfo, CheckoutOutcome};
use regex::Regex;
use std::sync::LazyLock;

// JavaScript's `\s`, which differs from Rust's at the edges.
static SPACES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("[{JS_SPACE}]+")).expect("regex"));
static DISALLOWED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[~^:?*\[\]\\@{}]").expect("regex"));
static DOTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.{2,}").expect("regex"));
static SLASHES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/{2,}").expect("regex"));
static DASHES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-{2,}").expect("regex"));
static EDGES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[-./]+|[-./]+$").expect("regex"));

/// Turns free text into a valid, conventional branch name: lowercase, spaces
/// to dashes, and the characters git ref names disallow stripped. Slashes are
/// kept so grouped names like "feature/foo" work.
pub fn slugify_branch_name(input: &str) -> String {
    let lower = input.to_lowercase();
    let dashed = SPACES.replace_all(&lower, "-");
    let allowed = DISALLOWED.replace_all(&dashed, "");
    let dots = DOTS.replace_all(&allowed, ".");
    let slashes = SLASHES.replace_all(&dots, "/");
    let dashes = DASHES.replace_all(&slashes, "-");
    let unlocked = dashes.strip_suffix(".lock").unwrap_or(&dashes);
    EDGES.replace_all(unlocked, "").into_owned()
}

/// A safe checkout refused because these files' unpublished changes would be
/// lost; drives the confirm-discard dialog for a forced retry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchConflict {
    pub branch: String,
    pub files: Vec<String>,
}

/// The current branch, or `None` when the chooser should hide: no
/// repository, a detached HEAD, or no commits yet.
pub fn current_branch(root: &str) -> Option<String> {
    posto_backend::git::current_branch(root.to_string())
        .ok()
        .flatten()
}

/// The chooser's local list, shown at once. Refresh the remote side after
/// with [`refreshed_branches`].
pub fn list_branches(root: &str) -> Vec<BranchInfo> {
    posto_backend::git::list_branches(root.to_string()).unwrap_or_default()
}

/// Fetches, then lists again. `None` when offline or there's no remote, which
/// leaves the remote side as last fetched.
pub fn refreshed_branches(root: &str) -> Option<Vec<BranchInfo>> {
    posto_backend::git::fetch_upstream(root.to_string()).ok()?;
    posto_backend::git::list_branches(root.to_string()).ok()
}

/// Checks out a branch, creating it from HEAD when `create`. `force`
/// discards local edits in the way.
pub fn checkout(
    root: &str,
    name: &str,
    create: bool,
    force: bool,
) -> Result<CheckoutOutcome, String> {
    posto_backend::git::checkout_branch(root.to_string(), name.to_string(), create, force)
}

/// What a switch did, for the app to act on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwitchResult {
    /// The working tree changed: reload open content.
    Switched,
    /// Local edits are in the way; [`Branches::conflict`] is set.
    Conflict,
    /// "Could not switch branch: …", for the app's error display.
    Failed(String),
}

#[derive(Clone, Debug, Default)]
pub struct Branches {
    root: Option<String>,
    /// `None` hides the chooser.
    pub branch: Option<String>,
    pub branches: Vec<BranchInfo>,
    pub switching: bool,
    pub conflict: Option<BranchConflict>,
}

impl Branches {
    /// Opens another site (or none). Read its [`current_branch`] next.
    pub fn set_root(&mut self, root: Option<&str>) {
        self.root = root.map(str::to_string);
        self.conflict = None;
        if root.is_none() {
            self.branch = None;
            self.branches.clear();
        }
    }

    pub fn root(&self) -> Option<&str> {
        self.root.as_deref()
    }

    fn current(&self, root: &str) -> bool {
        self.root.as_deref() == Some(root)
    }

    pub fn branch_loaded(&mut self, root: &str, branch: Option<String>) {
        if self.current(root) {
            self.branch = branch;
        }
    }

    /// The local list, which shows as soon as it's read.
    pub fn branches_loaded(&mut self, branches: Vec<BranchInfo>) {
        self.branches = branches;
    }

    /// The list after a fetch, if the same site is still open.
    pub fn branches_refreshed(&mut self, root: &str, branches: Option<Vec<BranchInfo>>) {
        if let (true, Some(branches)) = (self.current(root), branches) {
            self.branches = branches;
        }
    }

    /// Locks switching. Returns the root to switch in, or `None` while a
    /// switch runs or with no site open.
    pub fn begin_switch(&mut self) -> Option<String> {
        if self.switching {
            return None;
        }
        let root = self.root.clone()?;
        self.switching = true;
        Some(root)
    }

    /// After [`checkout`] for `name`.
    pub fn switch_finished(
        &mut self,
        root: &str,
        name: &str,
        outcome: Result<CheckoutOutcome, String>,
    ) -> SwitchResult {
        self.switching = false;
        match outcome {
            Ok(outcome) if !outcome.switched => {
                self.conflict = Some(BranchConflict {
                    branch: name.to_string(),
                    files: outcome.conflicts,
                });
                SwitchResult::Conflict
            }
            Ok(_) => {
                self.conflict = None;
                if self.current(root) {
                    self.branch = Some(name.to_string());
                }
                SwitchResult::Switched
            }
            Err(error) => SwitchResult::Failed(format!("Could not switch branch: {error}")),
        }
    }

    /// Takes the conflicted switch to retry with `force`, discarding the
    /// listed edits. `None` when there's no conflict.
    pub fn take_conflict_for_force(&mut self) -> Option<String> {
        self.conflict.take().map(|conflict| conflict.branch)
    }

    pub fn clear_conflict(&mut self) {
        self.conflict = None;
    }
}

/// The conflict dialog's words.
pub mod conflict_dialog {
    use super::BranchConflict;

    pub const TITLE: &str = "Unpublished changes in the way";
    pub const ADVICE: &str = "Publish first to keep them, or discard them and switch.";
    pub const CANCEL: &str = "Cancel";
    pub const DISCARD: &str = "Discard changes and switch";

    /// The sentence above the file list.
    pub fn explanation(conflict: &BranchConflict) -> String {
        format!(
            "Switching to {} would overwrite your unpublished changes to these files:",
            conflict.branch
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowercases_and_dashes_free_text() {
        assert_eq!(slugify_branch_name("My New Feature"), "my-new-feature");
    }

    #[test]
    fn keeps_grouping_slashes() {
        assert_eq!(
            slugify_branch_name("feature/Summer Refresh"),
            "feature/summer-refresh"
        );
    }

    #[test]
    fn strips_characters_git_refs_disallow() {
        assert_eq!(
            slugify_branch_name("what?~is:this*[here]"),
            "whatisthishere"
        );
        assert_eq!(slugify_branch_name("--odd..name//x--"), "odd.name/x");
        assert_eq!(slugify_branch_name("topic.lock"), "topic");
    }

    #[test]
    fn empty_input_stays_empty() {
        assert_eq!(slugify_branch_name("  "), "");
    }
}
