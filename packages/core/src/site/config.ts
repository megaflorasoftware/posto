import type { SiteLayout } from "../media/layout";
import { isRemoteMediaUrl, type CdnSource } from "../media/sources";

// The shape of a site's schemas, which Rust reads (crates/posto-core), and
// what forms and media need from them.

export interface Field {
  name: string;
  type: string;
  label?: string | false;
  description?: string;
  required?: boolean;
  hidden?: boolean;
  default?: unknown;
  list?: boolean | { min?: number; max?: number };
  pattern?: string | { regex: string; message?: string };
  /** Among them `types`, for text that can also be a number or a boolean, and
   * `unread`, for an unsupported field whose type the site's source doesn't tell
   * Posto. */
  options?: Record<string, unknown>;
  fields?: Field[];
}

export type TemplateEditBehavior = "controlled" | "manual";

/** Collection-level Posto behavior for one item string field. `filename` is
 * represented by the same schema as frontmatter fields even though it lives
 * on disk rather than in frontmatter. */
export interface FieldTemplateSchema {
  template?: string;
  editBehavior: TemplateEditBehavior;
  /** Visible rows for this string input. One renders a single-line input. */
  rows?: number;
}

export type MediaLibraryMetadataExtension = "yaml" | "yml" | "json";

/** A metadata-backed collection of paired media and metadata files. */
export interface MediaLibrary {
  collection: string;
  base: string;
  patterns: string[];
  metadataExtensions: MediaLibraryMetadataExtension[];
  imageFieldPath: string[];
  fields: Field[];
  /** CDN source that receives this library's images at publish. */
  mediaSource?: string;
}

export interface Diagnostic {
  feature: string;
  collection?: string | null;
  code: string;
  message: string;
}

export interface MediaEntry {
  name: string;
  label?: string;
  input: string;
  output: string;
  /** Stores paths relative to the edited document instead of a public URL.
   * Astro `image()` fields use this for images imported from `src`. */
  relative?: boolean;
}

export interface Collection {
  name: string;
  label?: string;
  type: "collection" | "file";
  /** The folder its files are in. Which of them belong is Rust's to say:
   * entries of a listing carry the name of their collection. */
  path: string;
  subfolders?: boolean;
  include?: string[];
  exclude?: string[];
  layout?: "file" | "bundle" | "mixed";
  /** What the file of an entry that is a folder is called, without its
   * extension: `index` without it. */
  indexName?: string;
  /** Where the entries are couldn't be determined. */
  unresolved?: boolean;
  /** Filename template for new entries (e.g. `{year}-{month}-{day}-{primary}.md`). */
  filename?: string;
  /** Adapter-provided default used only when `filename` is not configured. */
  filenameFallback?: string;
  /** Explicit file extension for the collection's entries (no leading dot). */
  extension?: string;
  /** Where a content library puts the pages of entries. Only Rust reads it. */
  pages?: Array<{ path: string; url: string }>;
  fields: Field[];
  // Settings from `.posto`.
  /** Sidebar position from `.posto` `collections.order` (lower first). */
  order?: number;
  /** Entry-label template over frontmatter, e.g. `{fields.title}`. */
  entryName?: string;
  /** Sidebar sort for the collection's entries. */
  sort?: { by: string; direction: "asc" | "desc" };
  /** Entry filenames pinned to the top of the collection, in order. */
  pinned?: string[];
  /** The page that each entry makes, or `false` for none. Rust works it out. */
  route?: string | false;
  /** Item-level template controls, by {@link fieldKey}. `filename` is the
   * synthetic file-name field. */
  fieldSchemas?: Record<string, FieldTemplateSchema>;
  /** The glob loader has a custom `generateId`; Posto cannot derive ids from
   * file paths and must not offer an id-valued reference picker. */
  opaqueEntryIds?: boolean;
  /** An entry's ID is its path without the extension, just as it's written. */
  plainEntryIds?: boolean;
  /** One physical data document stores many logical entries. */
  dataFile?: {
    format: "json" | "yaml" | "toml";
    /** Repo-root-relative backing file. */
    path: string;
    /** A list whose entries have no ID, only a place, or a file with only such
     * a list in it. */
    positional?: boolean;
  };
}

