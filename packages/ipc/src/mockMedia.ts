/**
 * Stands in for what Rust does with media (posto_engine::mobile::media) in the
 * demo. The new address goes wherever the old one is, and only a delete can have
 * something to ask first.
 */
import {
  serializeImageLibraryMetadata,
  type ImageLibraryAsset,
} from "@posto/core/project/mediaLibrary";
import { pathEntryId } from "@posto/core/project/entryIds";
import type { SiteConfig } from "@posto/core/site/config";
import type { MockFiles } from "./mockProject";

export interface MockMediaFiles extends MockFiles {
  exists(path: string): boolean;
  /** Every folder in this one. */
  directories(path: string): string[];
  /** Moves a file, or a folder with all that's in it. */
  move(from: string, to: string): void;
}

const basename = (path: string) => path.slice(path.lastIndexOf("/") + 1);
const dirname = (path: string) => path.slice(0, path.lastIndexOf("/"));
const extension = (path: string) => path.slice(path.lastIndexOf(".") + 1);

const isText = (path: string) => /\.(mdx?|txt|astro|css|html|json|ya?ml|[cm]?[jt]s)$/.test(path);
const isImage = (path: string) => /\.(avif|gif|jpe?g|png|svg|webp)$/.test(path);

/** What a change did, as Rust says it. */
const changed = (moved: Array<[string, string]> = [], removed: string[] = []) => ({
  question: null,
  moved,
  removed,
  error: null,
});

function listMedia(directoryRoot: string, isStatic: boolean, files: MockMediaFiles) {
  const paths = files
    .list(directoryRoot)
    .filter((path) => (isStatic ? !isText(path) : isImage(path)));
  const shown = (directory: string) =>
    paths.some((path) => path.startsWith(`${directory}/`)) ||
    (isStatic && files.list(directory).length === 0);
  return {
    directoryRoot,
    files: paths.map((path) => ({ name: basename(path), path })),
    directories: files.directories(directoryRoot).filter(shown).sort(),
  };
}

/** Asks first when pages or other text would go with the folders. */
function remove(items: string[], folders: string[], agreed: string[], files: MockMediaFiles) {
  const others = folders.flatMap((folder) => files.list(folder)).filter(isText);
  const unknown = others.filter((path) => !agreed.includes(path));
  if (unknown.length > 0) {
    const count = items.length + folders.length;
    const title = count === 1 ? "Delete item?" : `Delete ${count} items?`;
    const message = `That includes files that aren't media: ${others.map(basename).join(", ")}.`;
    return { ...changed(), question: { title, message, files: others } };
  }
  for (const path of [...items, ...folders]) files.remove(path);
  return changed([], [...items, ...folders]);
}

