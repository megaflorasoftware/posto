/** What a change to a site did with files and folders, which an open file in
 * them has to follow. */
export interface FileChanges {
  /** By their old and new paths. */
  moved: Array<[from: string, to: string]>;
  removed: string[];
}

const isAtOrBelow = (path: string, folder: string) =>
  path === folder || path.startsWith(`${folder}/`);

/** Where a file is afterwards. */
export function pathAfter(path: string, changes: FileChanges): string {
  const moved = changes.moved.find(([from]) => isAtOrBelow(path, from));
  return moved ? moved[1] + path.slice(moved[0].length) : path;
}

export function isRemoved(path: string, changes: FileChanges): boolean {
  return changes.removed.some((removed) => isAtOrBelow(path, removed));
}

/** Runs a change between the open file's saves, and has it follow. */
export type RunChange = <T extends FileChanges>(work: () => Promise<T>) => Promise<T>;
