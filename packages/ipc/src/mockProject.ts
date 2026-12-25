/**
 * Stands in for Rust's answers about a site (posto_engine::mobile) in the demo.
 * Its schemas and components are what Rust recorded for the demo site in
 * `demo-project.json`. What follows edits is only as smart as the demo needs:
 * a collection is a folder, and `.posto` changes what the app's own dialogs do.
 */
import { Document } from "yaml";
import {
  entryFilenamePattern,
  frontmatterFields,
  generateFilename,
  newEntryValues,
  plainDateField,
  renamedFilename,
  type ContentEntry,
  type Field,
  type FieldTemplateSchema,
  type PagesConfig,
} from "@posto/core/pagescms/config";
import { importInfo, resolveImportPath } from "@posto/core/mdx/mdx";
import { parseFile, serializeFile, setValue } from "@posto/core/pagescms/frontmatter";
import { pathEntryId } from "@posto/core/project/entryIds";
import {
  appendDataEntry,
  dataDocumentEntries,
  dataEntryValues,
  parseDataDocument,
  removeDataEntry,
  serializeDataDocument,
} from "@posto/core/project/dataDocument";
import {
  EMPTY_PROJECT,
  type ComponentFields,
  type CreatedEntry,
  type DataEntryRef,
  type EntryPlace,
  type FormFields,
  type InsertableComponent,
  type KnownEntry,
  type LoadedProject,
  type RenamedEntry,
  type SavedDataFile,
} from "@posto/core/project/project";
import recorded from "./demo-project.json";
import type { FileEntry, FileGroup } from "./index";

const ROOT = "/mock/site";
const answers = recorded as unknown as {
  project: LoadedProject;
  components: InsertableComponent[];
  componentFields: Record<string, ComponentFields>;
};

export interface MockFiles {
  read(path: string): string | null;
  list(dir: string): string[];
  groups(): FileGroup[];
  write(path: string, content: string): void;
  remove(path: string): void;
}

let project = answers.project;

/** Changes what Rust would say of the demo site, for a test. */
export function changeDemoProject(change: (current: LoadedProject) => LoadedProject): void {
  project = change(structuredClone(project));
}

/** Gives a component of the demo site the props Rust would read from it. */
export function defineDemoComponent(path: string, fields: Field[]): void {
  answers.componentFields[path] = { fields, diagnostics: [], slots: [], hasDefaultSlot: true };
}

type Json = Record<string, unknown>;

function json(source: string | null): Json {
  try {
    const value = JSON.parse(source ?? "") as unknown;
    return value && typeof value === "object" ? (value as Json) : {};
  } catch {
    return {};
  }
}

function withSettings(entry: ContentEntry, files: MockFiles): ContentEntry {
  const settings = json(files.read(`${ROOT}/.posto/collections/${entry.name}.json`));
  const next = { ...entry };
  if (typeof settings.displayName === "string") next.label = settings.displayName;
  for (const key of ["entryName", "sort", "pinned"] as const) {
    if (settings[key] !== undefined) Object.assign(next, { [key]: settings[key] });
  }
  const schemas = Object.entries((settings.fields ?? {}) as Record<string, Json | null>).flatMap(
    ([name, field]) =>
      field && (field.template || field.rows)
        ? [[name, { editBehavior: "manual", ...pickTemplate(field) }] as const]
        : [],
  );
  if (schemas.length > 0) next.fieldSchemas = Object.fromEntries(schemas);
  const filename = next.fieldSchemas?.filename?.template;
  if (filename) next.filename = filename;
  return next;
}

function pickTemplate({ template, editBehavior, rows }: Json): Partial<FieldTemplateSchema> {
  return JSON.parse(JSON.stringify({ template, editBehavior, rows })) as FieldTemplateSchema;
}

