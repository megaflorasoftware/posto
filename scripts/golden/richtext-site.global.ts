// Vitest global setup for the site check (richtext-site*.test.ts). The .md
// and .mdx halves run in separate test files, possibly in parallel, so each
// writes a part file; teardown runs once both are done and merges them into
// POSTO_GOLDEN_SITE_OUT, sorted by path. Does nothing without
// POSTO_GOLDEN_SITE.

import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";

const modes = ["md", "mdx"] as const;

function parts(): string[] | null {
  const out = process.env.POSTO_GOLDEN_SITE_OUT;
  if (!process.env.POSTO_GOLDEN_SITE || !out) return null;
  // Same naming as sitePartPath in richtext-shared.ts, which can't be
  // imported here: it pulls in the editor, and this runs outside jsdom.
  return modes.map((mode) => `${out}.${mode}.part.json`);
}

export function setup() {
  for (const part of parts() ?? []) rmSync(part, { force: true });
}

export function teardown() {
  const files = parts();
  if (!files) return;
  const records: { name: string }[] = [];
  for (const part of files) {
    if (!existsSync(part)) continue;
    records.push(...(JSON.parse(readFileSync(part, "utf8")) as { name: string }[]));
    rmSync(part);
  }
  records.sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
  const lines = records.map((record) => JSON.stringify(record));
  writeFileSync(
    process.env.POSTO_GOLDEN_SITE_OUT!,
    lines.length === 0 ? "[]\n" : `[\n${lines.join(",\n")}\n]\n`,
  );
}
