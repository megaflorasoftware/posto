import { describe, expect, test } from "vitest";
import {
  addressInDocument,
  DEFAULT_LAYOUT,
  fileAtAddress,
  sourceFolder,
  staticAddress,
  type SiteLayout,
} from "../src/media/layout";

const hugo: SiteLayout = {
  staticFolders: [
    { path: "static", url: "", except: ["static/build"] },
    { path: "photos", url: "/img" },
  ],
  sourceFolders: [{ path: "assets", url: "" }],
  base: "/docs",
};

describe("a site's layout", () => {
  test("says the address of a static file", () => {
    expect(staticAddress(DEFAULT_LAYOUT, "public/a b (1).png")).toBe("/a%20b%20%281%29.png");
    expect(staticAddress(hugo, "static/a.png")).toBe("/docs/a.png");
    expect(staticAddress(hugo, "photos/a.png")).toBe("/docs/img/a.png");
    for (const path of ["public/a.png", "static/build/a.js", "static/.hidden", "static"]) {
      expect(staticAddress(hugo, path)).toBeNull();
    }
  });

  test("finds the file at an address, with the site's base or without", () => {
    expect(fileAtAddress(hugo, "/docs/a.png")).toBe("static/a.png");
    expect(fileAtAddress(hugo, "/a.png")).toBe("static/a.png");
    expect(fileAtAddress(hugo, "/img/a.png")).toBe("photos/a.png");
    expect(fileAtAddress(hugo, "a.png")).toBeNull();
  });

  test("can serve the site's own folder, without what starts with an underscore", () => {
    const jekyll: SiteLayout = { staticFolders: [{ path: "", url: "", skipsUnderscored: true }] };
    expect(staticAddress(jekyll, "assets/a.png")).toBe("/assets/a.png");
    expect(staticAddress(jekyll, "_site/a.png")).toBeNull();
    expect(fileAtAddress(jekyll, "/assets/a.png")).toBe("assets/a.png");
  });

  test("a page refers to its own images by path, and to others by address", () => {
    const bundles: SiteLayout = { ...hugo, pageFiles: true };
    const page = "content/posts/trip/index.md";
    expect(addressInDocument(bundles, page, "content/posts/trip/a.png")).toBeNull();
    expect(addressInDocument(bundles, page, "static/a.png")).toBe("/docs/a.png");
    expect(addressInDocument(bundles, page, "assets/a.png")).toBe("/a.png");
    expect(addressInDocument(bundles, page, "content/posts/other/a.png")).toBeNull();
    const section = "content/posts/_index.md";
    expect(addressInDocument(bundles, section, "static/a.png")).toBe("/docs/a.png");
    const sections: SiteLayout = {
      ...bundles,
      staticFolders: [{ path: "content", url: "" }],
      sectionPages: true,
    };
    expect(addressInDocument(sections, section, "content/posts/a.png")).toBeNull();
    const own = "content/posts/trip/+page.md";
    const image = "content/posts/trip/a.png";
    const served: SiteLayout = { ...sections, pageFiles: true };
    expect(addressInDocument(served, own, image)).toBe("/docs/posts/trip/a.png");
    expect(addressInDocument({ ...served, indexNames: ["+page"] }, own, image)).toBeNull();
  });

  test("only a source folder without an address is referred to by path", () => {
    expect(sourceFolder(hugo)).toBeNull();
    expect(sourceFolder({ ...DEFAULT_LAYOUT, sourceFolders: [{ path: "src" }] })).toBe("src");
  });
});
