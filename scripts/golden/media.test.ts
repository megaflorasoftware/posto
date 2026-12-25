// Golden fixtures for validating an image library (crates/posto-engine): what
// that writes to a site. Writes
// crates/posto-engine/tests/golden/media_validation.json.
//
// Regenerate from the repo root:
//
//   packages/editor/node_modules/.bin/vitest run --config scripts/golden/media.vitest.config.ts
//
// Each case starts from a small site held in memory at the virtual root
// `/site`, runs the real TypeScript against it with `@posto/ipc` answered by
// that memory (the same commands the app sends to the backend), and records
// the result and every file afterwards. The Rust test writes the same site
// to a temporary folder, runs its own, and compares.

import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test, vi } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));
const out = join(
  here,
  "..",
  "..",
  "crates",
  "posto-engine",
  "tests",
  "golden",
  "media_validation.json",
);

const ROOT = "/site";

const state = vi.hoisted(() => ({
  files: new Map<string, string>(),
  placeholders: new Map<string, string>(),
  details: new Map<string, unknown>(),
  remoteDetails: new Map<string, unknown>(),
  derived: new Map<string, unknown>(),
}));

async function invoke(command: string, args: Record<string, any> = {}): Promise<any> {
  if (command !== "write_text_file") throw new Error(`Unexpected command: ${command}`);
  state.files.set(args.path, args.content);
  return null;
}

vi.mock("@posto/ipc", () => ({
  invoke,
  mediaPlaceholder: async (path: string) => {
    const placeholder = state.placeholders.get(path);
    if (!placeholder) throw new Error("Could not decode the image");
    return placeholder;
  },
  readImageDetails: async (path: string) => {
    const details = state.details.get(path);
    if (!details) throw new Error("Could not read the image");
    return details;
  },
  readRemoteImageDetails: async (url: string) => {
    const details = state.remoteDetails.get(url);
    if (!details) throw new Error("Could not download the image");
    return details;
  },
  deriveRemoteMedia: async (request: any) => {
    const made = state.derived.get(request.url);
    if (!made) throw new Error("Could not reach storage");
    return made;
  },
}));

import type { MediaLibrary } from "@posto/core/site/config";
import {
  discoverImageLibraryAssets,
  type ImageLibraryAsset,
} from "@posto/core/project/mediaLibrary";
import { validateImageLibraryAssets } from "../../packages/editor/src/imageLibraryValidation";

interface Site {
  files: Record<string, string>;
  placeholders: Record<string, string>;
  details: Record<string, unknown>;
  remoteDetails: Record<string, unknown>;
  derived: Record<string, unknown>;
}

function load(site: Site) {
  const fill = (map: Map<string, unknown>, values: Record<string, unknown>, prefix = "") => {
    map.clear();
    for (const [key, value] of Object.entries(values)) map.set(prefix + key, value);
  };
  fill(state.files, site.files, `${ROOT}/`);
  fill(state.placeholders, site.placeholders, `${ROOT}/`);
  fill(state.details, site.details, `${ROOT}/`);
  fill(state.remoteDetails, site.remoteDetails);
  fill(state.derived, site.derived);
}

/** Every file afterwards, relative to the root. */
function snapshot() {
  const files: Record<string, string> = {};
  for (const path of [...state.files.keys()].sort()) {
    files[path.slice(ROOT.length + 1)] = state.files.get(path)!;
  }
  return files;
}

function libraryAssets(library: MediaLibrary): ImageLibraryAsset[] {
  const paths = [...state.files.keys()].filter((path) =>
    path.startsWith(`${ROOT}/${library.base}/`),
  );
  const isMetadata = (path: string) =>
    (library.metadataExtensions as string[]).includes(path.split(".").pop()!);
  const documents = paths
    .filter(isMetadata)
    .sort()
    .map((path) => ({ path, content: state.files.get(path)! }));
  return discoverImageLibraryAssets(library, ROOT, documents, paths);
}

const records: unknown[] = [];

