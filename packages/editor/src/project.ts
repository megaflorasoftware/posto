/**
 * The questions the apps ask Rust about a site. Each is one call for a whole
 * list or form, because a call takes a round trip and the interface is drawn
 * without waiting: ask when the answer can change, and keep it.
 */
import { invoke, type FileEntry, type FileGroup, type SiteListing } from "@posto/ipc";
import {
  namesInKey,
  type Collection,
  type Field,
  type FieldTemplateSchema,
  type SiteConfig,
} from "@posto/core/site/config";
import type { SelectValue } from "./formModel";
import { POSTO_COLLECTIONS_DIR } from "@posto/core/posto/config";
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
  type EditedFile,
  type LoadedProject,
  type Page,
  type ProjectType,
  type RenamedEntry,
  type RepositoryProjects,
  type SavedDataFile,
  type SavedFile,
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
    return { ...previous, error: loaded.error, notices: loaded.notices };
  }
  return loaded;
}

/** The site's files and the entries of its data files, each with the
 * collection it belongs to, and the sidebar that shows them. */
export function listSite(root: string, config: SiteConfig): Promise<SiteListing> {
  return invoke("list_site", { root, config });
}

/** Where a file belongs: one of the listed ones, or one that isn't. */
export async function placeOf(root: string, config: SiteConfig, path: string): Promise<EntryPlace> {
  const [place] = await invoke<EntryPlace[]>("match_files", { root, config, paths: [path] });
  return place;
}

export function collectionNamed(
  config: SiteConfig | null,
  name: string | null | undefined,
): Collection | null {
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
      project,
      config,
      paths,
    }),
  );
}

/** The form for a file with this content. Ask again when the content or the
 * collection changes from outside. */
export function formFields(input: {
  root: string;
  collection: Collection | null;
  path: string;
  content: string;
  dataEntry?: KnownEntry | null;
}): Promise<FormFields> {
  return invoke<FormFields>("form_fields", { ...input, dataEntry: input.dataEntry ?? null }).catch(
    (error: unknown) => ({ fields: [], error: String(error) }),
  );
}

/** Saves a file with `content`, which was made from `base`. What changed
 * elsewhere since stays, but the user's edit wins in the lines that both changed.
 * Resolves to what the file has now. */
export function saveFile(path: string, base: string, content: string): Promise<string> {
  return invoke("save_file", { path, base, content });
}

/** The same for a site whose files can be formatted. That's for {@link formatSavedFile}
 * afterwards. */
export function saveFormattedFile(
  path: string,
  base: EditedFile,
  content: string,
): Promise<SavedFile> {
  return invoke("save_formatted_file", { path, base: base.text, disk: base.disk, content });
}

/** Formats a file as the site has them, if it still has `disk`. Resolves to what it has
 * then, or null if it stays as it is. */
export function formatSavedFile(path: string, disk: string): Promise<string | null> {
  return invoke("format_saved_file", { path, disk });
}

/** Saves a data file with an edit of an entry. What changed elsewhere stays, but
 * the user's edit wins in the values that both changed. */
export function saveDataEntry(input: {
  path: string;
  /** The text that the content was made from, which has the entry. */
  base: string;
  /** What the file had for that, if it was formatted. */
  disk?: string;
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
  return invoke("page_of_file", { root, project, config, file });
}

/** The key of the file whose page is at `route`. */
export function fileOfPage(
  root: string,
  loaded: LoadedProject,
  route: string,
): Promise<string | null> {
  const { project, config } = loaded;
  return invoke("file_of_page", { root, project, config, route });
}

export function siteUrl(root: string, project: ProjectType): Promise<string | null> {
  return invoke("site_url", { root, project });
}

/** The files of the site that could be a collection's, before Rust says. */
function filesNear(root: string, collection: Collection, groups: FileGroup[]): FileEntry[] {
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
  collection: Collection;
  field: Field;
}): Promise<SelectValue[]> {
  const { root, project, collection, field } = input;
  return invoke("reference_options", {
    root,
    project: project.project,
    config: project.config,
    collection,
    field,
    files: filesNear(root, collection, input.groups),
  });
}

/** Creates the entry a reference field needs. `value` is what the field stores
 * for it. */
export function createReferencedEntry(input: {
  root: string;
  project: LoadedProject;
  collection: string;
  field: Field;
  values: Record<string, unknown>;
}): Promise<{ value: string; notices: string[] }> {
  const { project, config } = input.project;
  return invoke("create_referenced_entry", { ...input, project, config });
}

export function listComponents(
  root: string,
  loaded: Pick<LoadedProject, "project" | "config">,
  documentPath: string,
): Promise<InsertableComponent[]> {
  const { project, config } = loaded;
  return invoke("list_components", { root, project, config, documentPath });
}

/** The components a document's import statements name, by the names they have
 * in it. */
export function importedComponents(
  root: string,
  loaded: Pick<LoadedProject, "project" | "config">,
  documentPath: string,
  statements: string[],
): Promise<Record<string, ImportedComponent>> {
  if (statements.length === 0) return Promise.resolve({});
  const { project, config } = loaded;
  return invoke("imported_components", { root, project, config, documentPath, statements });
}

/** The editable props of several components, null where there's no schema. */
export function componentFields(
  loaded: Pick<LoadedProject, "project" | "config">,
  components: ComponentRef[],
): Promise<Array<ComponentFields | null>> {
  if (components.length === 0) return Promise.resolve([]);
  return invoke("component_fields", {
    project: loaded.project,
    config: loaded.config,
    components,
  });
}

/** "New file" in a sidebar folder or a data file. */
export function createFile(
  root: string,
  loaded: LoadedProject,
  folder: { path: string; label: string; dataCollection?: string | null },
): Promise<CreatedEntry> {
  const { project, config } = loaded;
  return invoke("create_file", {
    root,
    project,
    config,
    group: { ...folder, files: [] },
  });
}

/** Has a saved entry's name follow its fields, where a template says so. */
export function followFilenameTemplate(
  root: string,
  config: SiteConfig,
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
  return invoke("rename_entry", { root, project, config, path, filename });
}

/** Gives an entry the name that a template makes of its fields. */
export function regenerateFilename(
  root: string,
  loaded: LoadedProject,
  input: { path: string; content: string; template: string },
): Promise<RenamedEntry> {
  const { project, config } = loaded;
  return invoke("regenerate_filename", { root, project, config, ...input });
}

/** What deleting a file takes with it. */
export function entryDeletion(
  root: string,
  config: SiteConfig,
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

/** Rust writes `.posto` files. It keeps what it isn't asked to change, and
 * leaves alone a file it can't give back whole, which is an error. */
export function saveCollectionPreferences(
  root: string,
  collection: string,
  preferences: CollectionPreferences,
): Promise<void> {
  return invoke("save_collection_preferences", { root, collection, preferences });
}

/** `field` is the field's key: see `fieldKey`. */
export function saveFieldTemplate(
  root: string,
  collection: string,
  field: string,
  schema: FieldTemplateSchema | null,
): Promise<void> {
  return invoke("save_field_template", { root, collection, path: namesInKey(field), schema });
}

export function saveCollectionOrder(root: string, order: string[]): Promise<void> {
  return invoke("save_collection_order", { root, order });
}

/** Whether a field stores the ID the framework gives an entry. */
export function storesEntryId(field: Field, loaded: Pick<LoadedProject, "capabilities">): boolean {
  return field.options?.idScheme === "framework" && loaded.capabilities.entryIds;
}

export { EMPTY_PROJECT };
export type { CreatedEntry, EntryDeletion, EntryPlace, FormFields, LoadedProject, RenamedEntry };
