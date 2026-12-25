import type { Diagnostic, Field, MediaEntry, PagesConfig } from "../pagescms/config";

// What Rust says about a site (crates/posto-engine/src/mobile.rs). Detection,
// schemas and each framework's rules live there; nothing here derives them.

export type ProjectType = "astro" | "eleventy" | "hugo" | "jekyll" | "generic";

export interface ProjectInfo {
  type: ProjectType;
  signals: string[];
  hasPostoDir: boolean;
  diagnostic?: string;
}

export interface ProjectCapabilities {
  derivesCollections: boolean;
  componentBlocks: boolean;
  /** The framework gives entries IDs that references store. */
  entryIds: boolean;
}

/** Folders of a collection, relative to the site. */
export interface CollectionFolder {
  /** The one all of its entries are in. */
  folder: string;
  /** The one a new entry goes to, or null when it takes none. */
  newEntries: string | null;
}

export interface LoadedProject {
  project: ProjectInfo;
  config: PagesConfig;
  /** Per collection with a folder, by name. */
  folders: Record<string, CollectionFolder>;
  /** What couldn't be read. The config lacks it then. */
  error: string | null;
  hasDerived: boolean;
  capabilities: ProjectCapabilities;
  staticFolder: MediaEntry | null;
  frontmatter: "yaml" | "toml" | "json" | "fenced-json";
  watch: { workspace: string[]; ignore: Array<{ path: string; except: string[] }> };
}

export interface ProjectCandidate extends ProjectInfo {
  dir: string;
}

export type WorkspaceDecision =
  | { kind: "open"; workDir: string; automatic: boolean }
  | { kind: "choose"; candidates: ProjectCandidate[] };

export interface RepositoryProjects {
  /** The repository's own folder first. */
  projects: ProjectCandidate[];
  decision: WorkspaceDecision;
}

/** What has to be read again after a file changed. */
export type InvalidationScope =
  | "derivedConfig"
  | "componentSchemas"
  | "mediaLibraries"
  | "dataDocuments"
  | "siteUrl"
  | "projectType"
  | "workspaceLayout";

export interface FileRoute {
  route: string;
  certain: boolean;
}

export interface ComponentRef {
  name: string;
  path: string;
  /** The name the file exports it by, when it isn't the default export. */
  export?: string;
}

/** A component that can be inserted, with the statement that imports it. */
export interface InsertableComponent extends ComponentRef {
  import: string;
}

export interface ComponentList {
  components: InsertableComponent[];
  directories: string[];
}

export interface ComponentFields {
  fields: Field[];
  diagnostics: Diagnostic[];
  slots?: string[];
  hasDefaultSlot?: boolean;
}

export interface PlannedFile {
  path: string;
  content: string;
}

/** A project before one is loaded. */
export const EMPTY_PROJECT: LoadedProject = {
  project: { type: "generic", signals: [], hasPostoDir: false },
  config: { media: [], content: [] },
  folders: {},
  error: null,
  hasDerived: false,
  capabilities: { derivesCollections: false, componentBlocks: false, entryIds: false },
  staticFolder: null,
  frontmatter: "yaml",
  watch: { workspace: [], ignore: [] },
};

/** Astro and other static-site generators commonly serve both `/post` and
 * `/post/`. Treat those spellings as the same page when syncing preview
 * navigation back to a source file. */
export function routesEqual(left: string, right: string): boolean {
  const normalized = (route: string) => (route === "/" ? route : route.replace(/\/+$/, ""));
  return normalized(left) === normalized(right);
}
