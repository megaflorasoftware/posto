/**
 * The questions the apps ask Rust about a site. Each is one call for a whole
 * list or form, because a call takes a round trip and the interface is drawn
 * without waiting: ask when the answer can change, and keep it.
 */
import { invoke, type FileEntry, type FileGroup } from "@posto/ipc";
import type {
  ContentEntry,
  Field,
  FieldTemplateSchema,
  PagesConfig,
} from "@posto/core/pagescms/config";
import { applyCollectionPrefs } from "./collectionPrefs";
import {
  namesByTitle,
  referenceOptions,
  referenceTemplate,
  referenceValue,
  type SelectValue,
} from "./formModel";
import { POSTO_COLLECTIONS_DIR, POSTO_INDEX_PATH } from "@posto/core/posto/config";
import {
  EMPTY_PROJECT,
  type ComponentFields,
  type ComponentRef,
  type CreatedEntry,
  type DataEntryRef,
  type EntryDeletion,
  type EntryPlace,
  type FormFields,
  type ImportedComponent,
  type InsertableComponent,
  type InvalidationScope,
  type KnownEntry,
  type LoadedProject,
  type Page,
  type ProjectType,
  type RenamedEntry,
  type RepositoryProjects,
  type SavedDataFile,
} from "@posto/core/project/project";

export function repositoryProjects(root: string): Promise<RepositoryProjects> {
  return invoke("repository_projects", { root });
}

/** Detects the project at `root` and reads its schemas. When some of them
 * can't be read, the ones from `previous` stay in use, so an unreadable file
 * doesn't empty the sidebar. */
export async function loadProject(root: string, previous?: LoadedProject): Promise<LoadedProject> {
  const loaded = await invoke<LoadedProject>("load_project", { root });
  if (loaded.error && previous && previous.project.type === loaded.project.type) {
    return { ...previous, error: loaded.error };
  }
  return loaded;
}

/** The site's files and the entries of its data files, each with the
 * collection it belongs to. */
export function listSite(root: string, config: PagesConfig): Promise<FileGroup[]> {
  return invoke("list_site", { root, config });
}

/** Where a file belongs: one of the listed ones, or one that isn't. */
export async function placeOf(
  root: string,
  config: PagesConfig,
  path: string,
): Promise<EntryPlace> {
  const [place] = await invoke<EntryPlace[]>("match_files", { root, config, paths: [path] });
  return place;
}

export function collectionNamed(
  config: PagesConfig | null,
  name: string | null | undefined,
): ContentEntry | null {
  return (name && config?.content.find((entry) => entry.name === name)) || null;
}

export async function affectedBy(
  root: string,
  loaded: LoadedProject,
  paths: string[],
): Promise<Set<InvalidationScope>> {
  const { project, config } = loaded;
  return new Set(
    await invoke<InvalidationScope[]>("affected_by", {
      root,
      project: project.type,
      config,
      paths,
    }),
  );
}

/** The form for a file with this content. Ask again when the content or the
 * collection changes from outside. */
export function formFields(input: {
  root: string;
  collection: ContentEntry | null;
  path: string;
  content: string;
  dataEntry?: KnownEntry | null;
}): Promise<FormFields> {
  return invoke<FormFields>("form_fields", { ...input, dataEntry: input.dataEntry ?? null }).catch(
    (error: unknown) => ({ fields: [], error: String(error) }),
  );
}

/** Saves a data file with an edit of an entry. What changed elsewhere stays, but
 * the user's edit wins in the values that both changed. */
export function saveDataEntry(input: {
  path: string;
  /** The text that the content was made from, which has the entry. */
  base: string;
  content: string;
  entry: DataEntryRef;
}): Promise<SavedDataFile> {
  return invoke("save_data_entry", input);
}

/** The page a file makes, by the key it's listed with, if it makes one. */
export function pageOfFile(
  root: string,
  loaded: LoadedProject,
  file: string,
): Promise<Page | null> {
  const { project, config } = loaded;
  return invoke("page_of_file", { root, project: project.type, config, file });
}

/** The key of the file whose page is at `route`. */
export function fileOfPage(
  root: string,
  loaded: LoadedProject,
  route: string,
): Promise<string | null> {
  const { project, config } = loaded;
  return invoke("file_of_page", { root, project: project.type, config, route });
}

