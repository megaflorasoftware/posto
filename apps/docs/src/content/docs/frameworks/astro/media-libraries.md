---
title: Media libraries
description: Define an Astro image collection that Posto can import, organize, and reuse with its metadata.
---

A Posto media library is an Astro content collection that pairs each image with reusable metadata. When a collection matches the shape below, Posto imports, moves, renames, and deletes each image together with its metadata record. Selecting the image elsewhere carries that metadata with it. See [Managing site media](/features/managing-site-media/).

## What Posto recognizes

A collection is treated as a media library when all of these hold:

1. It uses a **`glob()` loader** with a static string `base`.
2. Its schema has **exactly one** [`image()`](https://docs.astro.build/en/guides/images/#images-in-content-collections) field, and that field is a scalar (nested only through objects, never inside a list).
3. The loader's `pattern` matches **YAML or JSON** metadata files.
4. Most of its entries have their image beside them by the same name, as `beach.jpg` and `beach.yml` do, or on a CDN. Authors with a portrait from another folder are an ordinary collection. This doesn't matter for a new collection without entries, or if the image field names a CDN source.

Recognized image formats are `avif`, `gif`, `jpeg`, `jpg`, `png`, `svg`, `tif`, `tiff`, and `webp`.

## Example

This example defines a photo library in which each YAML entry describes one image:

```ts
// src/content.config.ts
import { defineCollection, z } from "astro:content";
import { glob } from "astro/loaders";

const photos = defineCollection({
  loader: glob({ base: "./src/data/photos", pattern: "**/*.yaml" }),
  schema: ({ image }) =>
    z.object({
      src: image(), // the single image field
      alt: z.string(),
      credit: z.string().optional(),
    }),
});

export const collections = { photos };
```

```yaml
# src/data/photos/harbor-at-dawn.yaml
src: ./harbor-at-dawn.jpg
alt: Fishing boats moored in a harbor at first light
credit: Jane Rivera
```

JSON metadata works the same way: use `**/*.json` as the pattern and store each entry as JSON. The image field may be nested inside an object, such as `z.object({ image: image(), focalPoint: z.string() })`, but it cannot be inside a list.

## Filling fields from the photo

A field can take its value from the photo in the library's image field. Annotate it in the field's description, in the form `action=schema.<image field>.<value>`:

```ts
schema: ({ image }) =>
  z.object({
    src: image(),
    taken_at: z.date().optional().describe("initial=schema.src.capture-date"),
    width: z.number().optional().describe("value=schema.src.width"),
    height: z.number().optional().describe("value=schema.src.height"),
  }),
```

The action decides who controls the field:

- **`initial`** sets a default when an import creates the entry. It appears in the import form, so you can change it, and Posto never replaces a value that's already set.
- **`value`** makes Posto control the field. It's always set from the photo and appears in forms locked.

| Value          | Takes                                                                                                                                                                                       |
| -------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `capture-date` | When the photo was taken, from its metadata, as a local date and time, so photos from the same day sort in order. The field shows a date and time picker. Empty when the photo has no date. |
| `width`        | The width the photo displays at, after any rotation recorded by the camera.                                                                                                                 |
| `height`       | The height the photo displays at, after any rotation recorded by the camera.                                                                                                                |
| `srcset`       | The image's smaller sizes on a CDN, for an `<img srcset>` attribute. See [serve smaller sizes](/frameworks/cdn-media/#serve-smaller-sizes).                                                 |
| `placeholder`  | A 24px copy of the photo as a `data:` URI, to show blurred while the image loads.                                                                                                           |

The middle part is the image field's name, or a dotted path such as `asset.src` for a nested one. If it doesn't name the library's image field, Posto shows a warning and leaves the field alone. When a library [stores images on a CDN](/frameworks/cdn-media/), Posto also sets width and height when it uploads an image, because the original leaves the device at that point. Capture dates are only read at import. After adding an annotation or switching a field to `value=`, select the existing entries and choose **Validate items**. It sets `value=` fields from each image, and fills `initial=` fields only where the entry doesn't have the key, so a value someone cleared stays empty.

## Storing images on a CDN

A library can keep its images on Bunny Storage or an S3-compatible service instead of in the repository. Add `value=posto.media.<name>` to the image field's description, as in `image().describe("value=posto.media.cdn")`, and define the source in `.posto/index.json`. See [CDN media](/frameworks/cdn-media/).

## When a collection is skipped

If a collection resembles a media library but does not meet these requirements, Posto shows a diagnostic with the relevant resolution:

| Reason                               | Resolution                                                    |
| ------------------------------------ | ------------------------------------------------------------- |
| More than one `image()` field        | Split into separate collections, or keep a single image field |
| `glob()` loader has no static `base` | Use a plain string `base` path                                |
| Uses a custom `generateId`           | Remove it so Posto can manage entry IDs                       |
| The `image()` field is inside a list | Move it to a scalar (nested only through objects)             |
| Metadata is not YAML or JSON         | Use a `**/*.yaml`, `**/*.yml`, or `**/*.json` pattern         |
