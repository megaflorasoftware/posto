// Golden fixtures for the media and publish port (crates/posto-engine): what
// the editor's media moves, renames, edit dialogs, validation and CDN publish
// plans write to a site. Writes crates/posto-engine/tests/golden/media.json.
//
// Regenerate from the repo root:
//
//   packages/editor/node_modules/.bin/vitest run --config scripts/golden/media.vitest.config.ts
//
// Each case starts from a small site held in memory at the virtual root
// `/site`, runs the real TypeScript against it with `@posto/ipc` answered by
// that memory (the same commands the app sends to the backend), and records
// the result and every file afterwards. The Rust test writes the same site
// to a temporary folder, runs the port, and compares.

import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test, vi } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));
const out = join(here, "..", "..", "crates", "posto-engine", "tests", "golden", "media.json");

const ROOT = "/site";
const SKIP_DIRS = ["node_modules", "_site", "dist", "build", "out", "target"];

const state = vi.hoisted(() => ({
  files: new Map<string, string>(),
  dirs: new Set<string>(),
  ignored: new Set<string>(),
  deletes: [] as Array<Record<string, unknown>>,
  inspections: new Map<string, unknown>(),
  placeholders: new Map<string, string>(),
  details: new Map<string, unknown>(),
  remoteDetails: new Map<string, unknown>(),
  derived: new Map<string, unknown>(),
  calls: [] as Array<{ command: string; args: unknown }>,
}));

function exists(path: string): boolean {
  if (state.files.has(path) || state.dirs.has(path)) return true;
  for (const file of state.files.keys()) if (file.startsWith(`${path}/`)) return true;
  for (const dir of state.dirs) if (dir.startsWith(`${path}/`)) return true;
  return false;
}

function visible(dir: string, path: string): boolean {
  const rest = path.slice(dir.length + 1).split("/");
  return rest.every((part, index) =>
    index === rest.length - 1
      ? !part.startsWith(".")
      : !part.startsWith(".") && !SKIP_DIRS.includes(part),
  );
}

function listFiles(dir: string, extensions: string[]) {
  return [...state.files.keys()]
    .filter((path) => path.startsWith(`${dir}/`) && visible(dir, path))
    .filter(
      (path) =>
        extensions.length === 0 ||
        extensions.includes(path.split("/").pop()!.split(".").pop()!.toLowerCase()),
    )
    .sort()
    .map((path) => ({ name: path.split("/").pop()!, path }));
}

function allDirectories(): Set<string> {
  const dirs = new Set(state.dirs);
  for (const file of state.files.keys()) {
    let dir = file.slice(0, file.lastIndexOf("/"));
    while (dir.length > ROOT.length) {
      dirs.add(dir);
      dir = dir.slice(0, dir.lastIndexOf("/"));
    }
  }
  return dirs;
}

function moveTree(from: string, to: string) {
  if (exists(to)) throw new Error(`Folder already exists: ${to}`);
  for (const [path, content] of [...state.files]) {
    if (path === from || path.startsWith(`${from}/`)) {
      state.files.delete(path);
      state.files.set(to + path.slice(from.length), content);
    }
  }
  for (const dir of [...state.dirs]) {
    if (dir === from || dir.startsWith(`${from}/`)) {
      state.dirs.delete(dir);
      state.dirs.add(to + dir.slice(from.length));
    }
  }
  state.dirs.add(to);
}

function moveFile(from: string, to: string) {
  if (!state.files.has(from)) throw new Error(`Invalid media file: ${from}`);
  if (exists(to)) throw new Error(`File already exists: ${to}`);
  const content = state.files.get(from)!;
  state.files.delete(from);
  state.files.set(to, content);
}

const base = (path: string) => path.slice(path.lastIndexOf("/") + 1);

async function invoke(command: string, args: Record<string, any> = {}): Promise<any> {
  state.calls.push({ command, args });
  switch (command) {
    case "read_text_file":
      if (!state.files.has(args.path)) throw new Error(`Failed to read ${args.path}`);
      return state.files.get(args.path);
    case "read_text_file_optional":
      return state.files.get(args.path) ?? null;
    case "write_text_file":
      state.files.set(args.path, args.content);
      return null;
    case "list_dir_files":
      if (!exists(args.dir)) throw new Error(`Not a directory: ${args.dir}`);
      return listFiles(args.dir, args.extensions);
    case "list_dir_files_optional":
      return exists(args.dir) ? listFiles(args.dir, args.extensions) : null;
    case "list_directories":
      return [...allDirectories()]
        .filter((dir) => dir.startsWith(`${args.dir}/`) && visible(args.dir, `${dir}/x`))
        .sort();
    case "path_exists":
      return exists(args.path);
    case "ignored_paths":
      return (args.paths as string[]).filter((path) => state.ignored.has(path));
    case "move_media_file":
      return moveFile(args.filePath, `${args.destinationDirectory}/${base(args.filePath)}`);
    case "move_media_directory":
    case "move_image_library_directory":
      return moveTree(
        args.directoryPath,
        `${args.destinationDirectory}/${base(args.directoryPath)}`,
      );
    case "move_image_library_asset":
      moveFile(args.imagePath, `${args.destinationDirectory}/${base(args.imagePath)}`);
      moveFile(args.metadataPath, `${args.destinationDirectory}/${base(args.metadataPath)}`);
      return null;
    case "rename_media_file":
      return moveFile(args.filePath, args.targetFilePath);
    case "rename_image_library_asset":
      moveFile(args.imagePath, args.targetImagePath);
      state.files.delete(args.metadataPath);
      state.files.set(args.targetMetadataPath, args.serializedMetadata);
      return null;
    case "delete_media_file":
      state.files.delete(args.filePath);
      return null;
    default:
      throw new Error(`Unexpected command: ${command}`);
  }
}

