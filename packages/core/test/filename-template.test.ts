import { expect, test } from "vitest";
import {
  DEFAULT_FILENAME_PATTERN,
  entryFilenamePattern,
  expandFieldTemplate,
  fieldKey,
  generateFilename,
  namesInKey,
  renamedFilename,
  type Collection,
} from "../src/site/config";

function assert(condition: unknown, message: string): asserts condition {
  if (!condition) throw new Error(message);
}

const blog: Collection = {
  name: "blog",
  type: "collection",
  path: "src/blog",
  fields: [
    { name: "title", type: "string" },
    { name: "slug", type: "string" },
  ],
};

const values = { title: "A Different Title", slug: "custom-slug" };

test("generates filenames from explicit and legacy slug tokens", () => {
  assert(
    generateFilename("{fields.slug}.mdx", blog, values) === "custom-slug.mdx",
    "an explicit fields.slug token uses the actual slug field",
  );
  assert(
    generateFilename("{slug}.mdx", blog, values) === "a-different-title.mdx",
    "the legacy bare slug token remains an alias for the primary field",
  );
});

test("produces a rename target when the slug changes", () => {
  assert(
    renamedFilename("{fields.slug}.mdx", blog, values, "a-different-title.mdx") ===
      "custom-slug.mdx",
    "editing the slug produces a rename target",
  );
});

test("filename defaults come from neutral entry metadata", () => {
  assert(entryFilenamePattern(blog) === DEFAULT_FILENAME_PATTERN, "Pages defaults remain neutral");
  assert(
    entryFilenamePattern({ ...blog, filenameFallback: "{primary}.mdx" }) === "{primary}.mdx",
    "an adapter can provide its own fallback",
  );
  assert(
    entryFilenamePattern({ ...blog, filename: "{fields.slug}.md" }) === "{fields.slug}.md",
    "explicit configuration wins over the adapter fallback",
  );
});

test("a dot leads into an object, unless a field has the whole name", () => {
  const nested = { seo: { title: "Nested", "a.b": 1 }, "og.meta": { title: "Og" } };
  const both = { ...nested, "seo.title": "Whole" };
  for (const expand of [
    expandFieldTemplate,
    (template: string, given: Record<string, unknown>) => generateFilename(template, blog, given),
  ]) {
    expect(expand("{fields.seo.title|slug}.md", nested)).toBe("nested.md");
    expect(expand("{seo.title|slug}.md", both)).toBe("whole.md");
    expect(expand("{fields.seo.a.b}-{og.meta.title}", nested)).toBe("1-Og");
  }
  expect(expandFieldTemplate("{seo.title}", { ...nested, "seo.title": null })).toBeNull();
  expect(renamedFilename("{fields.seo.title|slug}.md", blog, nested, "a.md")).toBe("nested.md");
});

test("keys tell a dotted name from a path, as Rust's do", () => {
  for (const [names, key] of [
    [["title"], "title"],
    [["seo", "title"], "seo.title"],
    [["seo.title"], "seo\\.title"],
    [["a\\", "b.c"], "a\\\\.b\\.c"],
    [["a", ""], "a."],
  ] as [string[], string][]) {
    expect(fieldKey(names)).toBe(key);
    expect(namesInKey(key)).toEqual(names);
  }
});
