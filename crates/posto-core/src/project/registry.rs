//! The frameworks and content libraries that Posto knows. These lists are the
//! only ones: what each is recognized by and does is up to itself.

use crate::project::adapter::ProjectAdapter;
use crate::project::app_frameworks::{
    NEXT, NUXT, REACT_ROUTER, SOLID_START, SVELTEKIT, TANSTACK_START, VITE,
};
use crate::project::astro::ASTRO_ADAPTER;
use crate::project::content_collections::CONTENT_COLLECTIONS;
use crate::project::content_source::ContentSource;
use crate::project::eleventy::ELEVENTY_ADAPTER;
use crate::project::fumadocs::FUMADOCS;
use crate::project::generic::GENERIC_ADAPTER;
use crate::project::hugo::HUGO_ADAPTER;
use crate::project::jekyll::JEKYLL_ADAPTER;
use crate::project::nuxt_content::NUXT_CONTENT;
use crate::project::velite::VELITE;
use crate::project::zola::ZOLA_ADAPTER;
use serde::{Deserialize, Serialize};

macro_rules! project_types {
    ($($kind:ident $name:literal $label:literal => $adapter:ident,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum ProjectType {
            $(#[serde(rename = $name)] $kind,)*
        }

        pub const PROJECT_TYPES: &[ProjectType] = &[$(ProjectType::$kind,)*];

        impl ProjectType {
            /// What `.posto/index.json` calls it.
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$kind => $name,)*
                }
            }

            fn label(self) -> &'static str {
                match self {
                    $(Self::$kind => $label,)*
                }
            }
        }

        pub fn project_adapter(kind: ProjectType) -> &'static dyn ProjectAdapter {
            match kind {
                $(ProjectType::$kind => &$adapter,)*
            }
        }
    };
}

// Of two that a folder says as much for, the first counts.
project_types! {
    Astro "astro" "Astro" => ASTRO_ADAPTER,
    Eleventy "eleventy" "Eleventy" => ELEVENTY_ADAPTER,
    Hugo "hugo" "Hugo" => HUGO_ADAPTER,
    Jekyll "jekyll" "Jekyll" => JEKYLL_ADAPTER,
    Zola "zola" "Zola" => ZOLA_ADAPTER,
    Next "next" "Next.js" => NEXT,
    Nuxt "nuxt" "Nuxt" => NUXT,
    SvelteKit "sveltekit" "SvelteKit" => SVELTEKIT,
    TanStackStart "tanstack-start" "TanStack Start" => TANSTACK_START,
    ReactRouter "react-router" "React Router" => REACT_ROUTER,
    SolidStart "solid-start" "SolidStart" => SOLID_START,
    Vite "vite" "Vite" => VITE,
    Generic "generic" "Generic" => GENERIC_ADAPTER,
}

/// Sources that any framework's site can have besides the framework's own. The
/// first of two with a collection of the same name keeps the name.
pub const CONTENT_LIBRARIES: &[&dyn ContentSource] =
    &[&NUXT_CONTENT, &CONTENT_COLLECTIONS, &VELITE, &FUMADOCS];

impl ProjectType {
    /// The framework's name, if it is one.
    pub fn framework(self) -> Option<&'static str> {
        (self != Self::Generic).then(|| self.label())
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut known = PROJECT_TYPES.iter().copied();
        known.find(|kind| kind.as_str() == text)
    }
}