/** A named derived schema, also of a collection that is an image library. */
export interface CollectionSchema {
  name: string;
  fields: Field[];
}

export interface SiteConfig {
  /** Where the site keeps its static files and images, unless it's as usual:
   * see `layoutOf`. */
  layout?: SiteLayout;
  media: MediaEntry[];
  content: Collection[];
  collectionSchemas?: CollectionSchema[];
  mediaLibraries?: MediaLibrary[];
  /** Connection details from `.posto/index.json` for schema-bound CDN media. */
  cdnSources?: CdnSource[];
  diagnostics?: Diagnostic[];
  /** The frontmatter format of new files, when the site is set to one. */
  frontmatter?: string;
  /** The codes of languages that a file's name can end in. */
  nameLanguages?: string[];
  /** The content library that a collection is from, by the collection's name. */
  sources?: Record<string, { source: string; name?: string }>;
}

/** Stringifies a scalar field value. Objects/arrays have no filename-safe
 * representation, so they're treated as empty rather than `[object Object]`. */
function scalarString(value: unknown): string {
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean" || typeof value === "bigint")
    return String(value);
  return "";
}

/** The type of a value whose shape the form can't edit. It's shown as it is and
 * never written. */
export const UNSUPPORTED = "unsupported";

/** What a `string` field takes when that isn't only text: `options.types`. */
export type Scalar = "string" | "number" | "boolean";

export function scalarTypes(field: Field): Scalar[] | null {
  const types = field.options?.types;
  return Array.isArray(types) ? (types as Scalar[]) : null;
}

/** Whether a field is part of `record`, the object it would be in. Fields of
 * another branch of a union aren't. */
export function fieldApplies(field: Field, record: Record<string, unknown>): boolean {
  const when = field.options?.when as { field: string; values: unknown[] } | undefined;
  return !when || when.values.includes(record[when.field]);
}

/** Fields that render in the form: everything except the special `body` key. */
export function frontmatterFields(entry: Collection): Field[] {
  return entry.fields.filter((f) => f.name !== "body");
}

export const EMPTY_CONFIG: SiteConfig = { media: [], content: [] };

/** The field new-entry filenames derive from: one named `title`, else the
 * first that isn't an object. */
export function primaryField(entry: Collection): Field | null {
  return (
    entry.fields.find((f) => f.name === "title") ??
    entry.fields.find((f) => f.type !== "object") ??
    null
  );
}

/** Slugs: lowercase, non-alphanumerics collapsed to `-`. */
export function slugify(value: string): string {
  return value
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[̀-ͯ]/g, "")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
}

/** Default filename pattern for collections without a `filename` setting. */
export const DEFAULT_FILENAME_PATTERN = "{year}-{month}-{day}-{primary}.md";

const DATE_TOKENS = ["year", "month", "day", "hour", "minute", "second"] as const;

function currentDateTokens(): Record<string, string> {
  const now = new Date();
  const pad = (n: number) => String(n).padStart(2, "0");
  return {
    year: String(now.getFullYear()),
    month: pad(now.getMonth() + 1),
    day: pad(now.getDate()),
    hour: pad(now.getHours()),
    minute: pad(now.getMinutes()),
    second: pad(now.getSeconds()),
  };
}

/**
 * Filename template for the entry's new files: the entry's `filename`
 * setting, else an adapter-provided fallback, else the usual
 * date-prefixed default.
 */
export function entryFilenamePattern(entry: Collection): string {
  return entry.filename ?? entry.filenameFallback ?? DEFAULT_FILENAME_PATTERN;
}

/**
 * Frontmatter field a filename token reads. `{primary}` and its historical
 * `{slug}` alias resolve to the entry's primary field. Null when either alias
 * can't resolve because the entry has no primary field.
 */
