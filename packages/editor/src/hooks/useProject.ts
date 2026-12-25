import { useRef, useState } from "react";
import type { FileGroup } from "@posto/ipc";
import { scalarFrontmatter } from "@posto/core/pagescms/frontmatterScalars";
import { EMPTY_PROJECT, listSite, loadProject, type LoadedProject } from "../project";

/** The open site: what it is, its schemas and its files. */
export function useProject(onError: (message: string) => void) {
  const [loaded, setLoaded] = useState<LoadedProject | null>(null);
  const [groups, setGroups] = useState<FileGroup[]>([]);
  // Latest values for callbacks that outlive the render they were created in.
  const loadedRef = useRef<{ root: string; project: LoadedProject } | null>(null);
  const groupsRef = useRef(groups);
  const generation = useRef(0);

  function commitGroups(next: FileGroup[]) {
    groupsRef.current = next;
    setGroups(next);
  }

  async function list(root: string, project: LoadedProject): Promise<FileGroup[]> {
    try {
      return await listSite(root, project.config);
    } catch (error) {
      onError(String(error));
      return [];
    }
  }

  /** Reads the project and its files again, and shows both at once. Null when
   * a later load overtook this one. */
  async function load(root: string): Promise<LoadedProject | null> {
    const current = ++generation.current;
    const previous = loadedRef.current?.root === root ? loadedRef.current.project : undefined;
    const project = await loadProject(root, previous);
    const listed = await list(root, project);
    if (current !== generation.current) return null;
    loadedRef.current = { root, project };
    setLoaded(project);
    commitGroups(listed);
    return project;
  }

  /** Lists the files again with the schemas as they are. */
  async function refreshFiles(root: string) {
    const current = generation.current;
    const listed = await list(root, loadedRef.current?.project ?? EMPTY_PROJECT);
    if (current === generation.current) commitGroups(listed);
  }

  function clear() {
    generation.current += 1;
    loadedRef.current = null;
    setLoaded(null);
    commitGroups([]);
  }

  /** Keeps a saved file's title and frontmatter current. */
  function updateSidebarTitle(path: string, content: string) {
    const frontmatter = /\.(md|mdx|markdown)$/i.test(path) ? scalarFrontmatter(content) : null;
    const title = frontmatter?.title ?? frontmatter?.name ?? null;
    commitGroups(
      groupsRef.current.map((group) =>
        group.kind !== "data" && group.files.some((file) => file.path === path)
          ? {
              ...group,
              files: group.files.map((file) =>
                file.path === path ? { ...file, title, frontmatter } : file,
              ),
            }
          : group,
      ),
    );
  }

  return {
    loaded,
    project: loaded ?? EMPTY_PROJECT,
    current: () => loadedRef.current?.project ?? EMPTY_PROJECT,
    groups,
    groupsRef,
    load,
    refreshFiles,
    clear,
    updateSidebarTitle,
  };
}