function loadProject(root: string, files: MockFiles): LoadedProject {
  if (root !== ROOT) {
    return { ...EMPTY_PROJECT, project: { ...EMPTY_PROJECT.project, type: "astro" } };
  }
  const index = json(files.read(`${ROOT}/.posto/index.json`));
  const order = ((index.collections as Json | undefined)?.order ?? []) as string[];
  const content = project.config.content.map((entry) => {
    const place = order.indexOf(entry.name);
    const placed = { ...entry, order: place < 0 ? undefined : place };
    return withSettings(placed, files);
  });
  return structuredClone({ ...project, config: { ...project.config, content } });
}

function owner(root: string, config: PagesConfig, path: string): string | null {
  const relative = path.slice(root.length + 1);
  const found = config.content.find((entry) => {
    if (entry.dataFile) return relative === entry.dataFile.path;
    return relative.startsWith(`${entry.path}/`) && /\.(md|mdx|markdown)$/.test(relative);
  });
  return found?.name ?? null;
}

/** No entry of the demo site is a folder. */
function placeOf(root: string, config: PagesConfig, path: string): EntryPlace {
  return { collection: owner(root, config, path), folder: null };
}

function dataGroup(root: string, entry: ContentEntry, files: MockFiles): FileGroup[] {
  if (!entry.dataFile) return [];
  const { format } = entry.dataFile;
  const path = `${root}/${entry.dataFile.path}`;
  const parsed = parseDataDocument(files.read(path) ?? "", format);
  if (parsed.error) return [];
  const entries = dataDocumentEntries(parsed).map((locator): FileEntry => {
    const values = dataEntryValues(parsed, locator) ?? {};
    const title = [values.title, values.name].find((value) => typeof value === "string");
    return {
      name: locator.id,
      path,
      key: `${path}#${entry.name}:${locator.path.join(".")}`,
      title: (title as string | undefined) ?? locator.id,
      frontmatter: {},
      dataEntry: { collection: entry.name, id: locator.id, path: locator.path, format },
      collection: entry.name,
    };
  });
  const label = entry.label ?? entry.name;
  return [{ label, path, kind: "data", dataCollection: entry.name, files: entries }];
}

function listSite(root: string, config: PagesConfig, files: MockFiles): FileGroup[] {
  const groups = files.groups().map((group) => ({
    ...group,
    collection: owner(root, config, `${group.path}/new.md`),
    files: group.files.map((file) => ({ ...file, collection: owner(root, config, file.path) })),
  }));
  return [...groups, ...config.content.flatMap((entry) => dataGroup(root, entry, files))];
}

function route(root: string, path: string, content: string) {
  const relative = path.slice(root.length + 1).replace(/\.[^./]+$/, "");
  const page = /^src\/pages\/(?:(.*)\/)?([^/]+)$/.exec(relative);
  if (page) {
    const parts = [page[1], page[2] === "index" ? null : page[2]].filter(Boolean);
    return { route: `/${parts.join("/")}`, certain: true };
  }
  const post = /^src\/(blog)\/(.+)$/.exec(relative);
  if (!post) return null;
  const slug = parseFile(content).doc.get("slug");
  return { route: `/${post[1]}/${typeof slug === "string" ? slug : post[2]}`, certain: false };
}

function inferField(name: string, value: unknown): Field {
  if (Array.isArray(value)) {
    const items = value.filter((v) => v !== null && v !== undefined && !Array.isArray(v));
    if (value.length > 0 && items.length === 0) {
      // Arrays of arrays (or all-null) have no editable item shape.
      return { name, type: "text", list: true };
    }
    const objects = items.filter(
      (v): v is Record<string, unknown> => typeof v === "object" && v !== null,
    );
    if (objects.length > 0) {
      // Union of keys across items, so sparse objects stay fully editable.
      const keys: string[] = [];
      for (const item of objects) {
        for (const key of Object.keys(item)) {
          if (!keys.includes(key)) keys.push(key);
        }
      }
      return {
        name,
        type: "object",
        list: true,
        fields: keys.map((key) => inferField(key, objects[0][key])),
      };
    }
    return { ...inferField(name, items[0]), list: true };
  }
  if (value !== null && typeof value === "object") {
    return {
      name,
      type: "object",
      fields: Object.entries(value).map(([key, child]) => inferField(key, child)),
    };
  }
  if (typeof value === "boolean") return { name, type: "boolean" };
  if (typeof value === "number") return { name, type: "number" };
  if (typeof value === "string" && value.includes("\n")) return { name, type: "text" };
  return { name, type: "string" };
}

