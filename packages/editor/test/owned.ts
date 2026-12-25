import type { SiteConfig } from "@posto/core/site/config";
import type { FileGroup } from "@posto/ipc";

/** File groups as Rust lists them for these tests' collections, which are
 * whole folders or data files: each file with its collection. */
export function owned(config: SiteConfig, root: string, groups: FileGroup[]): FileGroup[] {
  const owner = (path: string) =>
    config.content.find((entry) =>
      entry.dataFile
        ? path === `${root}/${entry.dataFile.path}`
        : path.startsWith(`${root}/${entry.path}/`),
    )?.name ?? null;
  return groups.map((group) => ({
    ...group,
    collection: owner(`${group.path}/new.md`),
    files: group.files.map((file) => ({ ...file, collection: owner(file.path) })),
  }));
}
