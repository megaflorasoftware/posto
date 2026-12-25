//! Forms of files that were closed with values that couldn't be saved.

use super::{Form, Unsaved};
use crate::file_paths::{is_at_or_below, moved_path};
use posto_core::{DataEntryRef, FileEntry};

/// Kept until the file, or the entry of a data document, is opened again. An
/// entry is recognized wherever it is by then. One that can't be is still
/// listed as unsaved.
#[derive(Clone, Debug, Default)]
pub struct LeftForms(Vec<Form>);

impl LeftForms {
    /// Keeps a form, if it has anything that isn't in its file.
    pub fn put(&mut self, form: Form) {
        if form.unsaved().is_empty() {
            return;
        }
        if form.data_entry().is_none() {
            self.0.retain(|other| other.path() != form.path());
        }
        self.0.push(form);
    }

    /// The same for whatever is open, if anything is.
    pub fn extend(&mut self, forms: impl IntoIterator<Item = Form>) {
        forms.into_iter().for_each(|form| self.put(form));
    }

    /// The form left for what's opened now, brought up to date.
    pub fn take(
        &mut self,
        path: &str,
        content: &str,
        entry: Option<&DataEntryRef>,
    ) -> Option<Form> {
        self.sync(path, content);
        let index = self.0.iter().position(|form| {
            form.path() == path
                && match (form.data_entry(), entry) {
                    (Some(left), Some(entry)) => {
                        form.notice().is_none()
                            && left.collection == entry.collection
                            && left.path == entry.path
                    }
                    (None, None) => true,
                    _ => false,
                }
        })?;
        Some(self.0.remove(index))
    }

    /// The file changed.
    pub fn sync(&mut self, path: &str, content: &str) {
        let forms = self.0.iter_mut();
        forms
            .filter(|form| form.path() == path)
            .for_each(|form| form.sync(content));
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(Form::path)
    }

    /// A file or folder has another path now.
    pub fn moved(&mut self, from: &str, to: &str) {
        for form in &mut self.0 {
            if let Some(path) = moved_path(form.path(), from, to) {
                form.set_path(&path);
            }
        }
    }

    /// Files that are gone can't be opened again.
    pub fn forget_files(&mut self, gone: impl Fn(&str) -> bool) {
        self.0.retain(|form| !gone(form.path()));
    }

    /// The file or entry was deleted, and what was left of it goes along.
    pub fn forget(&mut self, file: &FileEntry) {
        self.0.retain(|form| {
            let gone = match (form.data_entry(), &file.data_entry) {
                (Some(left), Some(gone)) => {
                    form.path() == file.path
                        && left.collection == gone.collection
                        && left.identity.is_same(&gone.identity)
                }
                (_, Some(_)) => false,
                (_, None) => {
                    let gone = file.folder.as_ref().unwrap_or(&file.path);
                    is_at_or_below(form.path(), gone)
                }
            };
            !gone
        });
    }

    /// What isn't in the files, by path.
    pub fn unsaved(&self) -> Vec<(String, Vec<Unsaved>)> {
        let mut files: Vec<_> = self.0.iter().map(unsaved_in).collect();
        files.sort_by(|(a, _), (b, _)| a.cmp(b));
        files
    }
}

/// What isn't in a form's file, and where that is. An entry of a data file is
/// as if in a folder of that name.
pub fn unsaved_in(form: &Form) -> (String, Vec<Unsaved>) {
    let path = match form.data_entry() {
        Some(entry) => format!("{}/{}", form.path(), entry.id),
        None => form.path().to_string(),
    };
    (path, form.unsaved())
}
