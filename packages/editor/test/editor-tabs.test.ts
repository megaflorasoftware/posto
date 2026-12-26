// @vitest-environment jsdom

import { describe, expect, test } from "vitest";
import type { Collection } from "@posto/core/site/config";
import { defaultEditorTabForFile, editorTabsForFile } from "../src/components/EditorPane";

describe("editorTabsForFile", () => {
  test("shows Raw for structured files only in developer mode", () => {
    const file = {
      filePath: "/site/post.md",
      fileContent: "---\ntitle: Hello\n---\nBody",
      entry: null,
    };

    expect(editorTabsForFile({ ...file, developerMode: false })).toEqual(["content"]);
    expect(editorTabsForFile({ ...file, developerMode: true })).toEqual(["content", "raw"]);
    expect(editorTabsForFile(file)).toEqual(["content"]);
  });

  test("shows Raw to everyone when the form can't edit all of it", () => {
    const file = {
      filePath: "/site/post.md",
      fileContent: "---\ntags: {a: 1}\n---\n",
      entry: null,
    };
    expect(editorTabsForFile({ ...file, needsRaw: true })).toEqual(["content", "raw"]);
    expect(editorTabsForFile({ ...file, needsRaw: false })).toEqual(["content"]);
  });

  test("shows the form of an entry that is a data file, or of an unknown type", () => {
    const entry: Collection = { name: "people", type: "collection", path: "people", fields: [] };
    const tabs = (name: string, fileContent: string) =>
      editorTabsForFile({ filePath: `/site/${name}`, fileContent, entry });
    expect(tabs("a.yml", "name: A\n")).toEqual(["content"]);
    expect(tabs("a.yml", "")).toEqual(["content"]);
    expect(tabs("a.json", '{ "name": "A" }')).toEqual(["content"]);
    expect(tabs("a.json", "[1]")).toEqual(["raw"]);
    expect(tabs("a.toml", "name = ")).toEqual(["raw"]);
    expect(tabs("a.svx", "---\ntitle: A\n---\n")).toEqual(["content"]);
    expect(tabs("a.svx", "<script></script>")).toEqual(["raw"]);
    expect(tabs("a.njk", "No fields")).toEqual(["content"]);
    const file = { filePath: "/site/a.yml", fileContent: "name: A\n", entry: null };
    expect(editorTabsForFile(file)).toEqual(["raw"]);
    expect(defaultEditorTabForFile("/site/a.yml")).toBe("content");
  });

  test("defaults each newly opened structured document to the visual editor", () => {
    expect(defaultEditorTabForFile("/site/post.md")).toBe("content");
    expect(
      defaultEditorTabForFile("/site/content.json", {
        collection: "posts",
        id: "first",
        path: ["first"],
        format: "json",
      }),
    ).toBe("content");
    expect(defaultEditorTabForFile("/site/styles.css")).toBe("raw");
  });

  test("keeps raw-only files editable for normal users", () => {
    expect(
      editorTabsForFile({
        filePath: "/site/styles.css",
        fileContent: "body {}",
        entry: null,
        developerMode: false,
      }),
    ).toEqual(["raw"]);
  });

  test("opens malformed Markdown frontmatter directly in raw mode for every user", () => {
    const file = {
      filePath: "/site/post.mdx",
      fileContent: "---\ntitle: [broken\n---\nBody",
      entry: null,
    };

    expect(editorTabsForFile({ ...file, developerMode: false })).toEqual(["raw"]);
    expect(editorTabsForFile({ ...file, developerMode: true })).toEqual(["raw"]);
  });
});
