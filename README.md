> [!WARNING]
> **This is pre-alpha software.** Expect bugs and incomplete features. Use at your own risk.
>
> Unless you're using the Mac application, you'll have to ignore your platform's signing errors to use the app currently.

# Posto

A fast and simple desktop editor for static, markdown-based personal websites. Posto lives a level up from a traditional IDE or code editor, enabling non-programmers to easily update a site built for them or serving as a more pleasant way for developers to make frequent updates to their static sites.

![](/screenshot.png)

## Key features

- Rich text editor and site preview side-by-side
- "Done for you" local environment setup
  - Allows non-programmers to get a website running just as a developer would, removing limitations on what can be built while still allowing for CMS-style content updating
- Native [Astro](https://astro.build/) support, which allows for unique features like:
  - Rich text `.mdx` editing, enabling non-technical users to drop in custom components alongside traditional markdown in an easy-to-use interface
  - Markdown schemas based on content collections, intelligently rendering specific field inputs or option dropdowns based on the actual site schema (for both markdown frontmatter and custom component props)
  - Make an Astro collection of an image with metadata, and Posto will treat it as a media library. Write your alt text and other metadata once, bring it everywhere!
- Works with [Hugo](https://gohugo.io/), [Eleventy](https://www.11ty.dev/), [Jekyll](https://jekyllrb.com/), [Zola](https://www.getzola.org/) and plain HTML sites too, by their own folder conventions
- Easy site publish flow, making site updates simple for everyone
- SEO and social previews
- Light and dark themes, with a thousand more to install from [Obsidian](https://community.obsidian.md/themes)'s community
