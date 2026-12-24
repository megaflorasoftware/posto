// Golden fixtures for the markdown parse/serialize port (crates/posto-richtext):
// what the body editor makes of every corpus input in .mdx mode. Writes
// crates/posto-richtext/tests/golden/markdown-mdx.json.
//
// Regenerate from the repo root (see README.md here):
//
//   packages/editor/node_modules/.bin/vitest run --config scripts/golden/richtext-markdown.vitest.config.ts scripts/golden/richtext-mdx.test.ts
//
// This file creates only .mdx editors: @tiptap/markdown registers each
// editor's tokenizers on the global `marked` singleton, and Vitest gives
// every test file its own module registry.

import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";

import { corpusFor } from "./richtext-corpus";
import { recordCase, writeRecords } from "./richtext-shared";

// jsdom replaces the global URL, which node:url's fileURLToPath rejects.
const here = dirname(fileURLToPath(import.meta.url));
const out = join(
  here,
  "..",
  "..",
  "crates",
  "posto-richtext",
  "tests",
  "golden",
  "markdown-mdx.json",
);

test("records the .mdx corpus", () => {
  const records = corpusFor("mdx").map((c) => recordCase(c, "mdx"));
  expect(records.length).toBeGreaterThan(0);
  writeRecords(out, records);
});
