//! The frameworks that Posto knows. This list is the only one: what each is
//! recognized by and does is up to its adapter.

use crate::project::adapter::ProjectAdapter;
use crate::project::astro::ASTRO_ADAPTER;
use crate::project::eleventy::ELEVENTY_ADAPTER;
use crate::project::generic::GENERIC_ADAPTER;
use crate::project::hugo::HUGO_ADAPTER;
use crate::project::jekyll::JEKYLL_ADAPTER;
use crate::project::zola::ZOLA_ADAPTER;
use serde::{Deserialize, Serialize};

macro_rules! project_types {
    ($($kind:ident $name:literal => $adapter:ident,)*) => {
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
                    $(Self::$kind => stringify!($kind),)*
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
    Astro "astro" => ASTRO_ADAPTER,
    Eleventy "eleventy" => ELEVENTY_ADAPTER,
    Hugo "hugo" => HUGO_ADAPTER,
    Jekyll "jekyll" => JEKYLL_ADAPTER,
    Zola "zola" => ZOLA_ADAPTER,
    Generic "generic" => GENERIC_ADAPTER,
}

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