export function siteUrl(root: string, project: ProjectType): Promise<string | null> {
  return invoke("site_url", { root, project });
}

export interface ReferenceEntry {
  path: string;
  /** The ID the framework gives it, where it gives one. */
  id: string | null;
}

/** The files among `files` that a reference to `collection` can name. */
export function referenceEntries(
  root: string,
  project: ProjectType,
  collection: ContentEntry,
  files: FileEntry[],
): Promise<ReferenceEntry[]> {
  return invoke("reference_entries", {
    root,
    project,
    collection,
    files: files.map((file) => ({ path: file.path, slug: file.frontmatter?.slug ?? null })),
  });
}

/** The files of the site that could be a collection's, before Rust says. */
function filesNear(root: string, collection: ContentEntry, groups: FileGroup[]): FileEntry[] {
  if (collection.dataFile) {
    return groups.find((group) => group.dataCollection === collection.name)?.files ?? [];
  }
  const folder = `${root}/${collection.path}`.replace(/\/+$/, "");
  return groups
    .filter((group) => !group.dataCollection && group.kind !== "styles")
    .flatMap((group) => group.files.filter((file) => file.path.startsWith(`${folder}/`)));
}

/** What a reference field offers: the entries of its collection, labeled and
 * in the order the sidebar has them. */
export async function referenceChoices(input: {
  root: string;
  project: LoadedProject;
  groups: FileGroup[];
  collection: ContentEntry;
  field: Field;
}): Promise<SelectValue[]> {
  const { root, project, collection, field } = input;
  const files = filesNear(root, collection, input.groups);
  const entries =
    collection.dataFile || files.length === 0
      ? []
      : await referenceEntries(root, project.project.type, collection, files);
  return referenceOptions({ files: applyCollectionPrefs(files, collection), field, root, entries });
}

/** Creates the entry a reference field needs. `value` is what the field stores
 * for it. */
export async function createReferencedEntry(input: {
  root: string;
  project: LoadedProject;
  collection: ContentEntry;
  field: Field | null;
  values: Record<string, unknown>;
}): Promise<{ value: string; notices: string[] }> {
  const { root, project, collection, field, values } = input;
  const template = typeof field?.options?.value === "string" ? field.options.value : null;
  const byId = field?.options?.idScheme === "framework";
  if (collection.dataFile?.positional && (byId || !namesByTitle(template))) {
    throw new Error(`Entries of ${collection.label ?? collection.name} have no ID to refer to.`);
  }
  const created = await createEntry(root, project, collection.name, values);
  const scalars = Object.entries(values).flatMap(([key, value]) =>
    ["string", "number", "boolean"].includes(typeof value) ? [[key, String(value)]] : [],
  );
  const frontmatter = Object.fromEntries(scalars) as Record<string, string>;
  const file: FileEntry = {
    name: created.path.slice(created.path.lastIndexOf("/") + 1),
    path: created.path,
    title: frontmatter.title ?? frontmatter.name ?? null,
    frontmatter,
  };
  if (created.dataEntry) {
    const { id } = created.dataEntry;
    const value =
      byId || !template
        ? id
        : referenceTemplate(template, root, { ...file, name: id, dataEntry: created.dataEntry });
    return { value, notices: created.notices };
  }
  const [entry] = byId
    ? await referenceEntries(root, project.project.type, collection, [file])
    : [];
  const value = referenceValue({ id: entry?.id ?? null, template, root, file });
  return { value, notices: created.notices };
}

export function listComponents(
  root: string,
  project: ProjectType,
  documentPath: string,
): Promise<InsertableComponent[]> {
  return invoke("list_components", { root, project, documentPath });
}

/** The components a document's import statements name, by the names they have
 * in it. */
export function importedComponents(
  loaded: Pick<LoadedProject, "project" | "config">,
  documentPath: string,
  statements: string[],
): Promise<Record<string, ImportedComponent>> {
  if (statements.length === 0) return Promise.resolve({});
  const { project, config } = loaded;
  return invoke("imported_components", { project: project.type, config, documentPath, statements });
}

/** The editable props of several components, null where there's no schema. */
export function componentFields(
  loaded: Pick<LoadedProject, "project" | "config">,
  components: ComponentRef[],
): Promise<Array<ComponentFields | null>> {
  if (components.length === 0) return Promise.resolve([]);
  return invoke("component_fields", {
    project: loaded.project.type,
    config: loaded.config,
    components,
  });
}

