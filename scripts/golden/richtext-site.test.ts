// Site check for the markdown parse/serialize port: records what the body
// editor makes of every content file of a real site, in the corpus fixtures'
// format, with `name` set to the file's path relative to the site. Skipped
// unless POSTO_GOLDEN_SITE names the site directory.
//
// This file handles .md and .markdown files; richtext-site-mdx.test.ts
// handles .mdx files in its own module registry (see richtext-shared.ts for
// why modes can't share one). Each writes a part file next to
// POSTO_GOLDEN_SITE_OUT and richtext-site.global.ts merges them into it.
//
//   POSTO_GOLDEN_SITE=<site> POSTO_GOLDEN_SITE_OUT=<out.json> \
//     packages/editor/node_modules/.bin/vitest run \
//     --config scripts/golden/richtext-markdown.vitest.config.ts richtext-site

import { describe, test } from "vitest";

import { recordSite } from "./richtext-shared";

describe.skipIf(!process.env.POSTO_GOLDEN_SITE)("site check", () => {
  test("records the site's .md files", () => {
    recordSite("md");
  });
});
