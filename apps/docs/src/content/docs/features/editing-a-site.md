---
title: Editing a site
description: Navigate the desktop workspace, edit structured content, use rich-text tools, and open the raw source when needed.
---

Posto edits files in the site's repository and saves changes automatically. For Markdown and MDX files, frontmatter fields and body content appear in one continuous editor. The controls come from what the site's framework says about its content, such as [Astro's content collections](/frameworks/astro/getting-started/), and from [descriptions in its `.posto` folder](/frameworks/describing-collections/). For files in no collection, Posto infers them from the frontmatter already there.

## The desktop workspace

The desktop app has three resizable panes:

- **Files and media** — switch between the site's editable files and its media libraries. The sidebar can be hidden with **View → Toggle Sidebar** or `Cmd/Ctrl + \`.
- **Editor** — edit the selected file's structured fields and body. Changes save automatically as you type.
- **Preview** — use the running site or inspect its search and social metadata. See [Previewing a site](/features/previewing-a-site/).

The mobile app fills the screen with one view at a time. Switch between the file list, editor, media, and repository controls from the app's navigation.

On desktop, **File → Open File** (`Cmd/Ctrl + O`) opens a searchable list of the files currently shown in the sidebar. **File → Open Recent** (`Cmd/Ctrl + Shift + O`) switches repositories.

To work on two sites at once, or two files of one site, open another window with **File → New Window** (`Cmd/Ctrl + Shift + N`). Each window has its own site, file, and preview.

## The content editor

For a Markdown or MDX file, the visual editor places frontmatter controls above the body:

- **Frontmatter fields** use the site's schema to choose the right control: text or number input, toggle, date picker, dropdown, image picker, nested field group, or repeatable list.
- **Body content** uses a rich-text editor with headings, emphasis, lists, links, blockquotes, code, horizontal rules, images, and supported embedded media.

Posto chooses the starting view from the file type. Files without a visual editor open as raw text. If the frontmatter has a syntax error or is in a format Posto can't read, Posto also opens the raw source and says why. It does the same for the few files whose [formatting it might not keep](#template-syntax-and-formatting).

On desktop, **Edit → Find** (`Cmd/Ctrl + F`) searches the body. Press Return for the next match and Shift + Return for the previous one.

## Working with rich content

Use the body toolbar to insert images and, in MDX files, components discovered from the site. In Hugo and Eleventy sites it inserts [shortcodes](#shortcodes). Images, components, and supported HTML blocks can be dragged to a new position. Components can also be reordered within a component slot or moved into a compatible nested slot.

Media can be dragged from the sidebar into the body. Dropping several items inserts them in order. You can also drop image files from your computer at a specific position; Posto imports them into the site before inserting them. See [Managing site media](/features/managing-site-media/) for the available libraries and file actions.

## Template syntax and formatting

Unless your site [formats files](#formatting-on-save), Posto only changes what you edit. The rest of a file keeps its own formatting, such as `*` bullets, blank lines, reference links, and line endings.

Syntax that belongs to other tools is kept as it is:

- **Template tags** appear in the text as chips, or as a box when they're on a line of their own. You can select, move, copy, and delete them, and type or paste new ones. Click a chip to edit its source. Which tags there are depends on the site:

  | Site     | Template tags in Markdown files         |
  | -------- | --------------------------------------- |
  | Astro    | None, so `{{ … }}` is text              |
  | Hugo     | Shortcodes: `{{< … >}}` and `{{% … %}}` |
  | Jekyll   | `{{ … }}` and `{% … %}`                 |
  | Eleventy | `{{ … }}`, `{% … %}`, and `{# … #}`     |
  | Zola     | `{{ … }}`, `{% … %}`, and `{# … #}`     |
  | Others   | All of these                            |

- The contents of tags such as `{% raw %}` and `{% highlight %}` stay with the tag.
- **Other syntax**, including `[[wiki links]]`, `> [!NOTE]`, `:::note`, `[TOC]`, and `$math$`, is shown as text and saved without added backslashes.

In `.mdx` files, braces are [MDX expressions](/frameworks/astro/components-and-mdx/) instead of templates.

If a file has formatting that the visual editor might change around an edit, it opens as text, with a notice that says where. Choose **Edit visually anyway** to use the visual editor.

### Shortcodes

A Hugo or Eleventy site's shortcodes are cards in the visual editor, with a field for each parameter. The component palette lists them, and inserting one doesn't add an import. What's between the tags of a paired shortcode can be edited in the card.

- **Hugo:** Posto lists the shortcodes in `layouts/_shortcodes`, `layouts/shortcodes`, and the site's themes, and the ones that come with Hugo. The fields are the parameters their templates read, such as `.Get "src"` and `.Get 0`.
- **Eleventy:** Posto lists the shortcodes that the Eleventy config, or a plugin in the site's own files, adds with methods such as `addShortcode` and `addPairedShortcode`. The fields are the parameters of their functions. Shortcodes from packages aren't listed.

A shortcode that Posto doesn't find, or whose parameters it can't read, stays a template tag, as do tags such as `{% if %}` and `{% for %}`. On mobile, all shortcodes are kept as they're written.

## Files that change elsewhere

On desktop, if a pull, a branch switch, or another app changes the open file, Posto keeps those changes along with yours. Only when both changed the same lines does it ask. **Keep my version** uses your version of those lines, and keeps everything else that changed on disk. **Use version on disk** drops all your unsaved edits to the file. In a data file, this goes by the values of each entry rather than by lines, and an entry that was removed elsewhere stays removed.

Posto doesn't save over a file it can't read, such as one that another app saved in an encoding other than UTF-8, or one that is read-only. It says so, and your edits stay in the editor until you've fixed the file. Posto also asks before it leaves edits behind that it couldn't save, when you open another site, close the window, or quit. The details of a library image are saved with the same care: only the values you edit are written, and Posto asks if someone else changed the same one. If a file is a symbolic link, Posto saves to the file that it points to.

An entry of a data file stays open when the file changes around it. If it's removed, or changed so that Posto can't tell which one it was, the form says so and keeps its values for you to copy or add again. See [data files](/frameworks/describing-collections/#data-files).

## Typed frontmatter

The site's schema supplies both the controls and their validation. For example, a post with a title, publish date, optional cover image, and draft flag gets a text input, date picker, image picker, and toggle. Required fields, length limits, and allowed values are checked as you edit.

A value that doesn't fit its field, such as text where the schema has a list of objects, is shown as it is in the file, with what it should be. The form never writes over it: change it in the raw file, which **Show raw file** opens. One value where a list belongs, as in `tags: news`, is shown as a list with that one item. It becomes a list in the file once you change it.

Posto only writes the fields you change. An optional field you leave alone, or a list item you haven't filled in yet, stays out of the file, and so does a default that the site applies when it builds. Clearing an optional field removes it from the file. Clearing a required text field leaves it empty, with a note in case that wasn't intended.

### When a value can't be saved

If a value doesn't fit the schema, such as a price below the minimum, Posto says **Not saved** and why under the field. The file keeps the value it had. Everything else you edit, including the body, is saved as usual, and a warning in the toolbar lists the fields that aren't.

If you open another file meanwhile, Posto keeps what you typed until you come back to it. Closing the window or quitting would lose it, so Posto names the fields and asks first.

A problem that was already in the file is shown under its field too, but doesn't stop you from editing the rest.

For Astro sites, these controls come from [content collections](https://docs.astro.build/en/guides/content-collections/). Posto reads the existing definitions; no duplicate schema is required. Other sites can [describe their collections](/frameworks/describing-collections/) for Posto.

### Frontmatter formats

Posto reads and writes YAML between `---` lines, TOML between `+++` lines, and JSON, either as a bare object at the top of the file or between `---json` and `---`. A file keeps the format it has. Editing one field leaves the others as they are, with their comments, order, and formatting, and dates stay dates.

A new file starts with a title of "Untitled", today for the dates it needs, and empty values for other required fields that can be empty. Fields that need a value from you, such as a number, are marked as required. It gets the format most files in its collection use, or YAML when there are none to go by.

Other formats, such as Eleventy's `---js`, and frontmatter that is never closed can only be edited as raw source. Posto leaves them exactly as they are.

The mobile app edits only YAML between `---` lines. It shows the fields of the other formats, and you can edit the body below them.

## Renaming a page

A page's file name is mostly part of its address, so links to it have to change when you rename it. Posto changes them in all of the site's files, templates and data included:

- Links by the path of the file, such as `[text](./first.md)`.
- Links by the framework's own name for a page: `ref` and `relref` in Hugo, `post_url` and `link` in Jekyll, and `@/` paths in Zola.
- Links by the page's address, such as `/blog/first/`, when Posto knows both the old and the new one.

References to an entry follow it too: the values of `reference()` fields in an Astro site, and of reference fields that you [describe](/frameworks/describing-collections/) for any other. Posto changes them in frontmatter, data files, and component props, and in an Astro site's `getEntry()` calls that name the entry. It goes by the field's collection, so the same word elsewhere stays. Fields that Posto only guesses to be references, such as `author` in a Jekyll site, hold names and stay as they are.

If a link seems to be to the page but Posto can't be sure, it leaves the link alone. It lists the files with such links before it renames the page, so that you can cancel. When a filename template renames the page as you type its title, and on phones, it tells you afterwards instead.

Redirects keep leading away from the old address: `source` in `vercel.json`, `from` in `netlify.toml`, the keys of `redirects` in an Astro config, and `aliases` or `redirect_from` in a page's frontmatter stay as they are. Where a redirect leads to does follow. If Posto can't tell which of the two an address is, it leaves it alone and names the file. In the `_redirects` file of Netlify and Cloudflare Pages, the second address of a line follows, also when it's that of an image or another file you rename or move. Posto names the file instead if the line would then lead to itself, or has a full address such as `https://example.org/first/`. A `_headers` file is never changed, only named if it has the page's address. Lines with `*` or `:splat` that only happen to cover the page aren't mentioned.

A name is taken when another entry has it, also when the files have different names. In an Astro site, `ada.md`, `ada.mdx`, `ada/index.md`, and a page with `slug: ada` would all be the entry `ada`, so references couldn't tell them apart. Posto doesn't give an entry such a name, whether you type it or a filename template makes it, and calls a new entry `ada-2.md` instead. If a site already has two like that and you rename one, Posto leaves the references alone and names the files with them.

An address on another site isn't changed, nor are links that others have to yours.

## Deleting an entry

If others link or refer to the entry, Posto says in which files before it deletes the entry. It doesn't change those files, and some frameworks don't build a site with a reference to something that's gone.

Deleting an entry that is a folder deletes everything in it. Posto counts the other files first, including hidden ones and folders such as `build`, and asks.

## Typed components

In `.mdx` files, the component palette lists supported site components. Selecting one inserts its tag and matching `import` statement. Posto renders recognized component props as form fields, so content editors do not need to edit JSX.

See [Components and MDX](/frameworks/astro/components-and-mdx/) for component discovery, supported prop types, and drag behavior.

## Fullscreen editing

Select the expand control in the editor header, or use **View → Toggle Fullscreen Editor** (`Cmd/Ctrl + Shift + F`), to focus on the editor. In fullscreen mode, the sidebar control (`Cmd/Ctrl + \`) opens the file and media sidebars around the editor.

## Formatting on save

If your site has a formatter, the desktop app runs it on every file that it saves. It works with Prettier, Oxfmt, Vite+, Biome, dprint, Deno, mdformat, rumdl, Taplo, and the layout rules of ESLint. Posto finds them in the site's packages, configuration files, and `.pre-commit-config.yaml`, also when those are further up in the repository. The first time you edit a file that wasn't formatted yet, more of it changes than what you edited.

In **Settings** (`Cmd/Ctrl + ,`) you can turn this off, or choose another formatter for the open site.

- If a site configures Prettier but doesn't install it, Posto downloads a copy of its own.
- The editor keeps the text as you typed it. Open the file again to see what the formatter made of it.
- Some formatters change more than the layout: they break shortcodes, template tags, or lists. Posto compares the page before and after. It keeps what isn't Markdown as it was, and saves the file without formatting it if anything else on the page would change. It also does that for pages over 100 kB.

The iOS app formats files for sites that use Prettier 3, with its own copy. It can't use Prettier plugins, configuration that's a script, or other formatters, so it saves the files of those sites without formatting them, as it does data files over 200 kB. You can turn it off in the app's settings. The Android app doesn't format files.

## Developer mode and raw source

Enable developer mode in **Settings** (`Cmd/Ctrl + ,`) to reveal the raw-source control and project-level Posto configuration tools. These tools can change collection labels and ordering, pin or sort entries, and add field or filename templates. Posto stores those presentation preferences in the project's `.posto/` directory so collaborators share them.

Posto offers the raw source without developer mode when a file needs it: when it has a value that Posto has no control for, or when editing it visually could change its formatting.

Raw editing is an escape hatch: it changes the stored file directly and does not provide schema controls or rich-text safeguards. It remains available automatically when a file cannot be edited visually.
