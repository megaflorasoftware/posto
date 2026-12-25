//! Which syntax in a body belongs to the site's tools rather than to Markdown.
//!
//! It's chosen from the file for now. A project adapter knows more: `{{ x }}`
//! is a template in Hugo and only text in Astro.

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
        verbatim: &[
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
        ],
    };

    pub fn is_none(self) -> bool {
        self == Self::NONE
    }
}

/// The components that can be edited as blocks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ComponentSyntax {
    #[default]
    None,
    /// `<Card title="…">`, with the imports, exports and `{expressions}` that
    /// come with it in MDX.
    Jsx,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BodySyntax {
    pub templates: TemplateSyntax,
    pub components: ComponentSyntax,
}

impl BodySyntax {
    pub const MARKDOWN: BodySyntax = BodySyntax {
        templates: TemplateSyntax::ANY,
        components: ComponentSyntax::None,
    };
    /// Braces are expressions here, so `{{ x }}` is an object and not a
    /// template.
    pub const MDX: BodySyntax = BodySyntax {
        templates: TemplateSyntax::NONE,
        components: ComponentSyntax::Jsx,
    };

    /// The syntax of a file in a project that says nothing about it.
    pub fn for_path(path: &str) -> BodySyntax {
        let mdx = path
            .rsplit_once('.')
            .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("mdx"));
        if mdx {
            Self::MDX
        } else {
            Self::MARKDOWN
        }
    }

    pub fn is_mdx(self) -> bool {
        self.components == ComponentSyntax::Jsx
    }
}

impl Default for BodySyntax {
    fn default() -> Self {
        Self::MARKDOWN
    }
}