function move(root: string, moves: Array<[string, string]>, files: MockMediaFiles): void {
  for (const [from, to] of moves) {
    if (from === to) throw new Error("One or more selected items are already in that folder.");
    if (files.exists(to)) throw new Error(`${basename(to)} already exists there.`);
  }
  for (const [from, to] of moves) files.move(from, to);
  const address = (path: string) => path.slice(root.length + 1).replace(/^public\//, "");
  replace(
    root,
    moves.map(([from, to]) => [address(from), address(to)]),
    files,
  );
}

function replace(root: string, texts: Array<[string, string]>, files: MockMediaFiles): void {
  for (const path of files.list(root)) {
    if (!/\.(mdx?|astro|css|ya?ml|json)$/.test(path)) continue;
    const before = files.read(path) ?? "";
    const after = texts.reduce((text, [from, to]) => text.split(from).join(to), before);
    if (after !== before) files.write(path, after);
  }
}

/** Gives entries that moved their new ID where the old one is. */
function moveEntries(root: string, library: string, moves: Array<[string, string]>) {
  const id = (path: string) => pathEntryId(path.slice(`${root}/${library}/`.length));
  return moves.map(([from, to]): [string, string] => [id(from), id(to)]);
}

/** The answer to a command about media, or undefined for other commands. */
export function mockMediaCommand(
  command: string,
  args: Record<string, unknown>,
  files: MockMediaFiles,
): unknown {
  const root = args.root as string;
  const config = args.config as SiteConfig;
  const library = () =>
    config.mediaLibraries!.find(({ collection }) => collection === args.library)!;
  const into = (paths: unknown) =>
    (paths as string[]).map((path): [string, string] => [
      path,
      `${args.destination as string}/${basename(path)}`,
    ]);
  // An entry's image has its name, beside it.
  const imagesOf = (entries: string[]) =>
    entries.flatMap((entry) => {
      const stem = entry.slice(0, -extension(entry).length);
      const isBeside = (path: string) => path.startsWith(stem) && path !== entry;
      return files.list(dirname(entry)).filter(isBeside);
    });
  switch (command) {
    case "list_media": {
      const folder = args.folder as string;
      const isStatic = (config.layout?.staticFolders ?? []).some(({ path }) => path === folder);
      return listMedia(folder ? `${root}/${folder}` : root, isStatic || folder === "media", files);
    }
    case "import_media": {
      const sources = (args.sources as string[]).filter((path) => !isText(path));
      if (sources.length === 0) throw new Error("Choose media files to import, not text.");
      const folder = [root, args.folder, args.directory].filter(Boolean).join("/");
      return sources.map((source) => {
        const path = `${folder}/${basename(source)}`;
        if (files.exists(path)) throw new Error(`File already exists: ${path}`);
        files.write(path, "[mock file]");
        return path;
      });
    }
    case "rename_media": {
      const path = args.path as string;
      const moved: Array<[string, string]> = [
        [path, `${dirname(path)}/${args.filename as string}`],
      ];
      move(root, moved, files);
      return changed(moved);
    }
    case "move_media": {
      const moved = [...into(args.files), ...into(args.folders)];
      move(root, moved, files);
      return changed(moved);
    }
    case "delete_media":
      return remove(
        args.files as string[],
        args.folders as string[],
        args.agreed as string[],
        files,
      );
    case "delete_library_images": {
      const entries = args.entries as string[];
      // The entries in a folder are its own text.
      const folders = args.folders as string[];
      const own = folders.flatMap((folder) => files.list(folder)).filter((p) => /\.ya?ml$/.test(p));
      const agreed = [...(args.agreed as string[]), ...own];
      return remove([...entries, ...imagesOf(entries)], folders, agreed, files);
    }
    case "save_library_image": {
      const { imagePath, metadataPath } = args.asset as ImageLibraryAsset;
      const metadata = args.metadata as Record<string, unknown>;
      const filename = args.filename as string | null;
      const format = extension(metadataPath) as "json" | "yaml" | "yml";
      files.write(metadataPath, serializeImageLibraryMetadata(metadata, format));
      if (!imagePath || filename === null || filename === basename(imagePath)) return changed();
      const renamed = `${dirname(metadataPath)}/${filename.replace(/\.[^.]*$/, "")}.${format}`;
      const image: [string, string] = [imagePath, `${dirname(imagePath)}/${filename}`];
      move(root, [image], files);
      files.move(metadataPath, renamed);
      const text = files.read(renamed) ?? "";
      files.write(renamed, text.split(basename(imagePath)).join(filename));
      replace(root, moveEntries(root, library().base, [[metadataPath, renamed]]), files);
      return changed([image, [metadataPath, renamed]]);
    }
    case "move_library_images": {
      const entries = args.entries as string[];
      const inFolders = (args.folders as string[]).flatMap((folder) =>
        files
          .list(folder)
          .map((path): [string, string] => [
            path,
            `${args.destination as string}/${basename(folder)}${path.slice(folder.length)}`,
          ]),
      );
      const moved = [...into(imagesOf(entries)), ...into(entries), ...into(args.folders)];
      move(root, moved, files);
      const ids = moveEntries(root, library().base, [...into(entries), ...inFolders]);
      replace(root, ids, files);
      return changed(moved);
    }
    // No field of the demo's library takes a value from its image.
    case "library_validation_needs":
      return { notApplicable: `${library().collection} has nothing to validate.`, sources: [] };
    case "validate_library_images":
      return { updated: [], unchanged: (args.entries as string[]).length, failed: [] };
    // The demo has no CDN.
    case "count_pending_media":
      return 0;
    case "plan_media_publish":
      return {
        uploads: [],
        writes: [],
        removals: [],
        deletes: [],
        blockers: [],
        uploadNotes: [],
        deleteNote: null,
        keptNotes: [],
      };
    default:
      return undefined;
  }
}