function filenameFieldName(entry: Collection, token: string, explicitField = false): string | null {
  const primary = primaryField(entry)?.name ?? null;
  if (!explicitField && (token === "primary" || token === "slug")) return primary;
  return token;
}

const FIELD_TEMPLATE_TOKEN =
  /\{(?:fields\.)?([^}|]+)((?:\|(?:slug|unnumbered|year|month|day))*)\}/g;

const DATE_TEXT =
  /^(\d{4})-(\d{1,2})-(\d{1,2})(?:(?:[Tt]|[ \t]+)\d{1,2}:\d{2}(?::\d{2}(?:\.\d*)?)?(?:[ \t]*(?:Z|[+-]\d{1,2}(?::?\d{2})?))?)?$/;

/** What one filter of a template makes of a text, as in Rust's
 * `schema::template`. Null for a part of a date that isn't one. */
function filteredBy(filter: string, text: string): string | null {
  if (filter === "slug") return slugify(text);
  if (filter === "unnumbered") {
    const unnumbered = (part: string) =>
      part.replace(/^\d+(?=[-._ ]*[-._])[-._ ]+(?=[^\d\-._ ])/, "");
    return text.split("/").map(unnumbered).join("/");
  }
  const date = DATE_TEXT.exec(text.trim());
  return date ? date[["year", "month", "day"].indexOf(filter) + 1].padStart(2, "0") : null;
}

/** What a value is after the filters of a token, such as `|year|slug`. */
function filtered(filters: string, text: string): string | null {
  const names = filters.split("|").filter(Boolean);
  return names.reduce<string | null>(
    (value, name) => (value === null ? null : filteredBy(name, value)),
    text.trim(),
  );
}

/** One key for a field and those it's in, as Rust's `field_key`: `seo.title` for
 * `title` in `seo`, and `seo\\.title` for a field with that whole name. */
export function fieldKey(names: string[]): string {
  return names.map((name) => name.replace(/[\\.]/g, "\\$&")).join(".");
}

/** The names that {@link fieldKey} made a key of. */
export function namesInKey(key: string): string[] {
  const names = [""];
  for (const [part] of key.matchAll(/\\.|[^]/gs)) {
    if (part === ".") names.push("");
    else names[names.length - 1] += part.length > 1 ? part.slice(1) : part;
  }
  return names;
}

/** The value that a template or `sort` names: that of the field with the whole
 * name, or else the one a dot leads to. As Rust's `value_named`. */
export function valueNamed(values: Record<string, unknown>, name: string): unknown {
  if (name in values) return values[name];
  for (let dot = name.indexOf("."); dot >= 0; dot = name.indexOf(".", dot + 1)) {
    const parent = values[name.slice(0, dot)];
    if (!parent || typeof parent !== "object" || Array.isArray(parent)) continue;
    const found = valueNamed(parent as Record<string, unknown>, name.slice(dot + 1));
    if (found !== undefined) return found;
  }
  return undefined;
}

/** Expands field tokens shared by filename and media-folder templates.
 * `{fields.x}` (or `{x}`) inserts the trimmed scalar, as its filters have it:
 * `|slug` slugifies it.
 * A dot leads into an object, unless a field has the whole name.
 * Returns null while any referenced field is missing or empty. */
export function expandFieldTemplate(
  template: string,
  values: Record<string, unknown>,
): string | null {
  let missing = false;
  const expanded = template.replace(FIELD_TEMPLATE_TOKEN, (_, name: string, filters: string) => {
    const text = scalarString(valueNamed(values, name));
    const value = text.trim() === "" ? null : filtered(filters, text);
    missing ||= value === null;
    return value ?? "";
  });
  return missing ? null : expanded;
}

interface FilenameFieldToken {
  name: string;
  /** What has to leave something of the value for a file to follow it. */
  filters: string;
}

/** Field dependencies in a filename pattern. Primary/slug aliases retain
 * their legacy slugified behavior; explicit fields are raw unless a filter
 * says otherwise. */
