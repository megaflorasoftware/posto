//! Which syntax in a body belongs to the site's tools rather than to Markdown.
//!
//! The file's content source says which it is for a file, as `{{ x }}` is a template
//! in Eleventy and only text in Astro and Hugo.

use crate::shortcodes::Shortcodes;
use std::sync::Arc;

const VERBATIM: &[&str] = &[
    "raw",
    "verbatim",
    "comment",
    "highlight",
    "code",
    "mermaid",
    "math",
    "katex",
    "css",
    "style",
    "js",
    "javascript",
];

/// The template delimiters a site uses. What's between them is kept as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TemplateSyntax {
    /// `{{ … }}`, and `{{{ … }}}` for the languages that have it.
    pub output: bool,
    /// `{% … %}`
    pub tags: bool,
    /// `{# … #}`
    pub comments: bool,
    /// Hugo's `{{< … >}}` and `{{% … %}}`.
    pub shortcodes: bool,
    /// Tags and shortcodes whose content isn't Markdown either, up to the one
    /// that closes them: `{% raw %}…{% endraw %}`.
    pub verbatim: &'static [&'static str],
}

impl TemplateSyntax {
    pub const NONE: TemplateSyntax = TemplateSyntax {
        output: false,
        tags: false,
        comments: false,
        shortcodes: false,
        verbatim: &[],
    };

    /// What Hugo, Eleventy and Jekyll have between them. None of it means
    /// anything in Markdown, so it's safe to keep in any Markdown file.
    pub const ANY: TemplateSyntax = TemplateSyntax {
        output: true,
        tags: true,
        comments: true,
        shortcodes: true,
        verbatim: VERBATIM,
    };

    /// Hugo's content files aren't templates themselves.
    pub const HUGO: TemplateSyntax = TemplateSyntax {
        shortcodes: true,
        verbatim: VERBATIM,
        ..Self::NONE
    };

    /// Jekyll's, and one of Eleventy's.
    pub const LIQUID: TemplateSyntax = TemplateSyntax {
        output: true,
        tags: true,
        verbatim: VERBATIM,
        ..Self::NONE
    };

    /// Liquid or Nunjucks, whichever the site has.
    pub const ELEVENTY: TemplateSyntax = TemplateSyntax {
        comments: true,
        ..Self::LIQUID
    };

    /// Zola's.
    pub const TERA: TemplateSyntax = Self::ELEVENTY;

    pub fn is_none(self) -> bool {
        self == Self::NONE
    }
}

/// The components that can be edited as blocks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum ComponentSyntax {
    #[default]
    None,
    /// `<Card title="…">`, with the imports, exports and `{expressions}` that
    /// come with it in MDX.
    Jsx,
    /// Tags among the templates that are the site's own components.
    Shortcodes(Arc<Shortcodes>),
}

/// Components, or anything else, in a syntax that Posto doesn't know, such as
/// Vue's in MDC. They're kept byte for byte and shown as their source. The
/// patterns are regular expressions that mean the same in JavaScript, as the
/// phones' editor has them too.
#[derive(Debug, PartialEq, Eq, Hash)]
pub struct UnknownSyntax {
    /// Match the line that a block starts with. A block goes on to the line
    /// that is the pattern's first group and nothing else, or to the end of the
    /// text without one: `^(::+)[a-z]` for `::card` up to `::`. Another in it
    /// that ends the same has a line for itself. A pattern without a group is for
    /// a line by itself.
    pub blocks: &'static [&'static str],
    /// Match one among text, from its start.
    pub inline: &'static [&'static str],
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BodySyntax {
    pub templates: TemplateSyntax,
    pub components: ComponentSyntax,
    pub unknown: Option<&'static UnknownSyntax>,
}

impl BodySyntax {
    pub const MARKDOWN: BodySyntax = BodySyntax {
        templates: TemplateSyntax::ANY,
        components: ComponentSyntax::None,
        unknown: None,
    };
    /// Braces are expressions here, so `{{ x }}` is an object and not a
    /// template.
    pub const MDX: BodySyntax = BodySyntax {
        templates: TemplateSyntax::NONE,
        components: ComponentSyntax::Jsx,
        unknown: None,
    };

    /// The syntax of a file in a project that says nothing about it.
    pub fn for_path(path: &str) -> BodySyntax {
        Self::for_markdown(path, TemplateSyntax::ANY, None)
    }

    /// The syntax of a file in a project whose Markdown has these templates and
    /// shortcodes. MDX is the same everywhere.
    pub fn for_markdown(
        path: &str,
        templates: TemplateSyntax,
        shortcodes: Option<&Arc<Shortcodes>>,
    ) -> BodySyntax {
        let mdx = path
            .rsplit_once('.')
            .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("mdx"));
        if mdx {
            return Self::MDX;
        }
        let shortcodes = shortcodes.filter(|shortcodes| !shortcodes.is_empty());
        BodySyntax {
            templates,
            components: shortcodes.map_or(ComponentSyntax::None, |shortcodes| {
                ComponentSyntax::Shortcodes(shortcodes.clone())
            }),
            unknown: None,
        }
    }

    pub fn is_mdx(&self) -> bool {
        self.components == ComponentSyntax::Jsx
    }

    pub fn has_components(&self) -> bool {
        self.components != ComponentSyntax::None
    }

    pub fn shortcodes(&self) -> Option<&Arc<Shortcodes>> {
        match &self.components {
            ComponentSyntax::Shortcodes(shortcodes) => Some(shortcodes),
            _ => None,
        }
    }
}

impl Default for BodySyntax {
    fn default() -> Self {
        Self::MARKDOWN
    }
}
