// Vitest config for the markdown parse/serialize golden generator
// (scripts/golden/richtext-{md,mdx,site}.test.ts). See README.md here for the
// commands.
//
// pnpm installs @tiptap/*, @mantine/*, react and friends only under
// packages/editor/node_modules, so bare imports from this folder would not
// resolve. The plugin below resolves them as if they were imported from the
// editor package, which also guarantees the generator and the app's source
// share one copy of every module (ProseMirror's `instanceof` checks and
// @tiptap/markdown's registration on the `marked` singleton both need that).
//
// Each test file runs in its own module registry (Vitest's default
// isolation), which is what keeps .md and .mdx editors from sharing marked
// extensions.
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const here = dirname(fileURLToPath(import.meta.url));
const repo = join(here, "..", "..");
const editorImporter = join(repo, "packages", "editor", "src", "index.ts");

export default {
  root: repo,
  plugins: [
    {
      name: "posto-golden-markdown-resolve-from-editor",
      enforce: "pre" as const,
      async resolveId(
        this: { resolve: (s: string, i: string, o: object) => Promise<unknown> },
        source: string,
        importer: string | undefined,
        options: object,
      ) {
        if (!importer || !importer.startsWith(here)) return null;
        if (source.startsWith(".") || source.startsWith("/") || source.startsWith("node:")) {
          return null;
        }
        return this.resolve(source, editorImporter, { ...options, skipSelf: true });
      },
    },
  ],
  test: {
    include: [
      "scripts/golden/richtext-md.test.ts",
      "scripts/golden/richtext-mdx.test.ts",
      "scripts/golden/richtext-site.test.ts",
      "scripts/golden/richtext-site-mdx.test.ts",
    ],
    environment: "jsdom",
    globalSetup: [join(here, "richtext-site.global.ts")],
    testTimeout: 600_000,
  },
};