function filenameFieldTokens(pattern: string, entry: Collection): FilenameFieldToken[] {
  const tokens: FilenameFieldToken[] = [];
  for (const match of pattern.matchAll(FIELD_TEMPLATE_TOKEN)) {
    const token = match[1];
    const explicitField = match[0].startsWith("{fields.");
    if (!explicitField && (DATE_TOKENS as readonly string[]).includes(token)) continue;
    const name = filenameFieldName(entry, token, explicitField);
    if (!name) continue;
    const slugged = token === "primary" || token === "slug";
    tokens.push({ name, filters: match[2] + (slugged ? "|slug" : "") });
  }
  return tokens;
}

/**
 * Expands a filename pattern: `{year}`/`{month}`/`{day}`/`{hour}`/
 * `{minute}`/`{second}` from the current time (or `dates` overrides), and
 * `{primary}`/`{slug}`/`{fields.x}`/`{x}` from `values` (resolved via
 * {@link filenameFieldName}). Explicit fields are inserted raw, unless
 * a filter such as `|slug` or `|year` makes something else of them. The primary/slug aliases remain slugified for
 * backwards compatibility.
 */
export function generateFilename(
  pattern: string,
  entry: Collection,
  values: Record<string, unknown>,
  dates?: Record<string, string>,
): string {
  const dateTokens = { ...currentDateTokens(), ...dates };
  return pattern
    .replace(/\{(year|month|day|hour|minute|second)\}/g, (_, token: string) => dateTokens[token])
    .replace(FIELD_TEMPLATE_TOKEN, (match: string, token: string, filters: string) => {
      const explicitField = match.startsWith("{fields.");
      const name = filenameFieldName(entry, token, explicitField);
      if (name === null) return "untitled"; // `{primary}` with no primary field
      const text = scalarString(valueNamed(values, name));
      if (text === "") return "";
      const alias = !explicitField && (token === "primary" || token === "slug");
      return filtered(alias ? `${filters}|slug` : filters, text) ?? "";
    });
}

/**
 * Frontmatter field names a filename pattern derives from (resolved via
 * {@link filenameFieldName}). Date tokens are excluded — they come from the
 * clock, not from content.
 */
export function patternFields(pattern: string, entry: Collection): string[] {
  const names: string[] = [];
  for (const token of filenameFieldTokens(pattern, entry)) {
    if (!names.includes(token.name)) names.push(token.name);
  }
  return names;
}

/**
 * Initial frontmatter values for a new entry: field `default`s, today's date for date fields
 * the filename pattern needs, and "Untitled" for the primary field — so a
 * new file always has enough to derive a filename from.
 */
export function newEntryValues(pattern: string, entry: Collection): Record<string, unknown> {
  const values: Record<string, unknown> = {};
  for (const field of entry.fields) {
    if (field.name === "body" || !fieldApplies(field, values)) continue;
    if (field.default !== undefined) values[field.name] = field.default;
    else if (field.options?.emptyAsNull === true) values[field.name] = null;
  }
  const today = new Date().toISOString().slice(0, 10);
  const needed = patternFields(pattern, entry);
  for (const name of needed) {
    if (values[name] !== undefined) continue;
    if (entry.fields.find((f) => f.name === name)?.type === "date") values[name] = today;
  }
  const primary = primaryField(entry);
  if (primary && values[primary.name] === undefined) {
    values[primary.name] = primary.type === "date" ? today : "Untitled";
  }
  return values;
}

/**
 * True when a `date` field's well-formed timestamps should be written as
 * plain YAML scalars so date-typed schemas receive real dates. Fields with
 * `options.quoted` are string-backed (Astro's `z.string().date()`) and keep
 * their quotes, since a bare `2026-08-06` would parse as a timestamp.
 */
export function plainDateField(field: Field | null | undefined): boolean {
  return field?.type === "date" && field.options?.quoted !== true;
}

