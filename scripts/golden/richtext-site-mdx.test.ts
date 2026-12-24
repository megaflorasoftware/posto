// The .mdx half of the site check; see richtext-site.test.ts.

import { describe, test } from "vitest";

import { recordSite } from "./richtext-shared";

describe.skipIf(!process.env.POSTO_GOLDEN_SITE)("site check", () => {
  test("records the site's .mdx files", () => {
    recordSite("mdx");
  });
});