/** A collection's fields are what they are here: none is a guess. */
function formFields(
  entry: ContentEntry | null,
  content: string,
  known: KnownEntry | null,
): FormFields {
  const dataEntry = known && findDataEntry(content, known.entry);
  const missing = known && !dataEntry ? gone(known.entry) : null;
  const declared = entry ? frontmatterFields(entry) : [];
  if (known || declared.length > 0) return { fields: declared, error: null, dataEntry, missing };
  const parsed = parseFile(content);
  const values = (parsed.doc.toJS() ?? {}) as Json;
  const fields = Object.entries(values).map(([name, value]) => inferField(name, value));
  return { fields, error: parsed.error ?? null };
}

/** The demo's entries all have an ID, so that is all that's compared. */
function findDataEntry(content: string, entry: DataEntryRef): DataEntryRef | null {
  const parsed = parseDataDocument(content, entry.format);
  const found = dataDocumentEntries(parsed).find((candidate) => candidate.id === entry.id);
  return found ? { ...entry, path: found.path } : null;
}

const gone = (entry: DataEntryRef) => `“${entry.id}” is no longer in the file as it was.`;

function saveDataEntry(args: Json, files: MockFiles): SavedDataFile {
  const content = args.content as string;
  const entry = args.entry as DataEntryRef;
  files.write(args.path as string, content);
  const dataEntry = findDataEntry(content, entry);
  const problem = dataEntry ? null : gone(entry);
  return { content, dataEntry, givenEntry: dataEntry, problem };
}

function createEntry(
  folder: string,
  entry: ContentEntry | null,
  given: Json | null,
  files: MockFiles,
): CreatedEntry {
  const pattern = entry ? entryFilenamePattern(entry) : "untitled.md";
  const values = given ?? (entry ? newEntryValues(pattern, entry) : { title: "Untitled" });
  const name = entry ? generateFilename(pattern, entry, values) : pattern;
  const [, stem, extension] = /^(.*?)(\.[^.]*)$/.exec(name) ?? ["", name, ""];
  let path = `${folder}/${name}`;
  for (let copy = 2; files.read(path) !== null; copy += 1) {
    path = `${folder}/${stem}-${copy}${extension}`;
  }
  const doc = new Document({});
  for (const [key, value] of Object.entries(values)) {
    const field = entry?.fields.find((candidate) => candidate.name === key);
    setValue(doc, [key], value, { dateField: plainDateField(field) });
  }
  files.write(path, serializeFile({ doc, body: "", hadFrontmatter: true }));
  return { path, dataEntry: null, notices: [] };
}

function createDataEntry(
  root: string,
  entry: ContentEntry,
  given: Json | null,
  files: MockFiles,
): CreatedEntry {
  const path = `${root}/${entry.dataFile!.path}`;
  const parsed = parseDataDocument(files.read(path) ?? "", entry.dataFile!.format);
  const taken = new Set(dataDocumentEntries(parsed).map((locator) => locator.id));
  const requested = [given?.id, given?.slug].find((id) => typeof id === "string" && id !== "");
  let id = (requested as string | undefined) ?? "untitled";
  if (requested && taken.has(id)) throw new Error(`An entry named ${id} already exists`);
  for (let copy = 2; taken.has(id); copy += 1) id = `untitled-${copy}`;
  if (!appendDataEntry(parsed, { id, ...(given ?? newEntryValues("", entry)) })) {
    throw new Error("Unsupported data document shape");
  }
  files.write(path, serializeDataDocument(parsed));
  const dataEntry = dataGroup(root, entry, files)[0]?.files.find((file) => file.name === id);
  return { path, dataEntry: dataEntry?.dataEntry ?? null, notices: [] };
}

