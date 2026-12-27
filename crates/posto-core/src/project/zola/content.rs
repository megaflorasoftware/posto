//! A Zola site's content as collections: the folders in `content/`, the pages
//! outside of those, and the pages of sections.

use super::config::ZolaConfig;
use crate::frontmatter::FrontmatterFormat;
use crate::paths::{below, capitalized, folder_of, joined, name_of};
use crate::project::adapter::DerivedConfig;
use crate::project::conventions::{
    add_apart, derived, described, field, link_references, list, site_files, suggesting, Entries,
};
use crate::project::data_files::settings_file;
use crate::schema::usage::FieldUsage;
use crate::types::{Collection, EntryLayout, Field, ProjectIo};
use std::collections::BTreeMap;

const CONTENT: &str = "content";

/// The folder that a page is in as one of its section's, relative to the site.
/// A page can have a folder of its own.
pub(super) fn section_of(path: &str) -> &str {
    match name_of(path).starts_with("index.") {
        true => folder_of(folder_of(path)),
        false => folder_of(path),
    }
}

/// The field a section sorts its pages by. Zola leaves out those without it.
pub(super) fn sorted_by(root: &str, section: &str, io: &dyn ProjectIo) -> Option<&'static str> {
    let section = io.front_matter(&format!("{root}/{section}/_index.md"))?;
    match section.values.get("sort_by")?.as_str()? {
        "date" => Some("date"),
        "weight" => Some("weight"),
        _ => None,
    }
}

/// The greatest weight that a page in a section has.
pub(super) fn last_weight(root: &str, section: &str, io: &dyn ProjectIo) -> Result<i64, String> {
    let files = site_files(&format!("{root}/{section}"), &[], &["md"], io)?;
    let own = files.iter().filter(|path| section_of(path).is_empty());
    let weights = own.filter_map(|path| {
        let page = io.front_matter(&format!("{root}/{section}/{path}"))?;
        page.values.get("weight")?.as_i64()
    });
    Ok(weights.max().unwrap_or(0))
}

/// What Zola itself does with a key. `of_section` is for a section's page.
fn known_field(name: &str, of_section: bool, taxonomies: &FieldUsage) -> Option<Field> {
    let text = |description| described(field(name, "string"), description);
    let switch = |description| described(field(name, "boolean"), description);
    let choice = |values: &[&str]| values.iter().map(|value| value.to_string()).collect();
    if name.starts_with("taxonomies.") {
        return Some(suggesting(
            list(field(name, "string")),
            taxonomies.used_values(name),
        ));
    }
    Some(match name {
        "title" | "author" => field(name, "string"),
        "description" => field(name, "text"),
        "date" => described(
            field(name, "date"),
            "Without one, it's the date in the file's name, if that has one.",
        ),
        "updated" => described(field(name, "date"), "When it was last changed."),
        "weight" => described(field(name, "number"), "Those with a lower one come first."),
        "draft" => switch("Drafts aren't on the published site."),
        "slug" => text("The last part of the page's address, instead of the file's name."),
        "path" => text("The page's whole address."),
        "template" => text("The template that shows the page."),
        "aliases" => described(
            list(field(name, "string")),
            "Older addresses that lead here.",
        ),
        "authors" => list(field(name, "string")),
        "taxonomies" | "extra" => field(name, "object"),
        "in_search_index" | "include_in_feeds" | "render" | "hidden" => field(name, "boolean"),
        "sort_by" if of_section => suggesting(
            text("Pages without the field it names aren't on the site."),
            choice(&["date", "update_date", "title", "weight", "slug", "none"]),
        ),
        "paginate_by" if of_section => field(name, "number"),
        "page_template" if of_section => text("The template that shows the section's pages."),
        "redirect_to" if of_section => field(name, "string"),
        "transparent" if of_section => {
            switch("Its pages are the section's above it too, as for the years of a blog.")
        }
        "insert_anchor_links" if of_section => suggesting(
            field(name, "string"),
            choice(&["left", "right", "heading", "none"]),
        ),
        _ => return None,
    })
}

