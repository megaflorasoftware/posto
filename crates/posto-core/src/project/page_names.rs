//! The names that a framework's own links have for a site's pages, besides the
//! paths and addresses that every site has.

use regex::Regex;
use std::sync::Arc;

type NamesOf = dyn Fn(&str) -> Vec<String> + Send + Sync;

/// How links name a page: `ref "posts/first"` in Hugo.
#[derive(Clone)]
pub struct PageNames {
    /// The folders that names start from, relative to the site.
    pub folders: Vec<String>,
    /// Finds a name in a document's text, as the group `page`. It can have a
    /// `#` and more after it.
    pub links: &'static Regex,
    /// Every name of the page whose file has this path in one of the folders.
    /// The first is only ever that page's, and those of a page with a file of
    /// the same kind come in the same order.
    pub of: Arc<NamesOf>,
}
