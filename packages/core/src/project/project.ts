import type { Diagnostic, Field, SiteConfig } from "../site/config";

// What Rust says about a site (crates/posto-engine/src/mobile.rs). Detection,
// schemas and each framework's rules live there; nothing here derives them.

export type ProjectType =
  | "astro"
  | "eleventy"
  | "hugo"
  | "jekyll"
  | "zola"
  | "next"
  | "nuxt"
  | "sveltekit"
  | "tanstack-start"
  | "react-router"
  | "solid-start"
  | "vite"
  | "generic";

export interface ProjectInfo {
  type: ProjectType;
  /** Where its content comes from: the framework, and any content libraries. */
  sources: string[];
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

/** The template tags that Markdown files can have, kept as they are. */
export interface TemplateTags {
  /** How they begin. The rest is only text. */
  openings: string[];
  /** Those whose content isn't Markdown either. */
  verbatim: string[];
  /** Syntax that Posto doesn't know, as regular expressions: for the line that a
   * block starts with, whose first group is the line that ends it, and for what's
   * among text. */
  unknown?: { blocks: string[]; inline: string[] };
}

/** A mistake in the site's settings, or something of its schemas that Posto
 * can't use. */
export interface SiteNotice extends Diagnostic {
  /** Nothing in the site needs fixing for it, so it's for developer mode. */
  technical: boolean;
}

export interface LoadedProject {
  project: ProjectInfo;
  config: SiteConfig;
  /** Where new entries go, by collection, relative to the site. */
  newEntryFolders: Record<string, string>;
  /** What couldn't be read. The config lacks it then. */
  error: string | null;
  /** What to tell the user about the site. */
  notices: SiteNotice[];
  hasDerived: boolean;
  capabilities: ProjectCapabilities;
  frontmatter: "yaml" | "toml" | "json" | "fenced-json";
  /** Those with media, for people to browse. New files go in the first. */
  staticFolders: Array<{ path: string; label: string }>;
  templates: TemplateTags;
  /** Those of collections that have others, by name. */
  collectionTemplates?: Record<string, TemplateTags>;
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
  | "routes"
  | "projectType"
  | "workspaceLayout";

/** A page of the site. */
export interface Page {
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

/** A component that a document imports. */
export interface ImportedComponent {
  path: string;
  /** Null when there's no schema for it. */
  schema: ComponentFields | null;
}

export interface ComponentFields {
  fields: Field[];
  diagnostics: Diagnostic[];
  slots?: string[];
  hasDefaultSlot?: boolean;
}

/** The form for one file. */
export interface FormFields {
  /** They fit the file's values, and know what it inherits. */
  fields: Field[];
  /** Why the file can't be read. */
  error: string | null;
  /** The entry of a data file, as it is in the content. */
  dataEntry?: DataEntryRef | null;
  /** Why that can't be found. Nothing may be edited then. */
  missing?: string | null;
}

/** One of the entries of a data file. Others can move, change or remove it, so
 * only Rust says where it is, for each text of the file. */
export interface DataEntryRef {
  collection: string;
  id: string;
  path: (string | number)[];
  format: "json" | "yaml" | "toml";
  /** What tells it from the file's other entries. */
  identity?: {
    positional: boolean;
    id: string | null;
    content: string;
    shared: boolean;
    list: string;
  };
}

export interface KnownEntry {
  entry: DataEntryRef;
  /** The text that has it there. Null for one as it was listed or made. */
  text: string | null;
  /** The file only differs from that text by what was edited here. */
  edited: boolean;
}

/** A text that's edited, and what its file has for it, which can be formatted. */
export interface EditedFile {
  text: string;
  disk: string;
}

/** A file after an edit was saved. */
export interface SavedFile {
  /** What was saved, with changes from elsewhere if there were any. */
  content: string;
  /** What the file has for the content that was given: the same, unless the site
   * formats it. */
  disk: string;
}

/** A data file after an edit was saved. */
export interface SavedDataFile extends SavedFile {
  dataEntry: DataEntryRef | null;
  /** The entry in the content that was given. */
  givenEntry: DataEntryRef | null;
  /** Why the entry can't be found any more. */
  problem: string | null;
}

/** Where a file belongs. */
export interface EntryPlace {
  /** The collection it's in, by name. */
  collection: string | null;
  /** The folder that is all of the entry, which goes by its name. */
  folder: string | null;
}

export interface CreatedEntry {
  path: string;
  /** The entry in a data file. */
  dataEntry: DataEntryRef | null;
  /** What to tell the user about it. */
  notices: string[];
}

/** An entry after a rename. */
export interface RenamedEntry extends EntryPlace {
  /** Its file: the one from before, unless it was renamed. */
  path: string;
  /** What went wrong, for the user. */
  problem: string | null;
}

/** What deleting an entry takes with it. */
export interface EntryDeletion {
  /** The folder that goes, if that is all of the entry. */
  folder: string | null;
  /** What to ask first, if more goes than the entry's own file. */
  question: { title: string; message: string } | null;
}

/** A project before one is loaded. */
export const EMPTY_PROJECT: LoadedProject = {
  project: { type: "generic", sources: [], signals: [], hasPostoDir: false },
  config: { media: [], content: [] },
  newEntryFolders: {},
  error: null,
  notices: [],
  hasDerived: false,
  capabilities: { derivesCollections: false, componentBlocks: false, entryIds: false },
  frontmatter: "yaml",
  staticFolders: [{ path: "public", label: "public" }],
  templates: { openings: [], verbatim: [] },
  watch: { workspace: [], ignore: [] },
};