function escapeRegExp(literal: string): string {
  return literal.replace(/[.*+?^$()|[\]\\{}]/g, "\\$&");
}

/**
 * Filename a file should have after its frontmatter changed, per the
 * pattern. Date/time tokens keep the values baked into the current filename
 * when it still matches the pattern (a title edit must not move an old
 * post's date prefix to today); only when it doesn't do they fall back to
 * now. Returns null when the pattern derives from no fields, a needed field
 * is empty (mid-edit states shouldn't produce broken names), or the name is
 * already correct.
 */
export function renamedFilename(
  pattern: string,
  entry: Collection,
  values: Record<string, unknown>,
  currentName: string,
): string | null {
  const fields = patternFields(pattern, entry);
  if (fields.length === 0) return null;
  for (const token of filenameFieldTokens(pattern, entry)) {
    const text = scalarString(valueNamed(values, token.name));
    if (!filtered(token.filters, text)) return null;
  }
  const dates: Record<string, string> = {};
  const captured: string[] = [];
  let regex = "^";
  let last = 0;
  for (const match of pattern.matchAll(/\{([^}]+)\}/g)) {
    regex += escapeRegExp(pattern.slice(last, match.index));
    const token = match[1];
    if (token === "year") {
      regex += "(\\d{4})";
      captured.push(token);
    } else if ((DATE_TOKENS as readonly string[]).includes(token)) {
      regex += "(\\d{2})";
      captured.push(token);
    } else {
      regex += "(?:[^/]*?)";
    }
    last = match.index + match[0].length;
  }
  regex += escapeRegExp(pattern.slice(last)) + "$";
  const match = currentName.match(new RegExp(regex));
  if (match) {
    captured.forEach((token, i) => {
      dates[token] = match[i + 1];
    });
  }
  const next = generateFilename(pattern, entry, values, dates);
  if (next === currentName || next === "" || next.includes("/") || next.startsWith(".")) {
    return null;
  }
  return next;
}

/** Media source for an image field: `options.media` by name, else the site's
 * first. */
export function resolveMedia(
  config: SiteConfig,
  field: Field,
  values?: Record<string, unknown>,
): MediaEntry | null {
  const name = field.options?.media;
  const media =
    typeof name === "string"
      ? (config.media.find((m) => m.name === name) ?? null)
      : (config.media[0] ?? null);
  return media && values ? expandMediaEntry(media, values) : media;
}

/** Media source that owns an existing stored output path. Explicit
 * `options.media` remains authoritative; otherwise the most specific output
 * prefix wins (`/projects` before `/`). */
export function resolveMediaForValue(
  config: SiteConfig,
  field: Field,
  outputPath: string,
  values: Record<string, unknown> = {},
): MediaEntry | null {
  if (typeof field.options?.media === "string") return resolveMedia(config, field, values);
  const value = outputPath.startsWith("/") ? outputPath : `/${outputPath}`;
  const matches = config.media
    .flatMap((media) => expandMediaEntry(media, values) ?? [])
    .map((media, index) => ({ media, index, output: normalizedOutput(media) }))
    .filter(({ output }) => value.startsWith(`${output}/`))
    .sort((a, b) => b.output.length - a.output.length || a.index - b.index);
  return matches[0]?.media ?? resolveMedia(config, field, values);
}

/** Resolves a media source's input and public output paths for one entry.
 * Null means a field referenced by either template is not populated yet. */
export function expandMediaEntry(
  media: MediaEntry,
  values: Record<string, unknown>,
): MediaEntry | null {
  const input = expandFieldTemplate(media.input, values);
  const output = expandFieldTemplate(media.output, values);
  return input === null || output === null ? null : { ...media, input, output };
}

/**
 * Maps an absolute file path inside a media source's input dir to the public
 * output path stored in content (e.g. input `public`, output `/`,
 * `<root>/public/og.png` → `/og.png`).
 */
/**
 * Output prefixes are compared with a leading slash and no trailing slash
 * ("src/media" ≡ "/src/media"; "/" ≡ ""), however
 * the config spells them.
 */