vi.mock("@posto/ipc", () => ({
  invoke,
  moveFileMediaItem: (request: any) =>
    invoke("move_media_file", {
      mediaRoot: request.mediaRoot,
      filePath: request.path,
      destinationDirectory: request.destinationDirectory,
    }),
  moveFileMediaDirectory: (request: any) =>
    invoke("move_media_directory", {
      mediaRoot: request.mediaRoot,
      directoryPath: request.path,
      destinationDirectory: request.destinationDirectory,
    }),
  renameFileMediaItem: (request: any) =>
    invoke("rename_media_file", {
      mediaRoot: request.mediaRoot,
      filePath: request.path,
      targetFilePath: request.targetPath,
    }),
  deleteFileMediaItem: (request: any) =>
    invoke("delete_media_file", { mediaRoot: request.mediaRoot, filePath: request.path }),
  inspectMediaFile: async (path: string) => {
    const inspection = state.inspections.get(path);
    if (!inspection) throw new Error("Could not read the image");
    return inspection;
  },
  mediaPlaceholder: async (path: string) => {
    const placeholder = state.placeholders.get(path);
    if (!placeholder) throw new Error("Could not decode the image");
    return placeholder;
  },
  pendingMediaDeletes: async () => state.deletes,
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

import type { MediaLibrary, PagesConfig } from "@posto/core/pagescms/config";
import {
  discoverImageLibraryAssets,
  serializeImageLibraryMetadata,
  type ImageLibraryAsset,
} from "@posto/core/project/mediaLibrary";
import { pathEntryId } from "@posto/core/project/entryIds";
import type { FileGroup } from "@posto/ipc";
import {
  applyImageLibraryReferenceUpdates,
  planImageLibraryReferenceUpdates,
  planMarkdownMediaReferenceUpdates,
} from "../../packages/editor/src/imageLibraryReferences";
import {
  markdownReferenceReplacements,
  moveFileMediaItems,
  moveImageLibraryItems,
} from "../../packages/editor/src/mediaMoves";
import { planCdnPublish, countPendingCdnMedia } from "../../packages/editor/src/cdnPublish/plan";
import { validateImageLibraryAssets } from "../../packages/editor/src/imageLibraryValidation";
import { editValueAtPath, metadataExtension } from "../../packages/editor/src/imageLibraryMetadata";
import { filePathDirname, normalizeFilePath } from "../../packages/editor/src/filePaths";
import { DEFAULT_LAYOUT } from "@posto/core/media/layout";
import { owned } from "../../packages/editor/test/owned";

interface Site {
  files: Record<string, string>;
  dirs?: string[];
  ignored?: string[];
  deletes?: Array<Record<string, unknown>>;
  inspections?: Record<string, unknown>;
  placeholders?: Record<string, string>;
  details?: Record<string, unknown>;
  remoteDetails?: Record<string, unknown>;
  derived?: Record<string, unknown>;
}

function load(site: Site) {
  state.files.clear();
  state.dirs.clear();
  state.ignored.clear();
  state.deletes = site.deletes ?? [];
  state.inspections.clear();
  state.placeholders.clear();
  state.details.clear();
  state.remoteDetails.clear();
  state.derived.clear();
  state.calls = [];
  for (const [path, content] of Object.entries(site.files))
    state.files.set(`${ROOT}/${path}`, content);
  for (const dir of site.dirs ?? []) state.dirs.add(`${ROOT}/${dir}`);
  for (const path of site.ignored ?? []) state.ignored.add(`${ROOT}/${path}`);
  for (const [path, value] of Object.entries(site.inspections ?? {}))
    state.inspections.set(`${ROOT}/${path}`, value);
  for (const [path, value] of Object.entries(site.placeholders ?? {}))
    state.placeholders.set(`${ROOT}/${path}`, value);
  for (const [path, value] of Object.entries(site.details ?? {}))
    state.details.set(`${ROOT}/${path}`, value);
  for (const [url, value] of Object.entries(site.remoteDetails ?? {}))
    state.remoteDetails.set(url, value);
  for (const [url, value] of Object.entries(site.derived ?? {})) state.derived.set(url, value);
}

/** Every file afterwards, relative to the root, and the folders without files. */
function snapshot() {
  const files: Record<string, string> = {};
  for (const path of [...state.files.keys()].sort()) {
    files[path.slice(ROOT.length + 1)] = state.files.get(path)!;
  }
  return files;
}

function groupsFor(paths: string[]): FileGroup[] {
  const byDir = new Map<string, string[]>();
  for (const path of paths) {
    const dir = path.slice(0, path.lastIndexOf("/"));
    byDir.set(dir, [...(byDir.get(dir) ?? []), path]);
  }
  return [...byDir].map(([dir, files]) => ({
    label: dir,
    path: `${ROOT}/${dir}`,
    files: files.map((path) => ({ name: path.split("/").pop()!, path: `${ROOT}/${path}` })),
  })) as FileGroup[];
}

function libraryAssets(library: MediaLibrary): ImageLibraryAsset[] {
  const libraryRoot = `${ROOT}/${library.base}`;
  const files = listFiles(libraryRoot, []);
  const documents = files
    .filter((file) =>
      (library.metadataExtensions as string[]).includes(file.name.split(".").pop()!.toLowerCase()),
    )
    .map((file) => ({ path: file.path, content: state.files.get(file.path)! }));
  return discoverImageLibraryAssets(
    library,
    ROOT,
    documents,
    files.map((file) => file.path),
  );
}

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

const records: unknown[] = [];

async function record(
  name: string,
  kind: string,
  site: Site,
  config: PagesConfig,
  documents: string[],
  input: Record<string, unknown>,
  run: (groups: FileGroup[]) => Promise<unknown>,
) {
  load(site);
  const groups = groupsFor(documents);
  let result: unknown = null;
  let error: string | null = null;
  try {
    result = await run(owned(config, ROOT, groups));
  } catch (caught) {
    error = errorText(caught);
  }
  records.push({ name, kind, site, config, groups, input, result, error, files: snapshot() });
}

// ---------------------------------------------------------------- the sites

const publicLibrary: MediaLibrary = {
  collection: "images",
  base: "public/images",
  patterns: ["**/*.{yml,yaml,json}"],
  metadataExtensions: ["yml", "yaml", "json"],
  imageFieldPath: ["image"],
  fields: [
    { name: "image", type: "image" },
    { name: "alt", type: "string" },
  ],
};

const postsEntry = {
  name: "posts",
  type: "collection",
  path: "src/content/posts",
  fields: [
    { name: "title", type: "string" },
    { name: "hero", type: "image" },
    { name: "related", type: "reference", options: { collection: "images" } },
    {
      name: "gallery",
      type: "object",
      list: true,
      fields: [
        { name: "src", type: "string" },
        { name: "caption", type: "string" },
      ],
    },
    { name: "body", type: "rich-text" },
  ],
};

const dataEntries = [
  {
    name: "team",
    type: "collection",
    path: "src/data/team.yml",
    dataFile: { path: "src/data/team.yml", format: "yaml" },
    fields: [
      { name: "photo", type: "image" },
      { name: "related", type: "reference", options: { collection: "images" } },
    ],
  },
  {
    name: "links",
    type: "collection",
    path: "src/data/links.json",
    dataFile: { path: "src/data/links.json", format: "json" },
    fields: [{ name: "image", type: "string" }],
  },
  {
    name: "places",
    type: "collection",
    path: "src/data/places.toml",
    dataFile: { path: "src/data/places.toml", format: "toml" },
    fields: [{ name: "hero", type: "image" }],
  },
];

const publicConfig = {
  media: [{ name: "images", input: "public/images", output: "/images" }],
  mediaLibraries: [publicLibrary],
  content: [postsEntry, ...dataEntries],
} as unknown as PagesConfig;

const publicSite: Site = {
  files: {
    "public/images/old/photo.jpg": "IMAGE photo",
    "public/images/old/photo.yml":
      "# The harbor\nimage: ./photo.jpg\nalt: Harbor at dawn # on cards\n",
    "public/images/old/boat.png": "IMAGE boat",
    "public/images/old/boat.json": '{\n  "image": "./boat.png",\n  "alt": "A [small] boat"\n}\n',
    "public/images/old/deeper/gull.jpg": "IMAGE gull",
    "public/images/old/deeper/gull.yaml": "image: ./gull.jpg\n",
    "public/images/archive/keep.jpg": "IMAGE keep",
    "public/images/archive/keep.yml": "image: ./keep.jpg\nalt: Keep\n",
    "src/content/posts/hello.md": [
      "---",
      "# Leading comment",
      "title: Hello   # trailing comment",
      "hero: /images/old/photo.jpg",
      "related: old/photo",
      "gallery:",
      "  - src: /images/old/boat.png",
      "    caption: Boat",
      "  - src: images/old/deeper/gull.jpg",
      "---",
      "Intro with ![Photo](/images/old/photo.jpg) inline.",
      "",
      "![Boat](images/old/boat.png?w=480#top)",
      "[Link to photo](/images/old/photo.jpg)",
      '<img src="/images/old/photo.jpg" alt="raw" />',
      "",
      "```md",
      "![Example](/images/old/photo.jpg)",
      "```",
      "~~~",
      "![Tilde](/images/old/photo.jpg)",
      "~~~",
      "![After](</images/old/deeper/gull.jpg>)",
      "",
    ].join("\n"),
    "src/content/posts/nested/deep/post.mdx": [
      "---",
      "title: Deep",
      "---",
      'import Figure from "../../../components/Figure.astro";',
      "",
      "![Gull](/images/old/deeper/gull.jpg)",
      '<Figure src="/images/old/photo.jpg" />',
      "",
    ].join("\n"),
    "src/content/posts/crlf.md":
      "---\r\ntitle: Windows\r\nhero: /images/old/photo.jpg\r\n---\r\n![P](/images/old/photo.jpg)\r\nLine two\r\n",
    "src/content/posts/crlf-body.md":
      "---\ntitle: Mixed\n---\r\n![P](/images/old/boat.png)\r\n![Q](/images/archive/keep.jpg)\r\n",
    "src/content/posts/notes.markdown": "![Old alt](/images/old/photo.jpg)\n",
    "src/content/posts/untouched.md":
      "---\ntitle:    'Spaced   out'\ntags: [a,   b]\n---\n![Other](/other.jpg)\n",
    "src/data/team.yml": [
      "# Team members",
      "- id: ana",
      "  photo: /images/old/photo.jpg # portrait",
      "  related: old/photo",
      "- id: ben",
      "  photo: /images/archive/keep.jpg",
      "",
    ].join("\n"),
    "src/data/links.json": JSON.stringify(
      { harbor: { image: "/images/old/photo.jpg" }, other: { image: "/images/x.jpg" } },
      null,
      2,
    ),
    "src/data/places.toml":
      '[harbor]\nhero = "/images/old/photo.jpg"\n\n[dock]\nhero = "/images/x.jpg"\n',
  },
};

const publicDocuments = [
  "src/content/posts/hello.md",
  "src/content/posts/nested/deep/post.mdx",
  "src/content/posts/crlf.md",
  "src/content/posts/crlf-body.md",
  "src/content/posts/notes.markdown",
  "src/content/posts/untouched.md",
  "src/data/team.yml",
  "src/data/links.json",
  "src/data/places.toml",
];

const photosLibrary: MediaLibrary = {
  collection: "photos",
  base: "src/content/photos",
  patterns: ["**/*.yaml", "!drafts/**"],
  metadataExtensions: ["yaml"],
  imageFieldPath: ["src"],
  fields: [
    { name: "src", type: "image" },
    { name: "alt", type: "string" },
  ],
};

const srcConfig = {
  media: [
    { name: "src", input: "src", output: "src", relative: true },
    { name: "default", input: "public", output: "/" },
  ],
  mediaLibraries: [photosLibrary],
  content: [
    {
      name: "posts",
      type: "collection",
      path: "src/content/posts",
      fields: [
        { name: "cover", type: "image" },
        { name: "photo", type: "reference", options: { collection: "photos" } },
        { name: "body", type: "rich-text" },
      ],
    },
  ],
} as unknown as PagesConfig;

const srcSite: Site = {
  files: {
    "src/content/photos/trips/harbor.jpg": "IMAGE harbor",
    "src/content/photos/trips/harbor.yaml": "src: ./harbor.jpg\nalt: Harbor # caption\n",
    "src/content/photos/trips/old/dock.jpg": "IMAGE dock",
    "src/content/photos/trips/old/dock.yaml": "src: ./dock.jpg\nalt: Dock\n",
    "src/content/photos/archive/.gitkeep": "",
    "src/content/posts/one.md":
      '---\ncover: ../photos/trips/harbor.jpg\nphoto: trips/harbor\n---\n![Harbor](../photos/trips/harbor.jpg)\n![Dock](../photos/trips/old/dock.jpg "title")\n',
    "src/content/posts/2026/nested/two.mdx":
      '---\ncover: ../../../photos/trips/old/dock.jpg\n---\n![Dock](../../../photos/trips/old/dock.jpg)\r\n<img src="../../../photos/trips/harbor.jpg" />\n',
    "src/content/posts/three.md": "![Rooted](/src/content/photos/trips/harbor.jpg)\n",
  },
};

const srcDocuments = [
  "src/content/posts/one.md",
  "src/content/posts/2026/nested/two.mdx",
  "src/content/posts/three.md",
];

// --------------------------------------------------------- reference plans

async function referenceCase(
  name: string,
  site: Site,
  config: PagesConfig,
  documents: string[],
  library: MediaLibrary,
  relocations: Array<Record<string, unknown>>,
) {
  await record(
    name,
    "references",
    site,
    config,
    documents,
    { library, relocations },
    async (groups) => {
      const plan = await planImageLibraryReferenceUpdates({
        root: ROOT,
        config,
        groups,
        library,
        relocations: relocations as never,
      });
      await applyImageLibraryReferenceUpdates(plan);
      return plan;
    },
  );
}

async function markdownReferenceCase(
  name: string,
  site: Site,
  documents: string[],
  replacements: Array<[string, string]>,
  relocations: Array<{ from: string; to: string }>,
  withRoot: boolean,
) {
  await record(
    name,
    "markdownReferences",
    site,
    { media: [], content: [] } as unknown as PagesConfig,
    documents,
    { replacements, relocations, withRoot },
    async (groups) => {
      const plan = await planMarkdownMediaReferenceUpdates({
        layout: DEFAULT_LAYOUT,
        groups,
        replacements: new Map(replacements),
        ...(withRoot ? { root: ROOT, relocations } : {}),
      });
      await applyImageLibraryReferenceUpdates(plan);
      return plan;
    },
  );
}

// ------------------------------------------------------------------ moves

async function moveFilesCase(
  name: string,
  site: Site,
  documents: string[],
  mediaRoot: string,
  moving: string[],
  movingDirectories: string[],
  destination: string,
) {
  load(site);
  const files = listFiles(`${ROOT}/${mediaRoot}`, []);
  const directories = [...allDirectories()]
    .filter((dir) => dir.startsWith(`${ROOT}/${mediaRoot}/`))
    .sort();
  const input = {
    mediaRoot: `${ROOT}/${mediaRoot}`,
    directories,
    files,
    movingFiles: files.filter((file) => moving.includes(file.path.slice(ROOT.length + 1))),
    movingDirectories: movingDirectories.map((dir) => `${ROOT}/${dir}`),
    destinationDirectory: `${ROOT}/${destination}`,
  };
  await record(
    name,
    "moveFiles",
    site,
    { media: [], content: [] } as never,
    documents,
    input,
    async (groups) => {
      await moveFileMediaItems({
        layout: DEFAULT_LAYOUT,
        root: ROOT,
        groups,
        ...input,
        onBeforeChange: async () => undefined,
      } as never);
      return null;
    },
  );
}

async function moveLibraryCase(
  name: string,
  site: Site,
  config: PagesConfig,
  documents: string[],
  library: MediaLibrary,
  moving: string[],
  movingDirectories: string[],
  destination: string,
) {
  load(site);
  const libraryRoot = `${ROOT}/${library.base}`;
  const assets = libraryAssets(library);
  const directories = [...allDirectories()]
    .filter((dir) => dir.startsWith(`${libraryRoot}/`))
    .sort();
  const input = {
    library,
    libraryRoot,
    directories,
    assets,
    movingAssets: assets.filter((asset) =>
      moving.includes(asset.metadataPath.slice(ROOT.length + 1)),
    ),
    movingDirectories: movingDirectories.map((dir) => `${ROOT}/${dir}`),
    destinationDirectory: `${ROOT}/${destination}`,
  };
  await record(name, "moveLibrary", site, config, documents, input, async (groups) => {
    await moveImageLibraryItems({
      root: ROOT,
      config,
      groups,
      ...input,
      onBeforeMove: async () => undefined,
    });
    return null;
  });
}

// ------------------------------------------- the edit dialogs' save actions

/** `FileMediaEditDialog`'s save, which can't run outside React: the same
 * calls in the same order. */
async function renameFileCase(
  name: string,
  site: Site,
  documents: string[],
  mediaRoot: string,
  file: string,
  filename: string,
) {
  const input = { mediaRoot: `${ROOT}/${mediaRoot}`, file: `${ROOT}/${file}`, filename };
  await record(
    name,
    "renameFile",
    site,
    { media: [], content: [] } as never,
    documents,
    input,
    async (groups) => {
      const sourcePath = normalizeFilePath(input.file);
      const targetPath = `${filePathDirname(sourcePath)}/${filename}`;
      const referencePlan = await planMarkdownMediaReferenceUpdates({
        layout: DEFAULT_LAYOUT,
        groups,
        root: ROOT,
        relocations: [{ from: sourcePath, to: targetPath }],
        replacements: markdownReferenceReplacements(
          ROOT,
          [{ from: sourcePath, to: targetPath }],
          DEFAULT_LAYOUT,
        ),
      });
      await invoke("rename_media_file", {
        mediaRoot: input.mediaRoot,
        filePath: sourcePath,
        targetFilePath: targetPath,
      });
      await applyImageLibraryReferenceUpdates(referencePlan);
      return referencePlan;
    },
  );
}

/** `ImageLibraryEditDialog`'s save: the same calls in the same order. */
async function editLibraryCase(
  name: string,
  site: Site,
  config: PagesConfig,
  documents: string[],
  library: MediaLibrary,
  metadataPath: string,
  edit: (metadata: Record<string, unknown>) => Record<string, unknown>,
  filename?: string,
) {
  load(site);
  const asset = libraryAssets(library).find(
    (candidate) => candidate.metadataPath === `${ROOT}/${metadataPath}`,
  )!;
  const metadata = edit(structuredClone(asset.metadata));
  const originalFilename =
    asset.imagePath?.split("/").pop() ?? asset.entryId.split("/").pop() ?? "";
  const nextFilename = filename ?? originalFilename;
  const input = { library, asset, metadata, filename: nextFilename };
  const metadataAlt = (values: Record<string, unknown>) =>
    Object.prototype.hasOwnProperty.call(values, "alt") && typeof values.alt === "string"
      ? (values.alt as string)
      : undefined;
  await record(name, "editLibrary", site, config, documents, input, async (groups) => {
    const libraryRoot = `${ROOT}/${library.base}`;
    const imageReference = asset.imagePath ?? asset.imageUrl;
    if (!asset.imagePath || nextFilename === originalFilename) {
      const serializedMetadata = serializeImageLibraryMetadata(
        metadata,
        metadataExtension(asset.metadataPath),
      );
      const nextAlt = metadataAlt(metadata);
      if (!imageReference || nextAlt === undefined) {
        await invoke("write_text_file", { path: asset.metadataPath, content: serializedMetadata });
        return null;
      }
      const referencePlan = await planImageLibraryReferenceUpdates({
        root: ROOT,
        config,
        groups,
        library,
        relocations: [
          {
            oldEntryId: asset.entryId,
            newEntryId: asset.entryId,
            oldImagePath: imageReference,
            newImagePath: imageReference,
            newAlt: nextAlt,
          },
        ],
      });
      await invoke("write_text_file", { path: asset.metadataPath, content: serializedMetadata });
      await applyImageLibraryReferenceUpdates(referencePlan);
      return referencePlan;
    }
    const imageDirectory = asset.imagePath.slice(0, asset.imagePath.lastIndexOf("/"));
    const metadataDirectory = asset.metadataPath.slice(0, asset.metadataPath.lastIndexOf("/"));
    const imageExtension = originalFilename.slice(originalFilename.lastIndexOf(".") + 1);
    const stem = nextFilename.slice(0, -(imageExtension.length + 1));
    const targetImagePath = `${imageDirectory}/${nextFilename}`;
    const targetMetadataPath = `${metadataDirectory}/${stem}.${metadataExtension(asset.metadataPath)}`;
    const nextMetadata = editValueAtPath(metadata, library.imageFieldPath, `./${nextFilename}`);
    const serializedMetadata = serializeImageLibraryMetadata(
      nextMetadata,
      metadataExtension(asset.metadataPath),
    );
    const referencePlan = await planImageLibraryReferenceUpdates({
      root: ROOT,
      config,
      groups,
      library,
      relocations: [
        {
          oldEntryId: asset.entryId,
          newEntryId: pathEntryId(targetMetadataPath.slice(libraryRoot.length + 1)),
          oldImagePath: asset.imagePath,
          newImagePath: targetImagePath,
          newAlt: metadataAlt(nextMetadata),
        },
      ],
    });
    await invoke("rename_image_library_asset", {
      libraryRoot,
      imagePath: asset.imagePath,
      metadataPath: asset.metadataPath,
      targetImagePath,
      targetMetadataPath,
      serializedMetadata,
    });
    await applyImageLibraryReferenceUpdates(referencePlan);
    return referencePlan;
  });
}

// ------------------------------------------------------------------- CDN

const cdn = {
  name: "cdn",
  label: "Media CDN",
  provider: "bunny",
  bucket: "site-media",
  prefix: "images",
  publicUrl: "https://media.example.com",
};
const sizedCdn = { ...cdn, images: { widths: [480, 1600, 3200], format: "webp", quality: 80 } };
const inspection = (overrides: Record<string, unknown> = {}) => ({
  sha256: "a1b2c3d4".repeat(8),
  size: 2048,
  contentType: "image/jpeg",
  dimensions: { width: 1600, height: 900 },
  ...overrides,
});
const locked = (value: string, isLocked = true) => ({
  defaultFrom: { field: ["src"], value, locked: isLocked },
});
const cdnLibrary = {
  collection: "photos",
  base: "src/data/photos",
  patterns: ["**/*.yaml", "**/*.json"],
  metadataExtensions: ["yaml", "json"],
  imageFieldPath: ["src"],
  mediaSource: "cdn",
  fields: [
    { name: "src", type: "image", required: true },
    { name: "alt", type: "string" },
    { name: "width", type: "number", options: locked("width", false) },
    { name: "height", type: "number", options: locked("height", false) },
    { name: "srcset", type: "string", options: locked("srcset") },
    { name: "placeholder", type: "string", options: locked("placeholder") },
  ],
};
const cdnPosts = (fields: unknown[] = [], path = "src/content/posts") => ({
  name: "posts",
  type: "collection",
  path,
  fields,
});

const ASTRO_LAYOUT = { ...DEFAULT_LAYOUT, sourceFolders: [{ path: "src" }] };

async function cdnCase(name: string, site: Site, config: PagesConfig, documents: string[]) {
  await record(name, "cdnPlan", site, config, documents, {}, async (groups) => {
    const plan = await planCdnPublish({
      root: ROOT,
      config: { ...config, layout: ASTRO_LAYOUT },
      groups,
    });
    const pending = await countPendingCdnMedia(ROOT, config);
    // Planning never writes.
    for (const call of state.calls) {
      expect([
        "ignored_paths",
        "list_dir_files_optional",
        "path_exists",
        "read_text_file",
        "read_text_file_optional",
      ]).toContain(call.command);
    }
    return { plan, pending };
  });
}

// ------------------------------------------------------------- validation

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
  const assets = libraryAssets(validationLibrary as MediaLibrary);
  const input = { library: validationLibrary, assets, sources };
  await record(name, "validate", site, { media: [], content: [] } as never, [], input, async () =>
    validateImageLibraryAssets({
      library: validationLibrary as MediaLibrary,
      assets,
      sources: sources as never,
    }),
  );
}

test("records media and publish writes", async () => {
  // Reference plans.
  await referenceCase(
    "public library entries move to another folder",
    publicSite,
    publicConfig,
    publicDocuments,
    publicLibrary,
    [
      {
        oldEntryId: "old/photo",
        newEntryId: "archive/photo",
        oldImagePath: `${ROOT}/public/images/old/photo.jpg`,
        newImagePath: `${ROOT}/public/images/archive/photo.jpg`,
        newAlt: "Harbor at dawn",
      },
      {
        oldEntryId: "old/boat",
        newEntryId: "archive/boat",
        oldImagePath: `${ROOT}/public/images/old/boat.png`,
        newImagePath: `${ROOT}/public/images/archive/boat.png`,
        newAlt: "A [small] boat",
      },
      {
        oldEntryId: "old/deeper/gull",
        newEntryId: "archive/deeper/gull",
        oldImagePath: `${ROOT}/public/images/old/deeper/gull.jpg`,
        newImagePath: `${ROOT}/public/images/archive/deeper/gull.jpg`,
      },
    ],
  );
  await referenceCase(
    "alt text changes reach Markdown and MDX images only",
    publicSite,
    publicConfig,
    publicDocuments,
    publicLibrary,
    [
      {
        oldEntryId: "old/photo",
        newEntryId: "old/photo",
        oldImagePath: `${ROOT}/public/images/old/photo.jpg`,
        newImagePath: `${ROOT}/public/images/old/photo.jpg`,
        newAlt: "New [alt]\nsecond line",
      },
    ],
  );
  await referenceCase(
    "relative library images follow at every depth",
    srcSite,
    srcConfig,
    srcDocuments,
    photosLibrary,
    [
      {
        oldEntryId: "trips/harbor",
        newEntryId: "archive/harbor",
        oldImagePath: `${ROOT}/src/content/photos/trips/harbor.jpg`,
        newImagePath: `${ROOT}/src/content/photos/archive/harbor.jpg`,
        newAlt: "Harbor",
      },
      {
        oldEntryId: "trips/old/dock",
        newEntryId: "archive/old/dock",
        oldImagePath: `${ROOT}/src/content/photos/trips/old/dock.jpg`,
        newImagePath: `${ROOT}/src/content/photos/archive/old/dock.jpg`,
      },
    ],
  );
  const cdnUrl = "https://media.example.com/images/harbor-1a2b3c4d.jpg";
  await referenceCase(
    "alt text of a CDN image follows its URL",
    {
      files: {
        "src/content/posts/a.md": `---\ntitle: A\n---\n![Old alt](${cdnUrl})\n![Other](${cdnUrl}?w=2)\n`,
        "src/content/posts/b.mdx": `![Old alt](${cdnUrl})\n`,
        "src/content/posts/c.markdown": `![Old alt](${cdnUrl})\n`,
      },
    },
    {
      media: [],
      mediaLibraries: [photosLibrary],
      content: [{ name: "posts", type: "collection", path: "src/content/posts", fields: [] }],
    } as never,
    ["src/content/posts/a.md", "src/content/posts/b.mdx", "src/content/posts/c.markdown"],
    photosLibrary,
    [
      {
        oldEntryId: "harbor",
        newEntryId: "harbor",
        oldImagePath: cdnUrl,
        newImagePath: cdnUrl,
        newAlt: "New alt",
      },
    ],
  );
  await referenceCase(
    "a file that can't be parsed stops the plan",
    {
      files: {
        ...publicSite.files,
        "src/content/posts/broken.md": "---\ntitle: [unclosed\n---\nBody\n",
      },
    },
    publicConfig,
    [...publicDocuments, "src/content/posts/broken.md"],
    publicLibrary,
    [
      {
        oldEntryId: "old/photo",
        newEntryId: "archive/photo",
        oldImagePath: `${ROOT}/public/images/old/photo.jpg`,
        newImagePath: `${ROOT}/public/images/archive/photo.jpg`,
      },
    ],
  );
  await markdownReferenceCase(
    "public media rewrites in md and mdx only",
    {
      files: {
        "posts/one.md":
          "![One](/images/old%20photo.jpg?size=2)\n[Download](/images/old%20photo.jpg)\n",
        "posts/two.mdx":
          "<audio controls src=\"images/old%20photo.jpg\"></audio>\n<a HREF='/images/old%20photo.jpg#t'>x</a>\n```md\n[Example](images/old%20photo.jpg)\n```\n",
        "posts/three.markdown": "![Three](/images/old%20photo.jpg)\n",
        "posts/none.md": "No media references\n",
      },
    },
    ["posts/one.md", "posts/two.mdx", "posts/three.markdown", "posts/none.md"],
    [
      ["/images/old%20photo.jpg", "/images/new%20photo.jpg"],
      ["images/old%20photo.jpg", "images/new%20photo.jpg"],
    ],
    [],
    false,
  );
  await markdownReferenceCase(
    "document-relative rewrites for media outside public",
    {
      files: {
        "src/content/posts/one.md": "![One](../../assets/old.jpg)\r\n",
        "src/content/posts/nested/two.mdx": '<img src="../../../assets/old.jpg" />\n',
        "src/content/posts/three.md": "---\ntitle: x\n---\n[file](../../assets/old.jpg)\n",
      },
    },
    ["src/content/posts/one.md", "src/content/posts/nested/two.mdx", "src/content/posts/three.md"],
    [],
    [{ from: `${ROOT}/src/assets/old.jpg`, to: `${ROOT}/src/assets/archive/new.jpg` }],
    true,
  );

  // Moves of public media.
  const fileSite: Site = {
    files: {
      "public/images/old photo.jpg": "IMAGE",
      "public/images/trip/a.png": "IMAGE a",
      "public/images/trip/deep/b.png": "IMAGE b",
      "public/images/archive/c.png": "IMAGE c",
      "public/docs/guide.pdf": "PDF",
      "src/content/posts/one.md":
        "---\ntitle: One\n---\n![Old](/images/old%20photo.jpg)\n[pdf](/docs/guide.pdf)\n![A](images/trip/a.png)\n",
      "src/content/posts/two.mdx":
        "<img src=\"/images/trip/deep/b.png\" />\r\n<video src='/images/trip/a.png'></video>\r\n",
    },
  };
  const fileDocs = ["src/content/posts/one.md", "src/content/posts/two.mdx"];
  await moveFilesCase(
    "public files and folders move together",
    fileSite,
    fileDocs,
    "public",
    ["public/images/old photo.jpg", "public/docs/guide.pdf"],
    ["public/images/trip"],
    "public/images/archive",
  );
  await moveFilesCase(
    "a file already in the destination",
    fileSite,
    fileDocs,
    "public",
    ["public/images/archive/c.png"],
    [],
    "public/images/archive",
  );
  await moveFilesCase(
    "a folder can't move into itself",
    fileSite,
    fileDocs,
    "public",
    [],
    ["public/images/trip"],
    "public/images/trip/deep",
  );
  await moveFilesCase(
    "a name taken in the destination",
    { files: { ...fileSite.files, "public/images/archive/a.png": "IMAGE other a" } },
    fileDocs,
    "public",
    ["public/images/trip/a.png"],
    [],
    "public/images/archive",
  );
  await moveFilesCase(
    "media outside public keeps relative references",
    {
      files: {
        "src/assets/old.jpg": "IMAGE",
        "src/assets/archive/.keep": "",
        "src/content/posts/one.md": "![One](../../assets/old.jpg)\n",
        "src/content/posts/nested/two.mdx": '<img src="../../../assets/old.jpg" />\r\n',
      },
    },
    ["src/content/posts/one.md", "src/content/posts/nested/two.mdx"],
    "src/assets",
    ["src/assets/old.jpg"],
    [],
    "src/assets/archive",
  );

  // Moves of library entries.
  await moveLibraryCase(
    "library entries and folders move together",
    publicSite,
    publicConfig,
    publicDocuments,
    publicLibrary,
    ["public/images/old/photo.yml"],
    ["public/images/old/deeper"],
    "public/images/archive",
  );
  await moveLibraryCase(
    "relative library entries move",
    srcSite,
    srcConfig,
    srcDocuments,
    photosLibrary,
    ["src/content/photos/trips/harbor.yaml"],
    ["src/content/photos/trips/old"],
    "src/content/photos/archive",
  );
  await moveLibraryCase(
    "a library entry already in the destination",
    publicSite,
    publicConfig,
    publicDocuments,
    publicLibrary,
    ["public/images/archive/keep.yml"],
    [],
    "public/images/archive",
  );
  await moveLibraryCase(
    "published images can't move",
    {
      files: {
        ...publicSite.files,
        "public/images/old/live.yml": `image: ${cdnUrl}\n`,
      },
    },
    publicConfig,
    publicDocuments,
    publicLibrary,
    [],
    ["public/images/old"],
    "public/images/archive",
  );

  // Edit dialogs.
  await renameFileCase(
    "renaming a public file rewrites its references",
    fileSite,
    fileDocs,
    "public",
    "public/images/old photo.jpg",
    "new photo.jpg",
  );
  await editLibraryCase(
    "changing alt text rewrites the entry and its images",
    publicSite,
    publicConfig,
    publicDocuments,
    publicLibrary,
    "public/images/old/photo.yml",
    (metadata) => ({ ...metadata, alt: "Boats [at] dawn" }),
  );
  await editLibraryCase(
    "renaming a JSON entry renames both files and its references",
    publicSite,
    publicConfig,
    publicDocuments,
    publicLibrary,
    "public/images/old/boat.json",
    (metadata) => metadata,
    "dinghy.png",
  );
  await editLibraryCase(
    "renaming a relative library image",
    srcSite,
    srcConfig,
    srcDocuments,
    photosLibrary,
    "src/content/photos/trips/harbor.yaml",
    (metadata) => ({ ...metadata, alt: "Renamed harbor" }),
    "port.jpg",
  );
  await editLibraryCase(
    "an entry without alt text only rewrites itself",
    publicSite,
    publicConfig,
    publicDocuments,
    publicLibrary,
    "public/images/old/deeper/gull.yaml",
    (metadata) => ({ ...metadata, caption: "Gull" }),
  );

  // CDN publish plans.
  const cdnSite: Site = {
    files: {
      "src/data/photos/trips/harbor.jpg": "IMAGE",
      "src/data/photos/trips/harbor.yaml":
        "# Taken at dawn\nsrc: ./harbor.jpg\nalt: Boats # shown on cards\n",
      "src/data/photos/trips/copy.yaml": "src: ./harbor.jpg\nalt: Copy\nwidth: 1200\n",
      "src/data/photos/dock.jpg": "IMAGE",
      "src/data/photos/dock.json": '{\n  "src": "./dock.jpg",\n  "alt": "Dock"\n}\n',
      "src/data/photos/live.yaml": "src: https://media.example.com/images/live-11111111.jpg\n",
      "src/data/photos/shared.yaml": "src: ../../assets/shared.jpg\n",
      "src/assets/shared.jpg": "IMAGE",
      "src/data/photos/kept.jpg": "IMAGE",
      "src/data/photos/kept.yaml": "src: ./kept.jpg\n",
      "src/styles/site.css": "body { background: url(kept.jpg); }\n",
      "cache/data-store.json": '{"src":"./dock.jpg"}',
      "src/data/photos/gone.jpg": "IMAGE",
      "src/data/photos/gone.yaml": "src: ./gone.jpg\n",
      "src/content/posts/hello.md": [
        "---",
        "title: Hello",
        "hero: ../../data/photos/trips/harbor.jpg",
        "---",
        "![Relative](../../data/photos/trips/harbor.jpg)",
        "![Rooted](/src/data/photos/trips/harbor.jpg)",
        "![Dotted](./../../data/photos/dock.jpg)",
        '<img src="../../data/photos/trips/harbor.jpg" />',
        "```md",
        "![Example](../../data/photos/trips/harbor.jpg)",
        "```",
        "",
      ].join("\n"),
      "src/content/posts/crlf.md":
        "---\r\nhero: ../../data/photos/dock.jpg\r\n---\r\n![Dock](../../data/photos/dock.jpg)\r\n",
      "src/content/posts/untouched.md":
        "---\ntitle:    'Spaced   out'\n---\n![Other](/other.jpg)\n",
      "src/data/team.json": JSON.stringify(
        [
          { id: "ana", photo: "/src/data/photos/trips/harbor.jpg" },
          { id: "ben", photo: "/x.jpg" },
        ],
        null,
        2,
      ),
    },
    ignored: ["cache/data-store.json"],
    inspections: {
      "src/data/photos/trips/harbor.jpg": inspection(),
      "src/data/photos/dock.jpg": inspection({ sha256: "0f0f0f0f".repeat(8), dimensions: null }),
      "src/assets/shared.jpg": inspection({
        sha256: "5e5e5e5e".repeat(8),
        contentType: "image/png",
      }),
      "src/data/photos/kept.jpg": inspection({
        sha256: "7a7a7a7a".repeat(8),
        dimensions: { width: 300, height: 200 },
      }),
    },
    placeholders: {
      "src/data/photos/trips/harbor.jpg": "data:image/webp;base64,UExBQ0VIT0xERVI=",
    },
    deletes: [
      {
        sourceName: "cdn",
        key: "images/old-1a2b3c4d.jpg",
        url: "https://media.example.com/images/old-1a2b3c4d.jpg",
      },
      {
        sourceName: "cdn",
        key: "images/live-11111111.jpg",
        url: "https://media.example.com/images/live-11111111.jpg",
      },
      {
        sourceName: "retired",
        key: "images/r.jpg",
        url: "https://retired.example.com/images/r.jpg",
      },
    ],
  };
  const cdnConfig = (overrides: Record<string, unknown> = {}) =>
    ({
      media: [
        { name: "src", input: "src", output: "src", relative: true },
        { name: "default", input: "public", output: "/" },
      ],
      content: [
        cdnPosts([
          { name: "title", type: "string" },
          { name: "hero", type: "image" },
        ]),
        {
          name: "team",
          type: "collection",
          path: "src/data/team.json",
          fields: [{ name: "photo", type: "image" }],
          dataFile: { path: "src/data/team.json", format: "json" },
        },
      ],
      mediaLibraries: [cdnLibrary],
      cdnSources: [sizedCdn],
      ...overrides,
    }) as unknown as PagesConfig;
  const cdnDocs = [
    "src/content/posts/hello.md",
    "src/content/posts/crlf.md",
    "src/content/posts/untouched.md",
    "src/data/team.json",
  ];
  await cdnCase("a library bound to a CDN source", cdnSite, cdnConfig(), cdnDocs);
  await cdnCase(
    "required dimensions that can't be read block",
    cdnSite,
    cdnConfig({
      mediaLibraries: [
        {
          ...cdnLibrary,
          fields: cdnLibrary.fields.map((field) =>
            field.name === "width" ? { ...field, required: true } : field,
          ),
        },
      ],
      cdnSources: [cdn],
    }),
    cdnDocs,
  );
  await cdnCase(
    "content that can't be parsed blocks",
    {
      ...cdnSite,
      files: {
        ...cdnSite.files,
        "src/content/posts/broken.md": "---\ntitle: [unclosed\n---\nBody\n",
      },
    },
    cdnConfig({ cdnSources: [cdn] }),
    [...cdnDocs, "src/content/posts/broken.md"],
  );
  await cdnCase(
    "a media folder named after the source",
    {
      files: {
        "public/uploads/used one.jpg": "IMAGE",
        "public/uploads/unused.jpg": "IMAGE",
        "public/uploads/deep/ünï.png": "IMAGE",
        "public/uploads/notes.txt": "not an image",
        "content/posts/hello.md":
          "---\ncover: /uploads/used%20one.jpg\n---\n![Used](/uploads/used%20one.jpg)\n[Deep](uploads/deep/%C3%BC%C3%B1%C3%AF.png)\n![Plain](/uploads/used one.jpg)\n",
      },
      inspections: {
        "public/uploads/used one.jpg": inspection(),
        "public/uploads/unused.jpg": inspection({ sha256: "b2b2b2b2".repeat(8) }),
        "public/uploads/deep/ünï.png": inspection({
          sha256: "c3c3c3c3".repeat(8),
          contentType: "image/png",
        }),
      },
    },
    {
      media: [{ name: "cdn", input: "public/uploads", output: "/uploads" }],
      content: [cdnPosts([{ name: "cover", type: "image" }], "content/posts")],
      mediaLibraries: [],
      cdnSources: [cdn],
    } as never,
    ["content/posts/hello.md"],
  );
  await cdnCase(
    "an annotated Astro image field",
    {
      files: {
        "src/content/posts/hello.md": "---\nhero: ./hero.jpg\nthumb: ./other.jpg\n---\nBody\n",
        "src/content/posts/hero.jpg": "IMAGE",
        "src/content/posts/other.jpg": "IMAGE",
        "src/content/posts/data.yml": "- id: a\n  hero: ./hero.jpg\n",
      },
      inspections: {
        "src/content/posts/hero.jpg": inspection(),
        "src/content/posts/other.jpg": inspection({ sha256: "99999999".repeat(8) }),
      },
    },
    {
      media: [{ name: "src", input: "src", output: "src", relative: true }],
      content: [
        cdnPosts([
          { name: "hero", type: "image", options: { mediaSource: "cdn" } },
          { name: "thumb", type: "image" },
        ]),
      ],
      mediaLibraries: [],
      cdnSources: [cdn],
    } as never,
    ["src/content/posts/hello.md"],
  );
  await cdnCase(
    "a content config naming a source Posto can't resolve",
    {
      files: { "src/content.config.ts": 'src: image().describe("value=posto.media.cdn")' },
    },
    { media: [], content: [], mediaLibraries: [], cdnSources: [cdn] } as never,
    [],
  );

  // Validation.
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
