/**
 * Stands in for Rust's answers about a site (posto_engine::mobile) in the demo.
 * Its schemas and components are what Rust recorded for the demo site in
 * `demo-project.json`. What follows edits is only as smart as the demo needs:
 * a collection is a folder, and `.posto` changes what the app's own dialogs do.
 */
import { Document } from "yaml";
import {
  entryFilenamePattern,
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
  dataDocumentEntries,
  dataEntryValues,
  parseDataDocument,
} from "@posto/core/project/dataDocument";
import {
  EMPTY_PROJECT,
  type ComponentFields,
  type InsertableComponent,
  type LoadedProject,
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

function planEntry(
  folder: string,
  entry: ContentEntry | null,
  given: Json | null,
  files: MockFiles,
) {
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
  return { path, content: serializeFile({ doc, body: "", hadFrontmatter: true }) };
}

function renameTarget(root: string, config: PagesConfig, path: string, content: string) {
  const entry = config.content.find(({ name }) => name === owner(root, config, path));
  if (!entry?.filename || entry.fieldSchemas?.filename?.editBehavior === "manual") return null;
  const folder = path.slice(0, path.lastIndexOf("/") + 1);
  const values = parseFile(content).doc.toJS() as Json;
  const next = renamedFilename(entry.filename, entry, values, path.slice(folder.length));
  return next && folder + next;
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
      return (args.paths as string[]).map((path) => owner(root, config, path));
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
    case "plan_new_file": {
      const group = args.group as FileGroup;
      const entry = config.content.find(({ name }) => name === group.collection) ?? null;
      return planEntry(group.path, entry, null, files);
    }
    case "plan_new_entry": {
      const entry = config.content.find(({ name }) => name === args.collection);
      if (!entry) throw new Error(`${String(args.collection)} takes no new files`);
      return planEntry(`${root}/${entry.path}`, entry, args.values as Json, files);
    }
    case "rename_target":
      return renameTarget(root, config, args.path as string, args.content as string);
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
