import { fieldApplies, UNSUPPORTED, type Field } from "@posto/core/pagescms/config";
import type { ParsedFile, ValuePath } from "@posto/core/pagescms/frontmatter";
import { valueError } from "@posto/core/pagescms/validate";
import type { FileEntry } from "@posto/ipc";
import { basename } from "./entryNames";
import type { ReferenceEntry } from "./project";

/** Schema field a frontmatter path lands on; numeric list indices stay on
 * the list's own field definition. Null for paths the schema doesn't know. */
export function fieldAt(fields: Field[], path: ValuePath): Field | null {
  let scope = fields;
  let found: Field | null = null;
  for (const key of path) {
    if (typeof key === "number") continue;
    found = scope.find((f) => f.name === key) ?? null;
    if (!found) return null;
    scope = found.fields ?? [];
  }
  return found;
}

export function plainValues(parsed: ParsedFile): Record<string, unknown> {
  const js = parsed.doc.toJS();
  return js && typeof js === "object" && !Array.isArray(js) ? (js as Record<string, unknown>) : {};
}

/** `fieldAt` for the values a form holds, which decide between the branches of
 * a union: two of them may have a field of the same name. */
export function fieldFor(
  fields: Field[],
  values: Record<string, unknown>,
  path: ValuePath,
): Field | null {
  let scope = fields;
  let found: Field | null = null;
  let value: unknown = values;
  for (const key of path) {
    if (typeof key !== "number") {
      const record = (value && typeof value === "object" ? value : {}) as Record<string, unknown>;
      found = scope.find((f) => f.name === key && fieldApplies(f, record)) ?? null;
      if (!found) return null;
      scope = found.fields ?? [];
    }
    value =
      value && typeof value === "object"
        ? (value as Record<string | number, unknown>)[key]
        : undefined;
  }
  return found;
}

export function asString(value: unknown): string {
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean" || typeof value === "bigint")
    return String(value);
  return "";
}

/** What a required field holds while it's empty, if anything empty is valid. */
function emptyValue(field: Field): unknown {
  if (field.options?.emptyAsNull === true) return null;
  if (field.list) return typeof field.list === "object" && field.list.min ? undefined : [];
  const empty: Record<string, unknown> = { string: "", text: "", boolean: false };
  if (field.type === "object") return newItemValue(field);
  const value = empty[field.type];
  return value === undefined || valueError({ ...field, required: false }, value)
    ? undefined
    : value;
}

/** A new list item. An object has its fields' defaults and an empty value where
 * one is required; the rest isn't written until it's filled in. */
export function newItemValue(field: Field): unknown {
  if (field.type !== "object") return field.default ?? "";
  const item: Record<string, unknown> = {};
  for (const child of field.fields ?? []) {
    if (child.type === UNSUPPORTED || !fieldApplies(child, item)) continue;
    const expected = child.required || child.options?.emptyAsNull === true;
    const value = child.default ?? (expected ? emptyValue(child) : undefined);
    if (value !== undefined) item[child.name] = value;
  }
  return item;
}

/** What the site gives a field when the file doesn't. */
interface Inherited {
  /** Missing when only running the site tells. */
  value?: unknown;
  /** The file it's from. */
  source: string;
  /** The file's own value is added to it. */
  joined?: boolean;
}

/** Says what a file inherits for a field, which is never written into it. A
 * control shows a single value itself. */
export function inheritedNote(field: Field, value: unknown): string | null {
  const inherited = field.options?.inherited as Inherited | undefined;
  if (!inherited || (value !== undefined && !inherited.joined)) return null;
  const { value: given, source, joined } = inherited;
  if (given === undefined || given === null) return `Set in ${source}`;
  if (typeof given === "object") {
    const items = Array.isArray(given) ? (given as unknown[]) : null;
    if (!items || items.some((item) => item !== null && typeof item === "object")) {
      return `Set in ${source}`;
    }
    const text = items.map(asString).join(", ");
    return joined ? `Added by ${source}: ${text}` : `From ${source}: ${text}`;
  }
  return joined ? `Added by ${source}: ${asString(given)}` : `From ${source}`;
}

