/**
 * The repository's editable files as sidebar groups: folders, and the data
 * files that hold many entries. Rust lists them with the collection each
 * belongs to.
 */
import type { FileEntry, FileGroup, Sidebar } from "@posto/ipc";
import type { CreatedEntry } from "@posto/core/project/project";
import type { SiteConfig } from "@posto/core/site/config";
import { isMade } from "../../../../packages/editor/src/openEntry";
import { listSite } from "../../../../packages/editor/src/project";

export class FileGroups {
  groups: FileGroup[] = [];
  sidebar: Sidebar = { nodes: [], collections: [] };
  private refreshes = 0;

  get fileCount(): number {
    return this.groups.reduce((total, group) => total + group.files.length, 0);
  }

  async refresh(dir: string, config: SiteConfig): Promise<void> {
    const refresh = ++this.refreshes;
    const nothing = { groups: [], sidebar: { nodes: [], collections: [] } };
    let failure: { error: unknown } | null = null;
    const listing = await listSite(dir, config).catch((error: unknown) => {
      failure = { error };
      return nothing;
    });
    // The latest one has what changed in the meantime.
    if (refresh !== this.refreshes) return;
    this.groups = listing.groups;
    this.sidebar = listing.sidebar;
    if (failure) throw (failure as { error: unknown }).error;
  }

  /** An entry that was just made, once it's listed. */
  findEntry(made: CreatedEntry): FileEntry | undefined {
    const files = this.groups.flatMap((group) => group.files);
    return files.find((file) => isMade(file, made));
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
