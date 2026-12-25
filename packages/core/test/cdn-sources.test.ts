import { describe, expect, test } from "vitest";
import { cdnObjectUrl } from "../src/media/sources";
import { mediaInputPath, type MediaLibrary } from "../src/site/config";
import { discoverImageLibraryAssets, withImageDetails } from "../src/project/mediaLibrary";

describe("CDN object URLs", () => {
  test("builds public URLs from keys", () => {
    const source = { publicUrl: "https://media.example.com/site" };
    expect(cdnObjectUrl(source, "images/a-1a2b3c4d.jpg")).toBe(
      "https://media.example.com/site/images/a-1a2b3c4d.jpg",
    );
  });
});

describe("library image dimensions", () => {
  const from = (value: string, locked = false) => ({
    defaultFrom: { field: ["asset", "src"], value, locked },
  });
  const details = { captureDate: null, dimensions: { width: 40, height: 20 } };
  const width = { name: "width", type: "number", options: from("width") };
  const height = { name: "height", type: "number", options: from("height") };
  const nested: MediaLibrary = {
    collection: "photos",
    base: "src/data/photos",
    patterns: ["**/*.yaml"],
    metadataExtensions: ["yaml"],
    imageFieldPath: ["asset", "src"],
    fields: [
      {
        name: "asset",
        type: "object",
        fields: [{ name: "src", type: "image" }, width, height],
      },
    ],
  };

  test("ignores fields that are only named width and height", () => {
    const plain = {
      ...nested,
      fields: [
        {
          ...nested.fields[0],
          fields: [
            { name: "src", type: "image" },
            { name: "width", type: "number" },
            { name: "height", type: "number" },
          ],
        },
      ],
    };
    expect(withImageDetails(plain, {}, details)).toEqual({});
  });

  test("fills empty fields without changing the original metadata", () => {
    const metadata = { asset: { alt: "Harbor" } };
    expect(withImageDetails(nested, metadata, details)).toEqual({
      asset: { alt: "Harbor", width: 40, height: 20 },
    });
    expect(metadata).toEqual({ asset: { alt: "Harbor" } });
  });

  test("keeps dimensions that are already set", () => {
    expect(withImageDetails(nested, { asset: { width: 1200 } }, details)).toEqual({
      asset: { width: 1200, height: 20 },
    });
  });

  test("locked fields always take the image's value", () => {
    const locked = {
      ...nested,
      fields: [
        {
          ...nested.fields[0],
          fields: [
            { name: "src", type: "image" },
            { name: "width", type: "number", options: from("width", true) },
          ],
        },
      ],
    };
    expect(withImageDetails(locked, { asset: { width: 1200 } }, details)).toEqual({
      asset: { width: 40 },
    });
  });
});

describe("published image values", () => {
  const library: MediaLibrary = {
    collection: "photos",
    base: "src/data/photos",
    patterns: ["**/*.yaml"],
    metadataExtensions: ["yaml"],
    imageFieldPath: ["src"],
    fields: [],
  };
  const url = "https://media.example.com/images/harbor-1a2b3c4d.jpg";
  const entry = (name: string, src: string) => ({
    path: `/site/src/data/photos/${name}.yaml`,
    content: `src: ${src}\nalt: Harbor\n`,
  });

  test("a CDN URL is a valid library image with no local path", () => {
    const [asset] = discoverImageLibraryAssets(library, "/site", [entry("harbor", url)], []);
    expect(asset.imagePath).toBeNull();
    expect(asset.imageUrl).toBe(url);
    expect(asset.health).toEqual(["valid"]);
  });

  test("entries may share one CDN URL", () => {
    const assets = discoverImageLibraryAssets(
      library,
      "/site",
      [entry("one", url), entry("two", url)],
      [],
    );
    expect(assets.map((asset) => asset.health)).toEqual([["valid"], ["valid"]]);
  });

  test("local images in the same library keep their local path", () => {
    const [asset] = discoverImageLibraryAssets(
      library,
      "/site",
      [entry("local", "./local.jpg")],
      ["/site/src/data/photos/local.jpg"],
    );
    expect(asset.imagePath).toBe("/site/src/data/photos/local.jpg");
    expect(asset.imageUrl).toBeUndefined();
  });

  test("a CDN URL never resolves to a local media path", () => {
    expect(mediaInputPath("/site", { name: "public", input: "public", output: "/" }, url)).toBe(
      null,
    );
  });
});
