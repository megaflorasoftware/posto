//! Frameworks for apps. A site's own code decides which pages there are and
//! what they show, so these have no content and claim no routes for any. That's
//! up to `.posto/` and to content libraries. What's left differs little, so
//! each is a row here.

use crate::project::adapter::{IgnoreRule, InvalidationRule, InvalidationScope, ProjectAdapter};
use crate::project::detect::{Marker, ProjectType};
use crate::project::dev_server::FrameworkServer;
use crate::project::generic::html_routes;
use crate::project::js_config::JsConfig;
use crate::project::layout::{SiteLayout, StaticFolder};
use crate::project::routes::{FileRoute, SiteFiles};
use crate::project::settings::{base_path, folder_or};
use crate::types::{ProjectIo, SiteConfig};

pub struct AppFramework {
    kind: ProjectType,
    precedence: u8,
    markers: &'static [Marker],
    /// The files that can have the settings below, of which the first counts.
    configs: &'static [&'static str],
    /// Served at the top.
    static_folder: &'static str,
    /// The setting with another folder for it.
    static_setting: &'static [&'static str],
    /// The setting with the path that the site is under.
    base_setting: &'static [&'static str],
    /// The site's HTML files are pages as they are.
    html_pages: bool,
    /// What its builds write.
    output: &'static [&'static str],
    /// What else it writes, for itself.
    state: &'static [&'static str],
    /// For a site without a script of its own.
    command: &'static str,
}

const VITE_CONFIGS: [&str; 6] = [
    "vite.config.ts",
    "vite.config.js",
    "vite.config.mts",
    "vite.config.mjs",
    "vite.config.cts",
    "vite.config.cjs",
];

/// What the rows have in common.
const ROW: AppFramework = AppFramework {
    kind: ProjectType::Vite,
    precedence: 1,
    markers: &[],
    configs: &VITE_CONFIGS,
    static_folder: "public",
    static_setting: &["publicDir"],
    base_setting: &["base"],
    html_pages: false,
    output: &["dist"],
    state: &[],
    command: "npx vite dev --port {port}",
};

pub static NEXT: AppFramework = AppFramework {
    kind: ProjectType::Next,
    markers: &[
        Marker::Config("next.config.js"),
        Marker::Config("next.config.mjs"),
        Marker::Config("next.config.ts"),
        Marker::AppPackage("next", &["next"]),
        Marker::Leftover(".next"),
    ],
    configs: &["next.config.js", "next.config.mjs", "next.config.ts"],
    static_setting: &[],
    base_setting: &["basePath"],
    // `out` is what a static export writes.
    output: &[".next", "out"],
    command: "npx next dev --port {port}",
    ..ROW
};

pub static NUXT: AppFramework = AppFramework {
    kind: ProjectType::Nuxt,
    markers: &[
        Marker::Config("nuxt.config.ts"),
        Marker::Config("nuxt.config.js"),
        Marker::Config("nuxt.config.mjs"),
        Marker::AppPackage("nuxt", &["nuxt", "nuxi"]),
        Marker::Leftover(".nuxt"),
    ],
    configs: &["nuxt.config.ts", "nuxt.config.js", "nuxt.config.mjs"],
    static_setting: &["dir", "public"],
    base_setting: &["app", "baseURL"],
    output: &[".output", ".nuxt", "dist"],
    state: &[".data", ".nitro"],
    command: "npx nuxt dev --port {port}",
    ..ROW
};

/// Others that use Svelte have a `svelte.config.js` too. From version 3 the
/// settings are given to a plugin in Vite's config, which isn't read.
pub static SVELTEKIT: AppFramework = AppFramework {
    kind: ProjectType::SvelteKit,
    markers: &[
        Marker::AppPackage("@sveltejs/kit", &["vite", "svelte-kit"]),
        Marker::Leftover(".svelte-kit"),
    ],
    configs: &["svelte.config.js", "svelte.config.ts"],
    static_folder: "static",
    static_setting: &["kit", "files", "assets"],
    base_setting: &["kit", "paths", "base"],
    output: &[".svelte-kit", "build"],
    ..ROW
};