const sizedCdn = {
  name: "cdn",
  label: "Media CDN",
  provider: "bunny",
  bucket: "site-media",
  prefix: "images",
  publicUrl: "https://media.example.com",
  images: { widths: [480, 1600, 3200], format: "webp", quality: 80 },
};

const validationLibrary = {
  collection: "shots",
  base: "src/media/shots",
  patterns: ["**/*.yml", "**/*.json"],
  metadataExtensions: ["yml", "json"],
  imageFieldPath: ["image"],
  fields: [
    { name: "image", type: "image" },
    {
      name: "taken_at",
      type: "date",
      options: { defaultFrom: { field: ["image"], value: "capture-date", locked: false } },
    },
    {
      name: "width",
      type: "number",
      options: { defaultFrom: { field: ["image"], value: "width", locked: true } },
    },
    {
      name: "height",
      type: "number",
      options: { defaultFrom: { field: ["image"], value: "height", locked: true } },
    },
    {
      name: "srcset",
      type: "string",
      options: { defaultFrom: { field: ["image"], value: "srcset", locked: true } },
    },
    {
      name: "placeholder",
      type: "string",
      options: { defaultFrom: { field: ["image"], value: "placeholder", locked: true } },
    },
  ],
};

async function validateCase(name: string, site: Site, sources: unknown[]) {
  load(site);
  const library = validationLibrary as MediaLibrary;
  const assets = libraryAssets(library);
  const result = await validateImageLibraryAssets({ library, assets, sources: sources as never });
  const config = { media: [], content: [] };
  const input = { library, assets, sources };
  const recorded = { site, config, groups: [], input, result, error: null, files: snapshot() };
  records.push({ name, kind: "validate", ...recorded });
}

test("records what validation writes", async () => {
  const shots = "src/media/shots";
  const photoUrl = "https://media.example.com/images/remote-1a2b3c4d.jpg";
  await validateCase(
    "validating entries fills fields from their images",
    {
      files: {
        [`${shots}/a.jpg`]: "IMAGE",
        [`${shots}/a.yml`]: "# A\nimage: ./a.jpg\nwidth: 10 # wrong\n",
        [`${shots}/b.jpg`]: "IMAGE",
        [`${shots}/b.yml`]:
          'image: ./b.jpg\ntaken_at: ""\nwidth: 1600\nheight: 900\nplaceholder: data:x\n',
        [`${shots}/c.jpg`]: "IMAGE",
        [`${shots}/c.json`]: '{\n  "image": "./c.jpg"\n}\n',
        [`${shots}/broken.jpg`]: "IMAGE",
        [`${shots}/broken.yml`]: "image: ./broken.jpg\n",
        [`${shots}/remote.yml`]: `image: ${photoUrl}\n`,
      },
      details: {
        [`${shots}/a.jpg`]: {
          captureDate: "2026-10-07T13:26:04",
          dimensions: { width: 1600, height: 900 },
        },
        [`${shots}/b.jpg`]: {
          captureDate: "2026-10-07T13:26:04",
          dimensions: { width: 1600, height: 900 },
        },
        [`${shots}/c.jpg`]: { captureDate: null, dimensions: { width: 640, height: 480 } },
      },
      placeholders: {
        [`${shots}/a.jpg`]: "data:image/webp;base64,QQ==",
        [`${shots}/b.jpg`]: "data:x",
        [`${shots}/c.jpg`]: "data:image/webp;base64,Qw==",
        [`${shots}/broken.jpg`]: "data:image/webp;base64,Qg==",
      },
      remoteDetails: {
        [photoUrl]: {
          captureDate: "2025-01-02T03:04:05",
          dimensions: { width: 4128, height: 6192 },
        },
      },
      derived: { [photoUrl]: { placeholder: "data:image/webp;base64,Ug==", uploaded: 2 } },
    },
    [sizedCdn],
  );

  expect(records.length).toBeGreaterThan(0);
  writeFileSync(out, `${JSON.stringify(records, null, 2)}\n`);
});
