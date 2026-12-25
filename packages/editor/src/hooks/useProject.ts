import { useRef, useState } from "react";
import type { SiteListing } from "@posto/ipc";
import { EMPTY_PROJECT, listSite, loadProject, type LoadedProject } from "../project";

const NOTHING: SiteListing = { groups: [], sidebar: { nodes: [], collections: [] } };

/** The open site: what it is, its schemas and its files. */
export function useProject(onError: (message: string) => void) {
  const [loaded, setLoaded] = useState<LoadedProject | null>(null);
  const [{ groups, sidebar }, setListing] = useState(NOTHING);
  // Latest values for callbacks that outlive the render they were created in.
  const loadedRef = useRef<{ root: string; project: LoadedProject } | null>(null);
  const groupsRef = useRef(groups);
  const generation = useRef(0);
  const listings = useRef(0);

  function commit(next: SiteListing) {
    listings.current += 1;
    groupsRef.current = next.groups;
    setListing(next);
  }

  async function list(root: string, project: LoadedProject): Promise<SiteListing> {
    try {
      return await listSite(root, project.config);
    } catch (error) {
      onError(String(error));
      return NOTHING;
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
    commit(listed);
    return project;
  }

  /** Lists the files again with the schemas as they are. */
  async function refreshFiles(root: string) {
    const [current, listing] = [generation.current, ++listings.current];
    const listed = await list(root, loadedRef.current?.project ?? EMPTY_PROJECT);
    // The latest one has what changed in the meantime.
    if (current === generation.current && listing === listings.current) commit(listed);
  }

  function clear() {
    generation.current += 1;
    loadedRef.current = null;
    setLoaded(null);
    commit(NOTHING);
  }

  return {
    loaded,
    project: loaded ?? EMPTY_PROJECT,
    current: () => loadedRef.current?.project ?? EMPTY_PROJECT,
    groups,
    sidebar,
    groupsRef,
    load,
    refreshFiles,
    clear,
  };
}
