---
title: Managing site media
description: Browse, import, organize, edit, and reuse public media and metadata-backed image libraries.
---

The **Media** sidebar brings the site's media sources into one place. It always includes files under `public/` and adds a tab for each detected metadata-backed image library.

## Public media and image libraries

Posto distinguishes between two kinds of media:

- **Public media** includes images, audio, video, and other downloadable files under `public/`. Content stores the site's public URL, such as `/images/harbor.jpg`.
- **Image libraries** pair each image with a YAML or JSON record containing reusable metadata such as alt text, caption, or credit. They are detected from supported Astro content collections.

Pages CMS media sources can point image fields at public directories or other repository folders, but they do not create paired-metadata image libraries. Files under `public/` also appear in the public-media workflow. See the setup guides for [Astro](/frameworks/astro/media-libraries/) and [Pages CMS](/frameworks/pages-cms/media-libraries/).

## Importing media

Use **Import files** on the **Public** tab to add public media. Use **Import images** in an image-library tab to choose images, their destination folder, and required metadata.

On desktop, you can also drag image files from your computer:

- Drop them onto an open media folder to import them there.
- Drop them into the rich-text body to choose a library and insert them at that position after import.

Posto generates thumbnails for browsing. HEIC and HEIF images are converted to a browser-compatible format during import when necessary.

## Images on a CDN

A developer can set up a library or image field to store its images on a CDN. Importing works the same way, but the image stays on your device until you publish, when Posto uploads it. The first time you publish to a CDN, Posto asks for the storage password and saves it on this device. See [CDN media](/frameworks/cdn-media/) for setup.

Images already on a CDN can be edited and deleted, but not renamed or moved. Deleting one removes it from the CDN after your next publish.

## Organizing files and folders

Each tab supports folders. Create a folder with **New folder**, or drag media and folders onto another folder to move them. Select several items with their selection controls or by holding Shift while clicking, then move or delete the group from the footer. In an image library, **Select all items** selects everything in the open folder, and **Deselect all items** clears the selection. Press Escape to clear the selection.

The media pane, where a file opens with its folder beside it, works the same way: drag files and folders onto a folder, into another column, or onto the row that leads up. Dragging one of several selected rows moves them all, and holding a drag over a closed folder opens it.

When a library's schema takes fields from its images, **Validate items** brings the selected entries, and everything inside selected folders, up to date. It sets locked fields such as `value=schema.image.width` from each image. It also fills `initial=` fields that an entry doesn't have yet, but leaves a field that's present and empty alone. Use it after changing the schema so existing entries catch up. Images already on a CDN are measured by downloading only the start of each file.

Open an individual item to rename it or, for an image-library asset, edit its metadata. When recognized references point to a file that is moved or renamed, Posto updates those references in frontmatter, data files, and Markdown or MDX content, including links, `src` attributes, and imports. Addresses written in `.astro` files and other code are left alone. Updating library alt text also updates direct Markdown image references to that asset.

Check where an item is used before deleting it. Deletion removes the selected files and folders but does not repair references that now point to a missing item.

## Using media in content

Drag one or more media items from the sidebar into the rich-text body. Images become Markdown images, audio and video become HTML media elements, and other files become links. Drag an image onto an image field to replace its value, or use the field's clear action to remove an optional image.

Images already in the body can be dragged to a new position, edited, or removed from the document without deleting the underlying media file.