/** "New file" in a sidebar folder or a data file. */
export function createFile(
  root: string,
  loaded: LoadedProject,
  group: FileGroup,
): Promise<CreatedEntry> {
  const { project, config } = loaded;
  return invoke("create_file", { root, project: project.type, config, group });
}

/** A new entry of a collection with the values the user gave it. */
function createEntry(
  root: string,
  loaded: LoadedProject,
  collection: string,
  values: Record<string, unknown>,
): Promise<CreatedEntry> {
  const { project, config } = loaded;
  return invoke("create_entry", { root, project: project.type, config, collection, values });
}

/** Has a saved entry's name follow its fields, where a template says so. */
export function followFilenameTemplate(
  root: string,
  config: PagesConfig,
  path: string,
  content: string,
): Promise<RenamedEntry> {
  return invoke("follow_filename_template", { root, config, path, content });
}

/** Gives an entry the name the user typed. All of it moves: its folder, if it
 * has one of its own, and its translations. */
export function renameEntry(
  root: string,
  loaded: LoadedProject,
  path: string,
  filename: string,
): Promise<RenamedEntry> {
  const { project, config } = loaded;
  return invoke("rename_entry", { root, project: project.type, config, path, filename });
}

/** Gives an entry the name that a template makes of its fields. */
export function regenerateFilename(
  root: string,
  loaded: LoadedProject,
  input: { path: string; content: string; template: string },
): Promise<RenamedEntry> {
  const { project, config } = loaded;
  return invoke("regenerate_filename", { root, project: project.type, config, ...input });
}

/** What deleting a file takes with it. */
export function entryDeletion(
  root: string,
  config: PagesConfig,
  file: FileEntry,
): Promise<EntryDeletion> {
  return invoke("entry_deletion", { root, config, file });
}

/** Deletes a file, with the folder that `entryDeletion` said goes too, or an
 * entry of a data file. */
export function deleteEntry(file: FileEntry, folder: string | null): Promise<void> {
  return invoke("delete_entry", { file, folder });
}

/** The settings of a collection that its dialog edits. */
export interface CollectionPreferences {
  displayName?: string;
  entryName?: string;
  sort?: { by: string; direction: "asc" | "desc" };
  pinned?: string[];
}

export function collectionSettingsPath(root: string, collection: string): string {
  return `${root}/${POSTO_COLLECTIONS_DIR}/${collection}.json`;
}

/** Rewrites a `.posto` file. Rust keeps what it isn't asked to change. */
async function rewrite(
  path: string,
  command: string,
  args: Record<string, unknown>,
): Promise<void> {
  const source = await invoke<string | null>("read_text_file_optional", { path });
  const content = await invoke<string>(command, { source, ...args });
  await invoke("write_text_file", { path, content });
}

/** What the collection's `.posto` file sets, without what the site's own
 * schemas say. */
export async function loadCollectionPreferences(
  root: string,
  collection: string,
): Promise<CollectionPreferences> {
  const path = collectionSettingsPath(root, collection);
  const source = await invoke<string | null>("read_text_file_optional", { path });
  return source === null ? {} : invoke("collection_preferences", { source });
}

export function saveCollectionPreferences(
  root: string,
  collection: string,
  preferences: CollectionPreferences,
): Promise<void> {
  const path = collectionSettingsPath(root, collection);
  return rewrite(path, "update_collection_preferences", { preferences });
}

export function saveFieldTemplate(
  root: string,
  collection: string,
  field: string,
  schema: FieldTemplateSchema | null,
): Promise<void> {
  const path = collectionSettingsPath(root, collection);
  return rewrite(path, "update_field_template", { path: field, schema });
}

export function saveCollectionOrder(root: string, order: string[]): Promise<void> {
  return rewrite(`${root}/${POSTO_INDEX_PATH}`, "update_collection_order", { order });
}

/** Whether a field stores the ID the framework gives an entry. */
export function storesEntryId(field: Field, loaded: Pick<LoadedProject, "capabilities">): boolean {
  return field.options?.idScheme === "framework" && loaded.capabilities.entryIds;
}

export { EMPTY_PROJECT };
export type { CreatedEntry, EntryDeletion, EntryPlace, FormFields, LoadedProject, RenamedEntry };