function deleteEntry({ path, dataEntry }: FileEntry, files: MockFiles): void {
  if (!dataEntry) {
    files.remove(path);
    return;
  }
  const content = files.read(path) ?? "";
  const found = findDataEntry(content, dataEntry);
  if (!found) throw new Error(`${gone(dataEntry)} Nothing was deleted.`);
  const parsed = parseDataDocument(content, dataEntry.format);
  removeDataEntry(parsed, found);
  files.write(path, serializeDataDocument(parsed));
}

/** Gives the file at `from` another name, or says why not. */
function rename(
  root: string,
  config: PagesConfig,
  from: string,
  filename: string | null,
  files: MockFiles,
): RenamedEntry {
  const at = (path: string, problem: string | null): RenamedEntry => ({
    ...placeOf(root, config, path),
    path,
    problem,
  });
  const folder = from.slice(0, from.lastIndexOf("/") + 1);
  if (filename === null || folder + filename === from) return at(from, null);
  if (filename.includes("/")) return at(from, "A filename can't contain “/”.");
  const to = folder + filename;
  if (files.read(to) !== null) return at(from, `A file named ${filename} already exists.`);
  files.write(to, files.read(from) ?? "");
  files.remove(from);
  return at(to, null);
}

/** The name that a template makes of a file's fields. */
function templatedName(
  root: string,
  config: PagesConfig,
  path: string,
  content: string,
  template?: string,
): string | null {
  const entry = config.content.find(({ name }) => name === owner(root, config, path));
  if (!entry) return null;
  if (!template && entry.fieldSchemas?.filename?.editBehavior === "manual") return null;
  const pattern = template ?? entry.filename;
  const values = parseFile(content).doc.toJS() as Json;
  const current = path.slice(path.lastIndexOf("/") + 1);
  return pattern ? renamedFilename(pattern, entry, values, current) : null;
}

/** `source` with some keys set, and those without a value removed. */
function changed(source: string | null, keys: Json): string {
  return JSON.stringify({ ...json(source), ...keys }, null, 2) + "\n";
}

function componentSchema(path: string, files: MockFiles): ComponentFields | null {
  if (path in answers.componentFields) return answers.componentFields[path];
  if (files.read(path) === null) return null;
  return { fields: [], diagnostics: [], slots: [], hasDefaultSlot: true };
}

