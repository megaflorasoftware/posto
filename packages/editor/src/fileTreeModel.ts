import type { SiteLayout } from "@posto/core/media/layout";
import type { ContentEntry } from "@posto/core/pagescms/config";
import { expandEntryName } from "@posto/core/posto/config";
import type { FileEntry, FileGroup } from "@posto/ipc";

/** Static files are managed through the media library, not this text-file tree. */
export function canCreateFileInGroup(root: string, layout: SiteLayout, group: FileGroup): boolean {
  const normalized = (path: string) => path.replace(/\\/g, "/").replace(/\/+$/, "");
  return (
    group.kind !== "styles" &&
    !layout.staticFolders.some(
      ({ path }) => path !== "" && normalized(group.path) === `${normalized(root)}/${path}`,
    )
  );
}

/** A custom collection entry-label template wins; otherwise show the filename.
 * A collection that is one file goes by its own label. */
export function sidebarFileLabel(file: FileEntry, collection: ContentEntry | null): string {
  if (collection?.type === "file") return collection.label ?? collection.name;
  // An entry that only has a place in a list goes by what its values call it.
  const name = file.dataEntry?.identity?.positional ? (file.title ?? file.name) : file.name;
  if (!collection?.entryName) return name;
  return expandEntryName(collection.entryName, file.frontmatter) ?? name;
}
