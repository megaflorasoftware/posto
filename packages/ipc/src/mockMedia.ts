/**
 * Stands in for Rust's changes to media (posto_engine::mobile::media) in the
 * demo. The new address goes wherever the old one is, and there's never
 * anything to ask first.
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
  /** Moves a file, or a folder with all that's in it. */
  move(from: string, to: string): void;
}

const basename = (path: string) => path.slice(path.lastIndexOf("/") + 1);
const dirname = (path: string) => path.slice(0, path.lastIndexOf("/"));
const extension = (path: string) => path.slice(path.lastIndexOf(".") + 1);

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
  switch (command) {
    case "rename_media": {
      const path = args.path as string;
      move(root, [[path, `${dirname(path)}/${args.filename as string}`]], files);
      return null;
    }
    case "move_media":
      move(root, [...into(args.files), ...into(args.folders)], files);
      return null;
    case "save_library_image": {
      const { imagePath, metadataPath } = args.asset as ImageLibraryAsset;
      const metadata = args.metadata as Record<string, unknown>;
      const filename = args.filename as string | null;
      const format = extension(metadataPath) as "json" | "yaml" | "yml";
      files.write(metadataPath, serializeImageLibraryMetadata(metadata, format));
      if (!imagePath || filename === null || filename === basename(imagePath)) return null;
      const renamed = `${dirname(metadataPath)}/${filename.replace(/\.[^.]*$/, "")}.${format}`;
      move(root, [[imagePath, `${dirname(imagePath)}/${filename}`]], files);
      files.move(metadataPath, renamed);
      const image = [basename(imagePath), filename] as const;
      files.write(renamed, (files.read(renamed) ?? "").split(image[0]).join(image[1]));
      replace(root, moveEntries(root, library().base, [[metadataPath, renamed]]), files);
      return null;
    }
    case "move_library_images": {
      const entries = args.entries as string[];
      // An entry's image has its name, beside it.
      const images = entries.flatMap((entry) => {
        const stem = entry.slice(0, -extension(entry).length);
        const isImage = (path: string) => path.startsWith(stem) && path !== entry;
        return files.list(dirname(entry)).filter(isImage);
      });
      const inFolders = (args.folders as string[]).flatMap((folder) =>
        files
          .list(folder)
          .map((path): [string, string] => [
            path,
            `${args.destination as string}/${basename(folder)}${path.slice(folder.length)}`,
          ]),
      );
      move(root, [...into(images), ...into(entries), ...into(args.folders)], files);
      const moved = [...into(entries), ...inFolders];
      replace(root, moveEntries(root, library().base, moved), files);
      return null;
    }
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
