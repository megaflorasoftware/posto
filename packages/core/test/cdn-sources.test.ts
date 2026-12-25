import { describe, expect, test } from "vitest";
import {
  cdnObjectForUrl,
  cdnObjectKey,
  cdnObjectUrl,
  derivedImageSizes,
  srcsetFor,
  type CdnSource,
} from "../src/media/sources";
import { mediaInputPath, type MediaLibrary } from "../src/pagescms/config";
import {
  discoverImageLibraryAssets,
  imageDetailUpdates,
  imageDimensionFields,
  withImageDetails,
} from "../src/project/mediaLibrary";

const bunny: CdnSource = {
  name: "cdn",
  label: "CDN",
  provider: "bunny",
  bucket: "my-site-media",
  region: "ny",
  prefix: "images",
  publicUrl: "https://media.example.com",
};

describe("CDN object keys", () => {
  const sha256 = "1a2b3c4d".repeat(8);

  test.each([
    ["images", "trips", "harbor.jpg", "images/trips/harbor-1a2b3c4d.jpg"],
    [undefined, "", "harbor.JPG", "harbor-1a2b3c4d.jpg"],
    [
      "images",
      "My Trips/2026",
      "Sunset at Sea (1).jpeg",
      "images/My-Trips/2026/Sunset-at-Sea-1-1a2b3c4d.jpeg",
    ],
    ["images", "../secret/./", "..hidden.png", "images/secret/hidden-1a2b3c4d.png"],
    ["images", "", "日本語.webp", "images/image-1a2b3c4d.webp"],
    ["images", "", "no-extension", "images/no-extension-1a2b3c4d"],
  ])("prefix %s, folder %s, file %s", (prefix, folder, filename, key) => {
    expect(cdnObjectKey({ prefix }, folder, filename, sha256)).toBe(key);
  });

  test("builds public URLs from keys", () => {
    const source = { publicUrl: "https://media.example.com/site" };
    expect(cdnObjectUrl(source, "images/a-1a2b3c4d.jpg")).toBe(
      "https://media.example.com/site/images/a-1a2b3c4d.jpg",
    );
  });
});

describe("CDN URLs", () => {
  const sources: CdnSource[] = [
    { ...bunny, name: "a" },
    { ...bunny, name: "b", publicUrl: "https://other.example.com", prefix: undefined },
  ];

  test("finds the source and key behind a URL", () => {
    expect(cdnObjectForUrl(sources, "https://media.example.com/images/a%20b-1a2b3c4d.jpg")).toEqual(
      { source: sources[0], key: "images/a b-1a2b3c4d.jpg" },
    );
    expect(cdnObjectForUrl(sources, "https://other.example.com/x.jpg")?.source.name).toBe("b");
  });

  test.each([
    "https://elsewhere.example.com/images/a.jpg",
    "https://media.example.com/private/a.jpg",
    "https://media.example.com/images/../secret.jpg",
    "https://media.example.com/images/%E0%A4%A.jpg",
    "https://media.example.com/images/",
  ])("rejects %s", (url) => {
    expect(cdnObjectForUrl(sources, url)).toBeNull();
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

  test("finds annotated dimension fields anywhere in the entry", () => {
    expect(imageDimensionFields(nested)).toEqual({
      width: [["asset", "width"]],
      height: [["asset", "height"]],
    });
  });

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
    expect(imageDimensionFields(plain)).toBeNull();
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

  test("validation fills only initial fields whose key is missing", () => {
    const updates = (metadata: Record<string, unknown>) =>
      imageDetailUpdates(nested, metadata, details, "when-missing");
    expect(updates({})).toEqual([
      { path: ["asset", "width"], value: 40 },
      { path: ["asset", "height"], value: 20 },
    ]);
    expect(updates({ asset: { width: null, height: "" } })).toEqual([]);
    expect(updates({ asset: { width: 1200 } })).toEqual([{ path: ["asset", "height"], value: 20 }]);
    // Import treats empty values as unset.
    expect(imageDetailUpdates(nested, { asset: { width: null } }, details)).toHaveLength(2);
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

describe("image sizes", () => {
  const source: CdnSource = {
    ...bunny,
    images: { widths: [480, 1600, 3200], format: "webp", quality: 80 },
  };
  const key = "photo/harbor-1a2b3c4d.jpg";

  test("names each size after its original, width, and quality", () => {
    expect(derivedImageSizes(source, key, "image/jpeg", { width: 4128, height: 6192 })).toEqual([
      { key: "photo/harbor-1a2b3c4d-480w-q80.webp", width: 480, height: 720 },
      { key: "photo/harbor-1a2b3c4d-1600w-q80.webp", width: 1600, height: 2400 },
      { key: "photo/harbor-1a2b3c4d-3200w-q80.webp", width: 3200, height: 4800 },
    ]);
  });

  test("never upscales", () => {
    const widths = (width: number) =>
      derivedImageSizes(source, key, "image/jpeg", { width, height: width }).map(
        (size) => size.width,
      );
    expect(widths(2000)).toEqual([480, 1600]);
    expect(widths(300)).toEqual([300]);
  });

  test("skips images it can't resize", () => {
    const size = { width: 4000, height: 3000 };
    expect(derivedImageSizes(source, "photo/a.svg", "image/svg+xml", size)).toEqual([]);
    expect(derivedImageSizes(source, "photo/a.gif", "image/gif", size)).toEqual([]);
    expect(derivedImageSizes(source, key, "image/jpeg", null)).toEqual([]);
    expect(derivedImageSizes({}, key, "image/jpeg", size)).toEqual([]);
  });

  test("lists sizes as a srcset", () => {
    const sizes = derivedImageSizes(source, key, "image/jpeg", { width: 2000, height: 1000 });
    expect(srcsetFor(source, sizes)).toBe(
      "https://media.example.com/photo/harbor-1a2b3c4d-480w-q80.webp 480w, " +
        "https://media.example.com/photo/harbor-1a2b3c4d-1600w-q80.webp 1600w",
    );
  });

  test("srcset and placeholder fields take their values from the details", () => {
    const from = (value: string) => ({
      defaultFrom: { field: ["image"], value, locked: true },
    });
    const library: MediaLibrary = {
      collection: "photos",
      base: "src/media/photos",
      patterns: ["**/*.yaml"],
      metadataExtensions: ["yaml"],
      imageFieldPath: ["image"],
      fields: [
        { name: "image", type: "image" },
        { name: "srcset", type: "string", options: from("srcset") },
        { name: "placeholder", type: "string", options: from("placeholder") },
      ],
    };
    const details = {
      captureDate: null,
      dimensions: null,
      srcset: "https://x/a-480w-q80.webp 480w",
      placeholder: "data:image/webp;base64,AAAA",
    };
    expect(imageDetailUpdates(library, {}, details)).toEqual([
      { path: ["srcset"], value: details.srcset },
      { path: ["placeholder"], value: details.placeholder },
    ]);
    expect(imageDetailUpdates(library, {}, { captureDate: null, dimensions: null })).toEqual([]);
  });
});
