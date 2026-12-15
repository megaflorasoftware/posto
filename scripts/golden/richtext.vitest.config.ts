// Vitest config for the rich-text editor golden generator
// (scripts/golden/richtext-editor.test.ts). See that file for the command.
//
// pnpm installs @tiptap/*, @mantine/*, react and friends only under
// packages/editor/node_modules, so bare imports from this folder would not
// resolve. The plugin below resolves them as if they were imported from the
// editor package, which also guarantees the generator and the app's source
// share one copy of every module (ProseMirror's `instanceof` checks need that).
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const here = dirname(fileURLToPath(import.meta.url));
const repo = join(here, "..", "..");
const editorImporter = join(repo, "packages", "editor", "src", "index.ts");

export default {
  root: repo,
  plugins: [
    {
      name: "posto-golden-resolve-from-editor",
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
      "scripts/golden/richtext-editor.test.ts",
      "scripts/golden/richtext-positions.test.ts",
    ],
    environment: "jsdom",
    setupFiles: [join(here, "richtext.setup.ts")],
    testTimeout: 600_000,
  },
};
