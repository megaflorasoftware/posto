---
title: Managing site media
description: Browse, import, organize, edit, and reuse public media and metadata-backed image libraries.
---

The **Media** sidebar brings the site's media sources into one place. It has a tab for each folder of static files your site has, such as `public/` or `static/`, and one for each detected metadata-backed image library.

## Public media and image libraries

Posto distinguishes between two kinds of media:

- **Static files** are images, audio, video, and other downloadable files that your site serves as they are. Content stores their public address, such as `/images/harbor.jpg`.
- **Image libraries** pair each image with a YAML or JSON record containing reusable metadata such as alt text, caption, or credit. They are detected from supported Astro content collections.

See [Media libraries](/frameworks/astro/media-libraries/) for setting one up.

### Where Posto finds static files

Posto reads the folder from your framework's settings:

| Framework | Folders                                                                |
| --------- | ---------------------------------------------------------------------- |
| Astro     | `publicDir` (`public/`), and the images in `srcDir` (`src/`)           |
| Hugo      | `staticDir` or module mounts (`static/`), and the images in `assets/`  |
| Zola      | `static/`                                                              |
| Eleventy  | What `addPassthroughCopy` copies, at the address it's copied to        |
| Jekyll    | The site's own folder, except for what Jekyll leaves out               |
| Apps      | `public/`, or `static/` for SvelteKit, unless the config names another |
| Others    | `static/` or `public/`, or the site's own folder for plain HTML        |

If the site has a base path, such as `/docs`, Posto includes it in the addresses it writes in Markdown. With Eleventy's `HtmlBasePlugin` it doesn't, because the plugin adds it. Posto never imports into a folder that your framework's build writes, such as Hugo's `public/`.

A page that has its own folder, such as Hugo's `content/trip/index.md`, can also use the images beside it. They're under **this page** when you choose media for that page, and the page refers to them by their path from there: `harbor.jpg`.

You can add folders for image fields with `media.folders` in `.posto/index.json`.

## Importing media

Use **Import files** on a folder's tab to add static files. Use **Import images** in an image-library tab to choose images, their destination folder, and their metadata. Importing only waits for values the site needs to build, which the dialog names. A value that doesn't fit an optional field is left out, and the dialog says so before you import.

On desktop, you can also drag image files from your computer:

- Drop them onto an open media folder to import them there.
- Drop them into the rich-text body to insert them at that position. If the site has image libraries, Posto asks which one to import them into. Otherwise they go beside the page if it has its own folder, or with the site's static images.

Posto generates thumbnails for browsing. HEIC and HEIF images are converted to a browser-compatible format during import when necessary.

## Images on a CDN

A developer can set up a library or image field to store its images on a CDN. Importing works the same way, but the image stays on your device until you publish, when Posto uploads it. The first time you publish to a CDN, Posto asks for the storage password and saves it on this device. See [CDN media](/frameworks/cdn-media/) for setup.

Images already on a CDN can be edited and deleted, but not renamed or moved. Deleting one removes it from the CDN after your next publish.

## Organizing files and folders

Each tab supports folders. Create a folder with **New folder**, or drag media and folders onto another folder to move them. Select several items with their selection controls or by holding Shift while clicking, then move or delete the group from the footer. In an image library, **Select all items** selects everything in the open folder, and **Deselect all items** clears the selection. Press Escape to clear the selection.

The media pane, where a file opens with its folder beside it, works the same way: drag files and folders onto a folder, into another column, or onto the row that leads up. Dragging one of several selected rows moves them all, and holding a drag over a closed folder opens it.

When a library's schema takes fields from its images, **Validate items** brings the selected entries, and everything inside selected folders, up to date. It sets locked fields such as `value=schema.image.width` from each image. It also fills `initial=` fields that an entry doesn't have yet, but leaves a field that's present and empty alone. Use it after changing the schema so existing entries catch up. Images already on a CDN are measured by downloading only the start of each file.

Open an individual item to rename it or, for an image-library asset, edit its metadata. When you move or rename a file, Posto updates what refers to it: frontmatter, data files, Markdown, templates, components, scripts, and stylesheets. It only changes addresses that lead to that file as a whole.

Some mentions can't be updated safely, such as a filename that a template puts a folder in front of, a file that can't be parsed, or a theme that is its own repository. Posto lists those files and asks before it moves anything.

Updating library alt text also updates direct Markdown image references to that asset.

Check where an item is used before deleting it. Deletion removes the selected files and folders but does not repair references that now point to a missing item. It can't be undone in Posto.

On sites that serve their whole folder, such as Jekyll's, a folder can hold pages beside its images. Posto names the files that aren't media before it deletes a folder with any, and doesn't list folders that have no media at all.

## Using media in content

Drag one or more media items from the sidebar into the rich-text body. Images become Markdown images, audio and video become HTML media elements, and other files become links. Drag an image onto an image field to replace its value, or use the field's clear action to remove an optional image.

Images already in the body can be dragged to a new position, edited, or removed from the document without deleting the underlying media file.
