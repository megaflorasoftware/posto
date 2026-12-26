//! Edits, new entries and renames on copies of real sites, which Hugo then
//! has to build and list as expected. Runs on the sites `POSTO_HUGO_SITES`
//! names, copying them, with the Hugo at `POSTO_HUGO`:
//!
//! ```sh
//! POSTO_HUGO=/tmp/hugo POSTO_HUGO_SITES=/tmp/a:/tmp/b \
//!     cargo test -p posto-engine --test real_hugo -- --ignored --nocapture
//! ```

use posto_backend::NativeIo;
use posto_core::project::detect::ProjectType;
use posto_core::project::routes::SiteFiles;
use posto_core::project::Project;
use posto_core::schema::matching::{match_entry, new_entry_folder, takes_entries};
use posto_core::{FileEntry, FileGroup, SiteConfig};
use posto_engine::entry_files::{deletion, rename_entry, translation_renames};
use posto_engine::file_actions::{
    create_new_file, rename_open_filename, CreatedFile, FilenameRename,
};
use posto_engine::file_groups::load_physical_groups;
use posto_engine::form::Form;
use posto_engine::schemas::Schemas;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

struct Site {
    root: String,
    hugo: String,
}

impl Site {
    fn config(&self) -> SiteConfig {
        let schemas = Schemas::load(&self.root, &ProjectType::Hugo.into(), &NativeIo, None);
        assert_eq!(schemas.error, None);
        (*schemas.config).clone()
    }

    fn hugo(&self, arguments: &[&str]) -> String {
        let output = Command::new(&self.hugo)
            .args(arguments)
            .current_dir(&self.root)
            .env("HUGO_NOBUILDLOCK", "true")
            .env("HUGO_CACHEDIR", format!("{}.cache", self.root))
            .output()
            .expect("hugo runs");
        let printed = String::from_utf8_lossy(&output.stdout).into_owned();
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "hugo {arguments:?}: {printed}{errors}"
        );
        printed
    }

    /// Each page's file with its title and draft state.
    fn pages(&self) -> BTreeMap<String, String> {
        let list = Project::from(ProjectType::Hugo)
            .page_list(&self.root, &NativeIo)
            .expect("a list");
        let arguments: Vec<_> = list.command.split_whitespace().skip(1).collect();
        let printed = self.hugo(&arguments);
        let server = Project::from(ProjectType::Hugo).dev_server(&self.root, &NativeIo);
        let base = server.expect("a server").base_path;
        let routes = list
            .routes(&self.root, &base, &[], &printed)
            .expect("pages");
        let short = |file: &str| file[self.root.len() + 1..].to_string();
        routes
            .into_iter()
            .map(|route| (short(&route.file), route.route))
            .collect()
    }

    /// Builds the site, if it can be here, into a folder beside it.
    fn build(&self) -> Result<String, String> {
        let output = format!("{}.out", self.root);
        let built = Command::new(&self.hugo)
            .args([
                "--buildDrafts",
                "--buildFuture",
                "--quiet",
                "--cleanDestinationDir",
            ])
            .args(["--destination", &output])
            .current_dir(&self.root)
            .env("HUGO_NOBUILDLOCK", "true")
            .env("HUGO_CACHEDIR", format!("{}.cache", self.root))
            .output()
            .expect("hugo runs");
        match built.status.success() {
            true => Ok(output),
            false => Err(format!(
                "{} {}{}",
                built.status,
                String::from_utf8_lossy(&built.stdout),
                String::from_utf8_lossy(&built.stderr)
            )),
        }
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(format!("{}/{path}", self.root)).expect("a file")
    }
}

fn files(groups: &[FileGroup]) -> impl Iterator<Item = &FileEntry> {
    groups
        .iter()
        .filter(|group| group.kind.is_none())
        .flat_map(|group| &group.files)
}

