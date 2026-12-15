// Vitest config for the media and publish golden generator
// (scripts/golden/media.test.ts), which records what the editor's media
// moves, reference rewrites, edit dialogs, validation and CDN publish plans
// write. Writes crates/posto-engine/tests/golden/media.json:
//
//   packages/editor/node_modules/.bin/vitest run --config scripts/golden/media.vitest.config.ts
//
// Bare imports resolve as if made from the editor package, so `@posto/ipc`
// here is the same module the editor's sources import, and mocking it here
// mocks it for them.
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const here = dirname(fileURLToPath(import.meta.url));
const repo = join(here, "..", "..");
const editorImporter = join(repo, "packages", "editor", "src", "index.ts");

export default {
  root: repo,
  plugins: [
    {
      name: "posto-golden-media-resolve-from-editor",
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
    include: ["scripts/golden/media.test.ts"],
    environment: "node",
    testTimeout: 120_000,
  },
};
