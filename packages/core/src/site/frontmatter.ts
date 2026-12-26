import { Document, Scalar, YAMLSeq, isScalar, isSeq, parseDocument, visit } from "yaml";
import { parse as parseToml } from "smol-toml";

// Frontmatter round-tripping. Edits go through the retained YAML Document so
// comments, key order, quoting style, and keys the schema doesn't know about
// all survive a form edit. Only a plain YAML block between `---` lines is
// edited here. Rust edits the others; here they can be read, and are written
// back byte for byte.

export interface ParsedFile {
  /** The fields. Edits to a `kept` block's aren't written. */
  doc: Document;
  body: string;
  hadFrontmatter: boolean;
  /** Set when a frontmatter block exists but its fields can't be read. */
  error?: string;
  /** A block this can't edit, with its fences. */
  kept?: { format: string; text: string };
  /** The block as it was read, for its style. */
  source?: string;
}

/** A YAML document whose numbers are written back as they were read: `007` isn't
 * `7` to whoever wrote it. */
export function parseYaml(source: string): Document.Parsed {
  const doc = parseDocument(source);
  doc.schema.tags = doc.schema.tags.map((tag) => {
    if (tag.collection || !/:(?:int|float)$/.test(tag.tag)) return tag;
    const { stringify } = tag;
    return {
      ...tag,
      stringify: (node, ...rest) => node.source ?? stringify?.(node, ...rest) ?? String(node.value),
    };
  });
  return doc;
}

/** `doc` written the way `source` is, so an edit leaves the other lines as they
 * were: with its indentation, and with or without spaces inside brackets. */
export function yamlText(doc: Document, source: string): string {
  const indent = /^[^\s#-][^\n]*:[^\S\n]*\r?\n( +)[^\s#]/m.exec(source)?.[1].length ?? 2;
  const style = {
    // Long values stay on one line.
    lineWidth: 0,
    indent: Math.min(indent, 8),
    indentSeq: !/^( *)[^\s#-][^\n]*:[^\S\n]*\r?\n\1- /m.test(source),
    flowCollectionPadding: /[[{] +[^\s\]}]/.test(source) || !/[[{][^\s\]}]/.test(source),
  };
  return withLineEndings(doc.toString(style), source);
}

/** `text` with the line endings that `like` has, going by its first. */
export function withLineEndings(text: string, like: string): string {
  return /^[^\n]*\r\n/.test(like) ? text.replace(/\r?\n/g, "\r\n") : text;
}

const FRONTMATTER_RE = /^---\r?\n([\s\S]*?)\r?\n?---(\r?\n|$)/;

/** The end of the line that is only `fence`, and where it starts. */
function closingLine(text: string, from: number, fence: string): [number, number] | null {
  for (let at = from; at < text.length;) {
    const newline = text.indexOf("\n", at);
    const end = newline < 0 ? text.length : newline + 1;
    if (text.slice(at, end).trimEnd() === fence) return [at, end];
    at = end;
  }
  return null;
}

/** Where the JSON object that `text` starts with ends. */
function objectEnd(text: string): number | null {
  let depth = 0;
  let quoted = false;
  for (let at = 0; at < text.length; at += 1) {
    const char = text[at];
    if (quoted) {
      if (char === "\\") at += 1;
      else if (char === '"') quoted = false;
    } else if (char === '"') quoted = true;
    else if (char === "{" || char === "[") depth += 1;
    else if ((char === "}" || char === "]") && --depth === 0) return at + 1;
  }
  return null;
}

/** A block other than plain YAML between `---` lines, as Rust recognizes them
 * (posto_core::frontmatter::fences). Null when the file has none. */
function parseKept(content: string): ParsedFile | null {
  const start = /^\uFEFF*(?:[^\S\n]*\n)*/.exec(content)![0].length;
  const text = content.slice(start);
  const line = text.split("\n", 1)[0].trimEnd();
  const label = /^---(?!-)(.*)$/.exec(line)?.[1].trim().toLowerCase();
  let format: string;
  let fields: string;
  let end: number;
  if (/^\{\s*(?:\}|"(?:[^"\\]|\\.)*"\s*:)/.test(text)) {
    const close = objectEnd(text) ?? text.length;
    const newline = text.indexOf("\n", close);
    [format, fields, end] = ["JSON", text.slice(0, close), newline < 0 ? text.length : newline + 1];
    if (text.slice(close, end).trim() !== "") end = close;
  } else if (line === "+++" || label !== undefined) {
    const known: Record<string, string> = { "": "YAML", yaml: "YAML", yml: "YAML" };
    known.json = "JSON";
    known.toml = "TOML";
    format = line === "+++" ? "TOML" : (known[label!] ?? line);
    const open = text.indexOf("\n") + 1 || text.length;
    const close =
      closingLine(text, open, line === "+++" ? "+++" : "---") ??
      (format === "YAML" ? closingLine(text, open, "...") : null);
    // `--- text`, or a rule below a blank line, can be the body's.
    if (!close && (start > 0 || (format === line && /\s/.test(line.slice(3))))) return null;
    fields = text.slice(open, close?.[0]);
    end = close?.[1] ?? text.length;
    if (!close) format = `unclosed ${line}`;
  } else return null;
  const parsed: ParsedFile = {
    doc: new Document({}),
    body: content.slice(start + end),
    hadFrontmatter: true,
    kept: { format, text: content.slice(0, start + end) },
  };
  try {
    let values: unknown;
    if (format === "YAML") values = parseDocument(fields).toJS();
    else if (format === "JSON") values = JSON.parse(fields);
    else if (format === "TOML") values = JSON.parse(JSON.stringify(parseToml(fields)));
    else throw new Error(`Posto can't read ${format} frontmatter`);
    parsed.doc = new Document(values ?? {});
  } catch (error) {
    parsed.error = error instanceof Error ? error.message : String(error);
  }
  return parsed;
}

export function parseFile(content: string): ParsedFile {
  const match = content.match(FRONTMATTER_RE);
  if (!match) {
    return parseKept(content) ?? { doc: new Document({}), body: content, hadFrontmatter: false };
  }
  const doc = parseYaml(match[1]);
  const body = content.slice(match[0].length);
  const error = doc.errors.length > 0 ? doc.errors[0].message : undefined;
  return { doc, body, hadFrontmatter: true, error, source: match[0] };
}

export function serializeFile(parsed: ParsedFile): string {
  if (parsed.kept) return parsed.kept.text + parsed.body;
  const empty =
    parsed.doc.contents == null ||
    (typeof (parsed.doc.contents as { items?: unknown[] }).items !== "undefined" &&
      (parsed.doc.contents as { items: unknown[] }).items.length === 0);
  if (!parsed.hadFrontmatter && empty) return parsed.body;
  const source = parsed.source ?? "";
  const fence = withLineEndings("---\n", source);
  return fence + (empty ? "" : yamlText(parsed.doc, source)) + fence + parsed.body;
}

export type ValuePath = (string | number)[];

export function getValue(doc: Document, path: ValuePath): unknown {
  const node = doc.getIn(path, true);
  if (node == null) return undefined;
  return (node as { toJS?: (doc: Document) => unknown }).toJS?.(doc) ?? doc.getIn(path);
}

/** Node for `value` with every string scalar double-quoted (map keys stay
 * plain). Explicit quotes keep saved strings from being reparsed as YAML
 * numbers, booleans, or dates. */
function quotedNode(doc: Document, value: unknown) {
  const node = doc.createNode(value);
  visit(node, {
    Scalar(key, scalar) {
      if (key !== "key" && typeof scalar.value === "string") {
        scalar.type = Scalar.QUOTE_DOUBLE;
      }
    },
  });
  return node;
}

/** ISO date / date-time shapes that YAML 1.1 parsers (js-yaml, which Astro
 * and most SSGs read frontmatter with) resolve to real timestamps when left
 * unquoted. Date-times need seconds — without them YAML keeps a string. */
const YAML_TIMESTAMP_RE =
  /^\d{4}-\d{2}-\d{2}(?:[Tt ]\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}(?::?\d{2})?)?)?$/;