pub static TANSTACK_START: AppFramework = AppFramework {
    kind: ProjectType::TanStackStart,
    markers: &[
        Marker::AppPackage("@tanstack/react-start", &["vite", "vinxi"]),
        Marker::AppPackage("@tanstack/solid-start", &["vite", "vinxi"]),
        Marker::Leftover(".tanstack"),
    ],
    // `.output` is where Nitro writes, for most hosts.
    output: &[".output", "dist"],
    state: &[".tanstack", ".nitro"],
    ..ROW
};

/// Only as a framework. `react-router` itself is a library that any app can
/// have.
pub static REACT_ROUTER: AppFramework = AppFramework {
    kind: ProjectType::ReactRouter,
    markers: &[
        Marker::Config("react-router.config.ts"),
        Marker::Config("react-router.config.js"),
        Marker::AppPackage("@react-router/dev", &["react-router"]),
        Marker::Leftover(".react-router"),
    ],
    output: &["build"],
    state: &[".react-router"],
    command: "npx react-router dev --port {port}",
    ..ROW
};

pub static SOLID_START: AppFramework = AppFramework {
    kind: ProjectType::SolidStart,
    markers: &[Marker::AppPackage("@solidjs/start", &["vite", "vinxi"])],
    output: &[".output", "dist"],
    // The first is version 1's.
    state: &[".vinxi", ".nitro"],
    ..ROW
};

/// Most of the others are built on Vite, and so is Astro.
pub static VITE: AppFramework = AppFramework {
    precedence: 0,
    markers: &[
        Marker::Config("vite.config.ts"),
        Marker::Config("vite.config.js"),
        Marker::Config("vite.config.mts"),
        Marker::Config("vite.config.mjs"),
        Marker::Config("vite.config.cts"),
        Marker::Config("vite.config.cjs"),
        Marker::AppPackage("vite", &["vite"]),
    ],
    html_pages: true,
    ..ROW
};

impl AppFramework {
    /// The path that the site is under. `./` in Vite's config is for one that
    /// can be anywhere.
    fn base(&self, config: &JsConfig) -> String {
        let base = config.text(self.base_setting);
        base_path(base.filter(|base| !base.starts_with('.')))
    }

    fn config(&self, root: &str, io: &dyn ProjectIo) -> JsConfig {
        JsConfig::read(root, self.configs, io)
    }
}

impl ProjectAdapter for AppFramework {
    fn kind(&self) -> ProjectType {
        self.kind
    }

    fn precedence(&self) -> u8 {
        self.precedence
    }

    fn markers(&self) -> Vec<Marker> {
        self.markers.to_vec()
    }

    fn layout(&self, root: &str, io: &dyn ProjectIo) -> SiteLayout {
        let config = self.config(root, io);
        let folder = folder_or(config.text(self.static_setting), self.static_folder);
        SiteLayout {
            // None of them adds it to an address in a text.
            base: self.base(&config),
            ..SiteLayout::of(vec![StaticFolder::at_top(&folder)])
        }
        .outside(&self.output_paths(root, io))
    }

    fn invalidations(&self, _config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let rule = |refresh, paths: &[&str]| {
            InvalidationRule::new(refresh, self.configs.iter().chain(paths).copied())
        };
        vec![
            rule(InvalidationScope::SiteUrl, &["package.json", "**CNAME"]),
            // It has the layout.
            rule(InvalidationScope::DerivedConfig, &[]),
        ]
    }

    fn file_routes(&self, site: &SiteFiles) -> Vec<FileRoute> {
        match self.html_pages {
            // Those in the static folder are served without its name.
            true => html_routes(site)
                .into_iter()
                .map(|route| FileRoute {
                    certain: false,
                    ..route
                })
                .collect(),
            false => Vec::new(),
        }
    }

    fn dev_server(&self, root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
        Ok(FrameworkServer {
            command: Some(self.command.into()),
            base_path: self.base(&self.config(root, io)),
            ..FrameworkServer::default()
        })
    }

    fn output_paths(&self, _root: &str, _io: &dyn ProjectIo) -> Vec<String> {
        self.output.iter().map(|path| path.to_string()).collect()
    }

    fn watch_ignores(&self) -> Vec<IgnoreRule> {
        let ignored = self.state.iter().map(|path| IgnoreRule {
            path: path.to_string(),
            except: Vec::new(),
        });
        ignored.collect()
    }
}