const TEXT = ["string", "text", "number"];

/** What an empty text field shows: the value the site has without it. */
export function placeholderOf(field: Field, value: unknown): string | undefined {
  if (value !== undefined || field.list || !TEXT.includes(field.type)) return undefined;
  return asString(field.options?.buildDefault) || undefined;
}

/** The value a control shows. Text that the site fills in isn't text the user
 * can clear, so that is a placeholder instead. */
export function controlValue(field: Field, value: unknown): unknown {
  const shows = !field.list && ![...TEXT, "image", "object", UNSUPPORTED].includes(field.type);
  return value === undefined && shows ? field.options?.buildDefault : value;
}

export interface SelectValue {
  value: string;
  label: string;
}

export function selectValues(field: Field): SelectValue[] {
  const values = field.options?.values;
  if (!Array.isArray(values)) return [];
  return values.map((v) => {
    if (v && typeof v === "object") {
      const item = v as Record<string, unknown>;
      const value = asString(item.value ?? item.name);
      return { value, label: asString(item.label) || value };
    }
    return { value: asString(v), label: asString(v) };
  });
}

/**
 * Expands a reference's `value`/`label` template for one file:
 * `{name}` (filename with extension), `{path}` (repo-root-relative),
 * `{filename}` (name without extension), `{extension}`, and `{primary}`
 * (frontmatter title when known, else the bare filename). Unknown tokens
 * expand to "".
 */
export function referenceTemplate(template: string, root: string, file: FileEntry): string {
  // An entry that is a folder is listed by that name.
  const name = file.dataEntry ? file.name : basename(file.path);
  const dot = name.lastIndexOf(".");
  const bare = dot > 0 ? name.slice(0, dot) : name;
  const data: Record<string, string> = {
    name,
    path: file.path.slice(root.length + 1),
    filename: bare,
    extension: dot > 0 ? name.slice(dot + 1) : "",
    primary: file.title ?? bare,
  };
  return template.replace(/\{([^}]+)\}/g, (_, token: string) => data[token] ?? "");
}

/** Whether a reference's `value` can name an entry of a list without IDs. Its
 * place, which is all the name it has, is another's once the list changes. */
export function namesByTitle(template: string | null): boolean {
  return template !== null && template.includes("{primary}") && !template.includes("name}");
}

/** The choices a file reference field offers, in sidebar order, deduped by
 * stored value. `files` should already carry titles and `.posto` ordering;
 * `entries` are the ones among them that a reference can name. */
export function referenceOptions(input: {
  files: FileEntry[];
  field: Field;
  root: string;
  entries: ReferenceEntry[];
}): SelectValue[] {
  const valueTemplate =
    typeof input.field.options?.value === "string" ? input.field.options.value : null;
  const labelTemplate =
    typeof input.field.options?.label === "string" ? input.field.options.label : null;
  const entries = new Map(input.entries.map((entry) => [entry.path, entry]));
  const byId = input.field.options?.idScheme === "framework";
  const seen = new Set<string>();
  return input.files.flatMap((file) => {
    const entry = entries.get(file.path);
    if (!entry && !file.dataEntry) return [];
    const byPlace = file.dataEntry?.identity?.positional === true;
    if (byPlace && (byId || !namesByTitle(valueTemplate))) return [];
    const option = {
      value: referenceValue({
        id: byId ? (file.dataEntry?.id ?? entry?.id ?? null) : null,
        template: valueTemplate,
        root: input.root,
        file,
      }),
      label:
        (labelTemplate
          ? referenceTemplate(labelTemplate, input.root, file)
          : (file.title ?? file.name)) || file.name,
    };
    if (option.value === "" || seen.has(option.value)) return [];
    seen.add(option.value);
    return [option];
  });
}

/** What a reference to `file` stores: the framework's ID for it, else the
 * field's template, else its path in the site. */
export function referenceValue(input: {
  id: string | null;
  template: string | null;
  root: string;
  file: FileEntry;
}): string {
  if (input.id !== null) return input.id;
  if (input.template) return referenceTemplate(input.template, input.root, input.file);
  return input.file.path.slice(input.root.length + 1);
}