function normalizedOutput(media: MediaEntry): string {
  const trimmed = media.output.replace(/\/+$/, "");
  if (trimmed === "") return "";
  return trimmed.startsWith("/") ? trimmed : "/" + trimmed;
}

function normalizePath(path: string): string {
  const source = path.replace(/\\/g, "/");
  const prefix = source.startsWith("/") ? "/" : (source.match(/^[A-Za-z]:\//)?.[0] ?? "");
  const parts: string[] = [];
  for (const part of source.slice(prefix.length).split("/")) {
    if (!part || part === ".") continue;
    if (part === "..") parts.pop();
    else parts.push(part);
  }
  return prefix + parts.join("/");
}

function pathDirname(path: string): string {
  const normalized = normalizePath(path);
  const index = normalized.lastIndexOf("/");
  return index <= 0 ? (normalized.startsWith("/") ? "/" : "") : normalized.slice(0, index);
}

/** Converts an absolute repository image path to the value stored by an
 * Astro `image()` field for one content document. */
export function relativeMediaPath(documentPath: string, absolutePath: string): string {
  const fromParts = pathDirname(documentPath).replace(/\/+$/, "").split("/");
  const toParts = normalizePath(absolutePath).split("/");
  const windows = /^[A-Za-z]:$/.test(fromParts[0] ?? "");
  const equal = (left: string, right: string) =>
    windows ? left.toLowerCase() === right.toLowerCase() : left === right;
  let shared = 0;
  while (
    shared < fromParts.length &&
    shared < toParts.length &&
    equal(fromParts[shared], toParts[shared])
  ) {
    shared++;
  }
  return [
    ...Array.from({ length: fromParts.length - shared }, () => ".."),
    ...toParts.slice(shared),
  ].join("/");
}

/** Resolves a document-relative media value to an absolute filesystem path. */
export function resolveRelativeMediaPath(documentPath: string, value: string): string | null {
  if (
    value === "" ||
    value.startsWith("/") ||
    /^[A-Za-z]:[\\/]/.test(value) ||
    /^[a-z][a-z0-9+.-]*:/i.test(value) ||
    value.startsWith("//")
  ) {
    return null;
  }
  let decoded = value;
  try {
    decoded = decodeURIComponent(value);
  } catch {
    // Keep malformed percent escapes resolvable as their literal filename.
  }
  return normalizePath(`${pathDirname(documentPath)}/${decoded}`);
}

export function mediaOutputPath(
  root: string,
  media: MediaEntry,
  absolutePath: string,
  documentPath?: string,
): string | null {
  const inputDir = normalizePath(root + "/" + media.input).replace(/\/+$/, "");
  const path = normalizePath(absolutePath);
  if (!path.startsWith(inputDir + "/")) return null;
  if (media.relative) return documentPath ? relativeMediaPath(documentPath, path) : null;
  const rel = path.slice(inputDir.length + 1);
  return normalizedOutput(media) + "/" + rel;
}

/** Inverse of {@link mediaOutputPath}: public output path → absolute file path. */
export function mediaInputPath(
  root: string,
  media: MediaEntry,
  outputPath: string,
  documentPath?: string,
): string | null {
  if (isRemoteMediaUrl(outputPath)) return null;
  if (media.relative) {
    if (!documentPath) return null;
    const path = resolveRelativeMediaPath(documentPath, outputPath);
    const input = normalizePath(root + "/" + media.input).replace(/\/+$/, "");
    return path && path.startsWith(input + "/") ? path : null;
  }
  const output = normalizedOutput(media);
  const value = outputPath.startsWith("/") ? outputPath : "/" + outputPath;
  if (!value.startsWith(output + "/")) return null;
  const input = normalizePath(root + "/" + media.input).replace(/\/+$/, "");
  const path = normalizePath(input + "/" + value.slice(output.length + 1));
  return path.startsWith(input + "/") ? path : null;
}
