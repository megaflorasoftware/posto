---
title: Previewing a site
description: Use the desktop live preview and inspect search and social metadata before publishing.
---

The desktop app runs the selected site locally and displays it beside the editor. Posto starts the development server when the project opens; see [Environment setup](/features/environment-setup/).

## Live preview

The preview pane shows the running site:

- Selecting a file moves the preview to that file's page. A file without a page, or whose page Posto can't work out, leaves the preview where it is.
- Clicking a link in the preview opens the source file behind that page when Posto can map it.
- Changing what decides a page's address, such as a `slug` or `permalink`, moves the preview along with it.
- Saving refreshes the running site through its development server.
- A site that is published under a path (Astro's `base`, Eleventy's `pathPrefix`, Hugo's `baseURL`, or Jekyll's `baseurl`) opens at that path.
- The toolbars that frameworks add to pages in development, such as Astro's dev toolbar, Nuxt DevTools, and the Next.js indicator, are left out. This is only so in Posto: your site's files and settings stay as they are, and the toolbars are there when you run the site yourself. Error messages still show.
- **Home** returns to the site root, and **Restart Preview** restarts the development server.

The live preview is desktop only; it depends on the local development server, which the mobile app does not run.

### When the server doesn't start

Some servers don't start while a file has a mistake. Hugo's doesn't when a page's front matter can't be read, for example. Posto then shows the server's last error, with a button that opens the file if the error names one. Once that file is saved, Posto starts the server again. **Show info for developers** has everything the server printed.

### How Posto finds a file's page

- **Astro**: pages are the files in `src/pages` (or `pages` in your `srcDir`). An entry of a content collection is where a dynamic page puts it: Posto reads which collection a page such as `src/pages/blog/[...slug].astro` passes to `getCollection()`, and whether its `params` use the entry's ID or a field. It follows functions in the site's own files, but not in packages. Starlight's docs are at the top of the site.
- **Eleventy**: Posto runs `eleventy --to=json` in the background once the preview is up, and again after changes. Its output goes to a temporary folder. Until it has answered, for drafts it leaves out, and for templates in JavaScript, Posto goes by the file's path and any `permalink` that isn't a template.
- **Hugo**: the same, with `hugo list all`.
- **Jekyll**: Posto applies the `permalink`, `collections`, `defaults` and `exclude` settings in `_config.yml` and in front matter.
- **Zola**: Posto applies `slug`, `path`, and `render` in front matter, and leaves the date out of a file's name.
- **HTML**: a page is at its file's path, and an `index.html` at its folder's.

Unless a page is sure to exist, Posto asks the running site for it before the preview goes there.

## Search and social preview

Select **Search/Socials** above the preview to see how the current page may appear in search results and shared links. Posto builds these cards from the rendered page's `<head>`, including the title, description, and preview image produced by the site itself.

The cards show the page's canonical address. If it has none, or one on the development server, they use [the site's address](/deployment/github/tracking-deployment-status/#the-sites-address).

This view requires the development server to be running. Treat it as a metadata check, not a guarantee: search engines and social platforms can crop images or rewrite text differently.