/** The answer to a command about the site, or undefined for other commands. */
export function mockProjectCommand(command: string, args: Json, files: MockFiles): unknown {
  const root = args.root as string;
  const config = args.config as PagesConfig;
  const source = args.source as string | null;
  switch (command) {
    case "repository_projects": {
      const found = { dir: root, type: "astro", signals: [], hasPostoDir: true };
      return { projects: [found], decision: { kind: "open", workDir: root, automatic: false } };
    }
    case "load_project":
      return loadProject(root, files);
    case "list_site":
      return listSite(root, config, files);
    case "match_files":
      return (args.paths as string[]).map((path) => placeOf(root, config, path));
    case "affected_by": {
      const has = (pattern: RegExp) => (args.paths as string[]).some((path) => pattern.test(path));
      const isData = config.content.some(
        ({ dataFile }) => dataFile && (args.paths as string[]).includes(`${root}/${dataFile.path}`),
      );
      return [
        ...(has(/\/\.posto\/|\/content\.config\.ts$/) ? ["derivedConfig"] : []),
        ...(has(/\/src\/components\//) ? ["componentSchemas"] : []),
        ...(has(/\/astro\.config\./) ? ["siteUrl"] : []),
        ...(isData ? ["dataDocuments"] : []),
      ];
    }
    case "page_of_file": {
      const [path] = (args.file as string).split("#");
      return route(root, path, files.read(path) ?? "");
    }
    case "file_of_page": {
      const all = files.groups().flatMap((group) => group.files);
      const found = all.find(
        ({ path }) => route(root, path, files.read(path) ?? "")?.route === args.route,
      );
      return found?.path ?? null;
    }
    case "site_url":
      return files.read(`${root}/astro.config.mjs`) === null ? null : "https://example.com/";
    case "reference_entries": {
      const { path: base } = args.collection as ContentEntry;
      return (args.files as Array<{ path: string; slug: string | null }>).map((file) => ({
        path: file.path,
        id: pathEntryId(file.path.slice(`${root}/${base}/`.length), file.slug),
      }));
    }
    case "list_components": {
      const paths = files.list(`${ROOT}/src/components`);
      const known = answers.components;
      const added = paths.filter((path) => !known.some((component) => component.path === path));
      return [
        ...known,
        ...added.map((path) => {
          const file = path.slice(path.lastIndexOf("/") + 1);
          const name = file.replace(/\..*$/, "");
          return { name, path, import: `import ${name} from '../components/${file}';` };
        }),
      ];
    }
    case "imported_components": {
      const imported = (args.statements as string[]).flatMap((statement) => {
        const { names, spec } = importInfo(statement);
        const path = spec && resolveImportPath(args.documentPath as string, spec);
        const schema = path ? componentSchema(path, files) : null;
        return path ? names.map((name) => [name, { path, schema }] as const) : [];
      });
      return Object.fromEntries(imported);
    }
    case "component_fields":
      return (args.components as Array<{ path: string }>).map(({ path }) =>
        componentSchema(path, files),
      );
    case "form_fields":
      return formFields(
        args.collection as ContentEntry | null,
        args.content as string,
        args.dataEntry as KnownEntry | null,
      );
    case "save_data_entry":
      return saveDataEntry(args, files);
    case "create_file": {
      const group = args.group as FileGroup;
      const wanted = group.dataCollection ?? group.collection;
      const entry = config.content.find(({ name }) => name === wanted) ?? null;
      if (entry?.dataFile) return createDataEntry(root, entry, null, files);
      return createEntry(group.path, entry, null, files);
    }
    case "create_entry": {
      const entry = config.content.find(({ name }) => name === args.collection);
      if (!entry) throw new Error(`${String(args.collection)} takes no new files`);
      if (entry.dataFile) return createDataEntry(root, entry, args.values as Json, files);
      return createEntry(`${root}/${entry.path}`, entry, args.values as Json, files);
    }
    case "rename_entry":
      return rename(root, config, args.path as string, args.filename as string, files);
    case "follow_filename_template":
    case "regenerate_filename": {
      const path = args.path as string;
      const template = args.template as string | undefined;
      const name = templatedName(root, config, path, args.content as string, template);
      return rename(root, config, path, name, files);
    }
    case "entry_deletion":
      return { folder: null, question: null };
    case "delete_entry":
      deleteEntry(args.file as FileEntry, files);
      return null;
    case "collection_preferences": {
      const { displayName, entryName, sort, pinned } = json(source);
      return { displayName, entryName, sort, pinned };
    }
    case "update_collection_preferences": {
      const cleared = {
        displayName: undefined,
        entryName: undefined,
        sort: undefined,
        pinned: undefined,
      };
      return changed(source, { ...cleared, ...(args.preferences as Json) });
    }
    case "update_field_template": {
      const fields = (json(source).fields ?? {}) as Record<string, Json | null>;
      const name = args.path as string;
      const field = { ...fields[name], template: undefined, editBehavior: undefined };
      const schema = (args.schema ?? {}) as Json;
      return changed(source, {
        fields: { ...fields, [name]: { ...field, rows: undefined, ...schema } },
      });
    }
    case "update_collection_order":
      return changed(source, { collections: { order: args.order } });
    default:
      return undefined;
  }
}