/**
 * Writes a value at `path`. Strings are double-quoted (see {@link quotedNode})
 * — except when `options.dateField` marks a schema `date` field and the value
 * is a well-formed timestamp: those stay plain, so date-typed collection
 * schemas (Astro's zod `z.date()`) receive a real date, not a string.
 */
export function setValue(
  doc: Document,
  path: ValuePath,
  value: unknown,
  options?: { dateField?: boolean },
): void {
  const node = quotedNode(doc, value);
  if (options?.dateField && typeof value === "string" && YAML_TIMESTAMP_RE.test(value)) {
    (node as Scalar).type = Scalar.PLAIN;
  }
  const previous = doc.getIn(path, true);
  if (isScalar(previous) && isScalar(node)) {
    node.comment = previous.comment;
    node.commentBefore = previous.commentBefore;
    node.spaceBefore = previous.spaceBefore;
  }
  doc.setIn(path, node);
}

export function deleteValue(doc: Document, path: ValuePath): void {
  doc.deleteIn(path);
}

function seqAt(doc: Document, path: ValuePath): YAMLSeq | null {
  const node = doc.getIn(path, true);
  return isSeq(node) ? node : null;
}

/** Number of items in the list at `path` (0 when absent or not a list). */
export function listLength(doc: Document, path: ValuePath): number {
  return seqAt(doc, path)?.items.length ?? 0;
}

/** Makes a list of a value that stands for these items. One by itself keeps how
 * it's written. */
export function makeList(doc: Document, path: ValuePath, items: unknown[]): void {
  const previous = doc.getIn(path, true);
  if (items.length !== 1 || !isScalar(previous) || previous.value !== items[0]) {
    setValue(doc, path, items);
    return;
  }
  const list = new YAMLSeq(doc.schema);
  list.flow = true;
  list.comment = previous.comment;
  list.commentBefore = previous.commentBefore;
  list.spaceBefore = previous.spaceBefore;
  previous.comment = previous.commentBefore = undefined;
  previous.spaceBefore = undefined;
  list.items.push(previous);
  doc.setIn(path, list);
}

export function appendListItem(doc: Document, path: ValuePath, value: unknown): void {
  const seq = seqAt(doc, path);
  if (seq) {
    seq.items.push(quotedNode(doc, value));
  } else {
    doc.setIn(path, quotedNode(doc, [value]));
  }
}

export function removeListItem(doc: Document, path: ValuePath, index: number): void {
  seqAt(doc, path)?.items.splice(index, 1);
}

/** Swaps adjacent items; moving nodes wholesale keeps their comments. */
export function moveListItem(doc: Document, path: ValuePath, from: number, to: number): void {
  const seq = seqAt(doc, path);
  if (!seq || to < 0 || to >= seq.items.length) return;
  const [item] = seq.items.splice(from, 1);
  seq.items.splice(to, 0, item);
}
