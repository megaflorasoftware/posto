/**
 * The repository's editable files as sidebar groups: folders, and the data
 * files that hold many entries. Rust lists them with the collection each
 * belongs to.
 */
import type { FileGroup } from "@posto/ipc";
import type { PagesConfig } from "@posto/core/pagescms/config";
import { scalarFrontmatter } from "@posto/core/pagescms/frontmatterScalars";
import { listSite } from "../../../../packages/editor/src/project";

export class FileGroups {
  groups: FileGroup[] = [];

  get fileCount(): number {
    return this.groups.reduce((total, group) => total + group.files.length, 0);
  }

  async refresh(dir: string, config: PagesConfig): Promise<void> {
    try {
      this.groups = await listSite(dir, config);
    } catch (error) {
      this.groups = [];
      throw error;
    }
  }

  /** Keeps a saved file's sidebar title and frontmatter current. */
  updateTitle(path: string, content: string): void {
    const frontmatter = /\.(md|mdx|markdown)$/i.test(path) ? scalarFrontmatter(content) : null;
    const title = frontmatter?.title ?? frontmatter?.name ?? null;
    this.groups = this.groups.map((group) =>
      group.kind !== "data" && group.files.some((file) => file.path === path)
        ? {
            ...group,
            files: group.files.map((file) =>
              file.path === path ? { ...file, title, frontmatter } : file,
            ),
          }
        : group,
    );
  }

  /** An entry that was just made, once it's listed. */
  findEntry(dataCollection: string | null, made: { path: string; id: string | null }) {
    const files = this.groups
      .filter((group) => !dataCollection || group.dataCollection === dataCollection)
      .flatMap((group) => group.files);
    return files.find((file) =>
      made.id === null ? file.path === made.path : file.dataEntry?.id === made.id,
    );
  }

  find(key: string) {
    for (const group of this.groups) {
      const file = group.files.find((candidate) => (candidate.key ?? candidate.path) === key);
      if (file) return { group, file };
    }
    return null;
  }

  hasPath(path: string): boolean {
    return this.groups.some((group) => group.files.some((file) => file.path === path));
  }
}