fn check(site: &Site) {
    let before = site.pages();
    let builds = site.build().is_ok();
    let config = site.config();
    let groups = load_physical_groups(&site.root, &config).expect("listed");
    let owned: Vec<_> = files(&groups)
        .filter_map(|file| Some((file, match_entry(&config, &site.root, &file.path)?)))
        .collect();
    // Every page Hugo has is in a collection.
    let missing: Vec<_> = before
        .keys()
        .filter(|path| {
            let path = format!("{}/{path}", site.root);
            match_entry(&config, &site.root, &path).is_none()
        })
        .collect();
    assert_eq!(missing, Vec::<&String>::new(), "pages in no collection");

    // Where the rules say a page is, Hugo has it.
    let routes = Project::from(ProjectType::Hugo).file_routes(&SiteFiles {
        root: &site.root,
        config: &config,
        groups: &groups,
        io: &NativeIo,
    });
    let told: Vec<_> = routes
        .iter()
        .filter_map(|page| {
            let path = &page.file[site.root.len() + 1..];
            Some((path, page.route.as_str(), before.get(path)?.as_str()))
        })
        .collect();
    let wrong = told.iter().filter(|(_, own, hugo)| own != hugo);
    assert_eq!(wrong.collect::<Vec<_>>(), Vec::<&(&str, &str, &str)>::new());
    println!("routes: {} of {} known", told.len(), before.len());

    // An edit changes one line, and nothing else, in every kind of page.
    let mut edited = Vec::new();
    for (file, entry) in owned.iter().step_by((owned.len() / 150).max(1)) {
        let text = std::fs::read_to_string(&file.path).expect("text");
        let mut form = Form::frontmatter(&file.path, &text, Some((*entry).clone()));
        if form.notice().is_some() {
            continue;
        }
        assert!(form.is_valid(), "{}: {:?}", file.path, form.errors());
        if form.value(&["title".into()]).is_none() {
            continue;
        }
        let Some(change) = form.set_text(&["title".into()], "Changed \"by\" Posto: yes") else {
            continue;
        };
        let changed = |text: &str| -> Vec<String> { text.lines().map(str::to_string).collect() };
        let (old, new) = (changed(&text), changed(&change.content));
        let different = old.iter().zip(&new).filter(|(old, new)| old != new).count();
        let expected = usize::from(!text.contains("Changed \"by\" Posto"));
        assert!(
            old.len() != new.len() || different <= expected,
            "{}: {different} lines",
            file.path
        );
        std::fs::write(&file.path, change.content).expect("written");
        edited.push(file.path[site.root.len() + 1..].to_string());
    }

    // A new entry in every section, by its own rules.
    let mut created = Vec::new();
    for entry in config.content.iter().filter(|entry| takes_entries(entry)) {
        if entry.data_file.is_some() {
            continue;
        }
        let folder = new_entry_folder(entry).expect("a folder");
        let group = FileGroup {
            path: format!("{}/{folder}", site.root),
            ..FileGroup::default()
        };
        let made = create_new_file(&site.root, &group, &config, &ProjectType::Hugo.into())
            .expect("created");
        let Some(CreatedFile::File { path, notices, .. }) = made else {
            panic!("no file for {}", entry.name);
        };
        assert_eq!(notices, [""; 0]);
        let owner = match_entry(&config, &site.root, &path).map(|owner| &owner.name);
        assert_eq!(owner, Some(&entry.name), "{path}");
        created.push(path[site.root.len() + 1..].to_string());
    }
    // Hugo lists no pages of a section that it's told not to render.
    let listed: Vec<_> = created
        .iter()
        .filter(|path| {
            let entry = match_entry(&config, &site.root, &format!("{}/{path}", site.root));
            let pages = owned.iter().filter(|(_, owner)| Some(*owner) == entry);
            let mut pages = pages.map(|(file, _)| &file.path[site.root.len() + 1..]);
            let mut all = pages.clone();
            all.next().is_none() || pages.any(|page| before.contains_key(page))
        })
        .collect();

    // The pages themselves have what the files say now. This comes before the
    // renames, as pages can refer to others by name.
    if builds {
        let output = site.build().expect("still builds");
        let pages = site.pages();
        let shows = |path: &str, text: &str| {
            let route = posto_core::project::routes::readable_route(&pages[path]);
            let page = format!("{output}{}/index.html", route.trim_end_matches('/'));
            std::fs::read_to_string(page).is_ok_and(|page| page.contains(text))
        };
        for path in &listed {
            assert!(shows(path, "ntitled"), "{path} isn't in its page");
        }
        let still = edited.iter().filter(|path| pages.contains_key(*path));
        let shown = still.clone().filter(|path| shows(path, "Posto: yes"));
        println!(
            "built: {} of {} edited titles shown",
            shown.count(),
            still.count()
        );
    }

    // Renames, of folders and with translations.
    let mut renamed = Vec::new();
    for (index, (file, entry)) in owned.iter().step_by((owned.len() / 20).max(1)).enumerate() {
        if file.name.starts_with("_index.") || entry.data_file.is_some() {
            continue;
        }
        let open = file.path.as_str();
        let current = posto_engine::new_file::EntryName::of(&site.root, open, Some(entry));
        let wanted = match current.is_folder() {
            true => format!("posto-renamed-{index}"),
            false => match current.name.split_once('.') {
                Some((_, rest)) => format!("posto-renamed-{index}.{rest}"),
                None => continue,
            },
        };
        if !Path::new(open).exists() {
            continue;
        }
        let rename = rename_open_filename(
            &site.root,
            Some(open),
            &wanted,
            &config,
            &groups,
            &ProjectType::Hugo.into(),
        );
        let FilenameRename::Rename { from, to } = rename else {
            panic!("{open}: {rename:?}");
        };
        let more = translation_renames(
            &site.root,
            &config,
            &ProjectType::Hugo.into(),
            &from,
            &to,
            &groups,
        );
        rename_entry(&from, &to).expect("renamed");
        for (from, to) in &more {
            if Path::new(from).exists() {
                rename_entry(from, to).expect("renamed");
            }
        }
        renamed.push((
            from[site.root.len() + 1..].to_string(),
            to[site.root.len() + 1..].to_string(),
            more.len(),
        ));
    }

    let after = site.pages();
    for path in &listed {
        assert!(after.contains_key(*path), "Hugo doesn't have {path}");
        let content = site.read(path);
        assert!(content.contains("ntitled"), "{path}: {content}");
    }
    let translated: usize = renamed.iter().map(|(_, _, more)| more).sum();
    for (from, to, _) in &renamed {
        if before.contains_key(from) {
            assert!(after.contains_key(to), "Hugo doesn't have {to}");
        }
        assert!(!after.contains_key(from), "Hugo still has {from}");
    }
    // Folders took their resources along, so every page is still there.
    assert_eq!(after.len(), before.len() + listed.len(), "pages");

    // Deleting a new entry leaves nothing of it.
    for path in &created {
        let file = FileEntry {
            path: format!("{}/{path}", site.root),
            ..FileEntry::default()
        };
        let deletion = deletion(&site.root, &config, &file);
        assert_eq!(deletion.question().is_some(), !deletion.others.is_empty());
        match &deletion.file.folder {
            Some(folder) => posto_backend::fs::delete_entry_folder(folder, &file.path),
            None => posto_backend::fs::delete_file(file.path.clone()),
        }
        .expect("deleted");
    }
    assert_eq!(site.pages().len(), before.len());
    println!(
        "{}: {} pages, {} edited, {} created, {} renamed with {translated} translations",
        site.root,
        before.len(),
        edited.len(),
        created.len(),
        renamed.len()
    );
}

#[test]
#[ignore = "needs POSTO_HUGO and POSTO_HUGO_SITES"]
fn real_sites_build_after_edits() {
    let (Ok(hugo), Ok(sites)) = (
        std::env::var("POSTO_HUGO"),
        std::env::var("POSTO_HUGO_SITES"),
    ) else {
        return;
    };
    let mut dir = tempfile::tempdir().expect("temp dir");
    // To look into a failure.
    dir.disable_cleanup(std::env::var_os("POSTO_KEEP").is_some());
    for source in sites.split(':').filter(|source| !source.is_empty()) {
        let name = source.trim_end_matches('/').replace('/', "-");
        let root = dir.path().canonicalize().expect("a path").join(name);
        let copied = Command::new("cp")
            .args(["-R", source])
            .arg(&root)
            .status()
            .expect("cp runs");
        assert!(copied.success());
        check(&Site {
            root: root.to_string_lossy().into_owned(),
            hugo: hugo.clone(),
        });
    }
}