pub(super) fn derived_config(
    root: &str,
    io: &dyn ProjectIo,
) -> Result<Option<DerivedConfig>, String> {
    let config = ZolaConfig::read(root, io);
    let mut files = site_files(&format!("{root}/{CONTENT}"), &[], &["md"], io)?;
    files.sort();
    let taxonomies = config.taxonomies();
    let mut all = FieldUsage::default();
    let mut sections: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let (mut pages, mut section_pages) = (Vec::new(), Vec::new());
    for inside in &files {
        let path = joined(CONTENT, inside);
        if let Some(found) = io.front_matter(&format!("{root}/{path}")) {
            all.add(&found.values);
        }
        let folder = inside.split_once('/').map(|(folder, _)| folder);
        if name_of(inside).starts_with("_index.") {
            section_pages.push(path);
        } else if let Some(folder) = folder.filter(|_| !section_of(inside).is_empty()) {
            sections.entry(folder).or_default().push(path);
        } else {
            pages.push(path);
        }
    }

    let collection = |name: &str, label: String, paths: Vec<String>, offered: &[&str]| {
        let of_section = name == "_index";
        let bundles = paths.iter().filter(|path| {
            let is_index = name_of(path).starts_with("index.");
            is_index && folder_of(path) != CONTENT
        });
        let bundled = bundles.count() * 2 > paths.len();
        let mut entries = Entries::read(root, paths, io);
        let known = |name: &str| {
            let mut field = known_field(name, of_section, &all)?;
            if name == "taxonomies" {
                let names = taxonomies.iter();
                let children = names.filter_map(|child| {
                    let path = format!("taxonomies.{child}");
                    let field = known_field(&path, of_section, &all)?;
                    Some(Field {
                        name: child.clone(),
                        ..field
                    })
                });
                field.fields = Some(children.collect());
            }
            Some(field)
        };
        let mut offered = offered.to_vec();
        if !taxonomies.is_empty() && !of_section {
            offered.push("taxonomies");
        }
        Collection {
            name: name.to_string(),
            label: Some(label),
            path: CONTENT.into(),
            fields: entries.fields(&offered, &["description", "draft"], &[], &known),
            layout: (!of_section).then_some(EntryLayout::Mixed),
            filename_fallback: Some(match bundled {
                true => "{primary}/index.md".into(),
                false => entries.filename(false),
            }),
            ..Collection::default()
        }
    };
    let globs = |globs: &[&str]| Some(globs.iter().map(|glob| glob.to_string()).collect());
    let mut content = Vec::new();
    for (name, paths) in sections {
        content.push(Collection {
            path: joined(CONTENT, name),
            exclude: globs(&["**/_index.*"]),
            ..collection(name, capitalized(name), paths, &["title", "date"])
        });
    }
    // There's always a place for the first one.
    content.push(Collection {
        include: globs(&["*.*", "*/index.*"]),
        exclude: globs(&["_index.*"]),
        ..collection("_pages", "Pages".into(), pages, &["title"])
    });
    if !section_pages.is_empty() {
        content.push(Collection {
            include: globs(&["**/_index.*"]),
            ..collection("_index", "Section pages".into(), section_pages, &["title"])
        });
    }
    let files: Vec<_> = files.iter().map(|path| joined(CONTENT, path)).collect();
    link_references(root, &mut content, &files, &[], io);
    add_apart(&mut content, settings_file(root, config.file, io)?, "file");
    Ok(derived(content, Vec::new()).map(|mut derived| {
        derived.config.languages = config.languages();
        derived.config.usual_frontmatter = Some(FrontmatterFormat::Toml);
        derived
    }))
}

/// The path of a content file in all of the site's content.
pub(super) fn in_content(path: &str) -> Option<&str> {
    below(CONTENT, path)
}
