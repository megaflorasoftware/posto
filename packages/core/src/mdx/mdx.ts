/**
 * MDX-specific parsing for the rich body editor: ESM import statements, JSX
 * component blocks, and the raw constructs we preserve verbatim (exports,
 * block-level expressions, inline JSX). Everything here is plain string
 * scanning — no real JS parser — tuned for how components are written in
 * markdown content, not for arbitrary code.
 */

export interface MdxProp {
  name: string;
  /** Raw value text: unquoted for strings, brace-inner for expressions. */
  value: string;
  kind: "string" | "expression" | "boolean" | "spread";
}

export interface JsxBlock {
  raw: string;
  name: string;
  /** Text between the component name and the tag close, verbatim. */
  propsSource: string;
  /** Verbatim children source, or null for self-closing tags. */
  children: string | null;
}

/** Scans `{…}` starting at `i` (which must be `{`), respecting strings. */
function scanBraces(src: string, i: number): number {
  let depth = 0;
  let quote: string | null = null;
  for (; i < src.length; i++) {
    const ch = src[i];
    if (quote) {
      if (ch === "\\") i++;
      else if (ch === quote) quote = null;
    } else if (ch === '"' || ch === "'" || ch === "`") {
      quote = ch;
    } else if (ch === "{") {
      depth++;
    } else if (ch === "}") {
      depth--;
      if (depth === 0) return i + 1;
    }
  }
  return -1;
}

/** Scans an opening tag from `<Name`; returns null if it never closes. */
function scanOpenTagWith(
  src: string,
  namePattern: RegExp,
): {
  end: number;
  selfClosing: boolean;
  name: string;
  propsSource: string;
} | null {
  const nameMatch = namePattern.exec(src);
  if (!nameMatch) return null;
  let quote: string | null = null;
  for (let i = nameMatch[0].length; i < src.length; i++) {
    const ch = src[i];
    if (quote) {
      if (ch === quote) quote = null;
    } else if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (ch === "{") {
      const end = scanBraces(src, i);
      if (end === -1) return null;
      i = end - 1;
    } else if (ch === ">") {
      const selfClosing = src[i - 1] === "/";
      return {
        end: i + 1,
        selfClosing,
        name: nameMatch[1],
        propsSource: src.slice(nameMatch[0].length, selfClosing ? i - 1 : i),
      };
    }
  }
  return null;
}

/** Component tags start with a capital; any-element scanning also takes
 * arbitrary HTML/XML names (used when splitting children into slots). */
const COMPONENT_NAME = /^<([A-Z][\w.]*)/;
const ANY_TAG_NAME = /^<([A-Za-z_:][A-Za-z0-9_.:-]*)(?=[\s/>])/;
const ANY_CLOSE_TAG = /^<\/([A-Za-z_:][A-Za-z0-9_.:-]*)\s*>/;

function escapeRegExp(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/**
 * Scans a full JSX element (`<Name …/>` or `<Name …>…</Name>`) at the start
 * of `src`, tracking nesting of same-named tags inside the children.
 */
function scanElementWith(src: string, namePattern: RegExp): JsxBlock | null {
  const open = scanOpenTagWith(src, namePattern);
  if (!open) return null;
  if (open.selfClosing) {
    return {
      raw: src.slice(0, open.end),
      name: open.name,
      propsSource: open.propsSource,
      children: null,
    };
  }
  const escapedName = escapeRegExp(open.name);
  const tagRe = new RegExp(`<${escapedName}(?=[\\s/>])|</${escapedName}\\s*>`, "g");
  tagRe.lastIndex = open.end;
  let depth = 1;
  let match: RegExpExecArray | null;
  while ((match = tagRe.exec(src))) {
    if (match[0].startsWith("</")) {
      depth--;
      if (depth === 0) {
        const end = match.index + match[0].length;
        return {
          raw: src.slice(0, end),
          name: open.name,
          propsSource: open.propsSource,
          children: src.slice(open.end, match.index),
        };
      }
    } else {
      const inner = scanOpenTagWith(src.slice(match.index), namePattern);
      if (inner) {
        if (!inner.selfClosing) depth++;
        tagRe.lastIndex = match.index + inner.end;
      }
    }
  }
  return null;
}

export function scanJsxBlock(src: string): JsxBlock | null {
  return scanElementWith(src, COMPONENT_NAME);
}

/** HTML elements with no closing tag, per the HTML spec. */
const VOID_ELEMENTS = new Set([
  "area",
  "base",
  "br",
  "col",
  "embed",
  "hr",
  "img",
  "input",
  "link",
  "meta",
  "param",
  "source",
  "track",
  "wbr",
]);

/** Scans a complete arbitrary HTML/XML element while requiring every nested
 * non-void element to close in the correct order. */
function scanArbitraryElement(src: string): JsxBlock | null {
  const open = scanOpenTagWith(src, ANY_TAG_NAME);
  if (!open) return null;
  if (open.selfClosing || VOID_ELEMENTS.has(open.name.toLowerCase())) {
    return {
      raw: src.slice(0, open.end),
      name: open.name,
      propsSource: open.propsSource,
      children: null,
    };
  }

  const stack = [open.name];
  let position = open.end;
  while (position < src.length) {
    const tagStart = src.indexOf("<", position);
    if (tagStart === -1) return null;
    const rest = src.slice(tagStart);

    if (rest.startsWith("<!--")) {
      const commentEnd = src.indexOf("-->", tagStart + 4);
      if (commentEnd === -1) return null;
      position = commentEnd + 3;
      continue;
    }

    const close = ANY_CLOSE_TAG.exec(rest);
    if (close) {
      if (close[1] !== stack[stack.length - 1]) return null;
      stack.pop();
      position = tagStart + close[0].length;
      if (stack.length === 0) {
        return {
          raw: src.slice(0, position),
          name: open.name,
          propsSource: open.propsSource,
          children: src.slice(open.end, tagStart),
        };
      }
      continue;
    }

    const nested = scanOpenTagWith(rest, ANY_TAG_NAME);
    if (!nested) {
      position = tagStart + 1;
      continue;
    }
    if (!nested.selfClosing && !VOID_ELEMENTS.has(nested.name.toLowerCase())) {
      stack.push(nested.name);
    }
    position = tagStart + nested.end;
  }
  return null;
}

/** Like `scanJsxBlock`, but also matches arbitrary HTML/XML elements. */
export function scanAnyElement(src: string): JsxBlock | null {
  return scanArbitraryElement(src);
}

/** Elements that read as standalone blocks when they open a line; anything
 * else (`<kbd>`, `<abbr>`, …) stays inline even at a line start, matching how
 * CommonMark distinguishes HTML blocks from inline HTML. */
export const BLOCK_HTML_TAGS = new Set([
  "address",
  "article",
  "aside",
  "audio",
  "blockquote",
  "details",
  "dialog",
  "div",
  "dl",
  "fieldset",
  "figcaption",
  "figure",
  "footer",
  "form",
  "h1",
  "h2",
  "h3",
  "h4",
  "h5",
  "h6",
  "header",
  "hgroup",
  "hr",
  "iframe",
  "main",
  "nav",
  "ol",
  "p",
  "pre",
  "script",
  "section",
  "style",
  "table",
  "ul",
  "video",
]);

/** Scans an arbitrary HTML/XML element at the start of `src`: paired tags
 * (with nesting), self-closing tags, and HTML void elements without a slash. */
export function scanHtmlElement(src: string): JsxBlock | null {
  return scanArbitraryElement(src);
}

/** Value of a tag's `slot="…"` attribute, or null when absent/dynamic. */
export function slotAttr(propsSource: string): string | null {
  const match = /(?:^|\s)slot\s*=\s*(?:"([^"]*)"|'([^']*)')/.exec(propsSource);
  return match ? (match[1] ?? match[2] ?? null) : null;
}

/**
 * One extractable chunk of a named slot's content. `markdown` pieces are
 * editable rich content (Fragment innards, or a component element that
 * carries the slot attribute itself); `raw` pieces are HTML elements with a
 * slot attribute, preserved verbatim.
 */
export interface SlotPiece {
  kind: "markdown" | "raw";
  text: string;
}

export interface SlotBuckets {
  /** Default-slot markdown source (everything not routed to a named slot). */
  defaultContent: string;
  named: { name: string; pieces: SlotPiece[] }[];
}

/**
 * Splits a component's children source into the default slot and named-slot
 * buckets. Top-level elements with a literal `slot="…"` attribute feed the
 * named buckets: `<Fragment slot="x">` contributes its children as markdown,
 * a capitalized component contributes its whole tag as markdown (it keeps its
 * slot prop), and a lowercase HTML element is preserved verbatim. Everything
 * else stays in the default flow.
 */
export function splitSlots(children: string | null): SlotBuckets {
  const buckets: SlotBuckets = { defaultContent: "", named: [] };
  if (children === null) return buckets;
  const bucket = (name: string) => {
    let entry = buckets.named.find((n) => n.name === name);
    if (!entry) {
      entry = { name, pieces: [] };
      buckets.named.push(entry);
    }
    return entry;
  };
  let i = 0;
  while (i < children.length) {
    const offset = children.slice(i).search(/<[A-Za-z]/);
    if (offset === -1) {
      buckets.defaultContent += children.slice(i);
      break;
    }
    buckets.defaultContent += children.slice(i, i + offset);
    i += offset;
    const el = scanAnyElement(children.slice(i));
    const name = el ? slotAttr(el.propsSource) : null;
    if (!el || name === null) {
      // No slot attribute (or not a well-formed element): default flow.
      const len = el ? el.raw.length : 1;
      buckets.defaultContent += children.slice(i, i + len);
      i += len;
      continue;
    }
    if (el.name === "Fragment") {
      bucket(name).pieces.push({ kind: "markdown", text: el.children ?? "" });
    } else if (/^[A-Z]/.test(el.name)) {
      bucket(name).pieces.push({ kind: "markdown", text: el.raw });
    } else {
      bucket(name).pieces.push({ kind: "raw", text: el.raw });
    }
    i += el.raw.length;
  }
  return buckets;
}

/**
 * Removes the common leading indentation from every non-empty line. Slot
 * children are usually written indented inside their component tag; markdown
 * would read 4+ spaces as a code block and keep `  <Tag>` lines out of block
 * tokenizers (which only match at line starts), so slot content is dedented
 * before tokenizing. Nested components dedent their own children in turn.
 */
export function dedent(text: string): string {
  const lines = text.split("\n");
  let indent: number | null = null;
  for (const line of lines) {
    if (line.trim() === "") continue;
    const width = /^[ \t]*/.exec(line)![0].length;
    indent = indent === null ? width : Math.min(indent, width);
  }
  if (indent === null || indent === 0) return text;
  return lines.map((line) => (line.trim() === "" ? line : line.slice(indent!))).join("\n");
}

/**
 * Rebuilds a children string from per-slot sources (inline-chip editing).
 * Named content already shaped as a single element carrying its own
 * `slot="…"` attribute is kept as-is; anything else wraps in
 * `<Fragment slot="…">`. Returns null when every slot is empty.
 */
export function assembleSlotChildren(
  defaultContent: string,
  named: { name: string; text: string }[],
): string | null {
  const parts: string[] = [];
  if (defaultContent.trim() !== "") parts.push(defaultContent);
  for (const { name, text } of named) {
    if (text.trim() === "") continue;
    const el = scanAnyElement(text.trim());
    if (el && el.raw === text.trim() && slotAttr(el.propsSource) === name) {
      parts.push(text.trim());
    } else {
      parts.push(`<Fragment slot="${name}">${text}</Fragment>`);
    }
  }
  return parts.length === 0 ? null : parts.join("");
}

/** Parses a tag's props source into fields; null when it isn't form-safe. */
export function parseProps(source: string): MdxProp[] | null {
  const props: MdxProp[] = [];
  let i = 0;
  while (i < source.length) {
    if (/\s/.test(source[i])) {
      i++;
      continue;
    }
    if (source[i] === "{") {
      const end = scanBraces(source, i);
      if (end === -1) return null;
      const inner = source.slice(i + 1, end - 1).trim();
      if (!inner.startsWith("...")) return null;
      props.push({ name: "", value: inner, kind: "spread" });
      i = end;
      continue;
    }
    const name = /^[A-Za-z_][\w:-]*/.exec(source.slice(i));
    if (!name) return null;
    i += name[0].length;
    while (i < source.length && /\s/.test(source[i])) i++;
    if (source[i] !== "=") {
      props.push({ name: name[0], value: "true", kind: "boolean" });
      continue;
    }
    i++;
    while (i < source.length && /\s/.test(source[i])) i++;
    const ch = source[i];
    if (ch === '"' || ch === "'") {
      const close = source.indexOf(ch, i + 1);
      if (close === -1) return null;
      props.push({ name: name[0], value: source.slice(i + 1, close), kind: "string" });
      i = close + 1;
    } else if (ch === "{") {
      const end = scanBraces(source, i);
      if (end === -1) return null;
      props.push({ name: name[0], value: source.slice(i + 1, end - 1), kind: "expression" });
      i = end;
    } else {
      return null;
    }
  }
  return props;
}

function serializeProp(prop: MdxProp): string {
  switch (prop.kind) {
    case "spread":
      return `{${prop.value}}`;
    case "boolean":
      return prop.value === "true" ? prop.name : `${prop.name}={${prop.value}}`;
    case "string":
      return prop.value.includes('"')
        ? `${prop.name}='${prop.value}'`
        : `${prop.name}="${prop.value}"`;
    default:
      return `${prop.name}={${prop.value}}`;
  }
}

/** Rebuilds a component's source after form edits. */
export function serializeJsx(name: string, props: MdxProp[], children: string | null): string {
  const kept = props.filter((p) => p.kind === "boolean" || p.kind === "spread" || p.value !== "");
  const propsPart = kept.length ? " " + kept.map(serializeProp).join(" ") : "";
  if (children === null) return `<${name}${propsPart} />`;
  return `<${name}${propsPart}>${children}</${name}>`;
}

export interface ImportInfo {
  /** Imported bindings (default and named, using local alias names). */
  names: string[];
  /** Module specifier, e.g. `../components/CaptionedImage.astro`. */
  spec: string | null;
}

export function importInfo(statement: string): ImportInfo {
  const match =
    /^import\s+(?:([A-Za-z_$][\w$]*)\s*,?\s*)?(?:\{([^}]*)\})?\s*(?:from\s+)?['"]([^'"]+)['"]/.exec(
      statement.replace(/\s+/g, " "),
    );
  if (!match) return { names: [], spec: null };
  const names: string[] = [];
  if (match[1]) names.push(match[1]);
  if (match[2]) {
    for (const part of match[2].split(",")) {
      const binding = part.trim();
      if (binding === "") continue;
      const alias = /\bas\s+([A-Za-z_$][\w$]*)$/.exec(binding);
      names.push(alias ? alias[1] : binding);
    }
  }
  return { names, spec: match[3] };
}

/** Collects import statements (including multi-line named imports). */
export function extractImports(markdown: string): string[] {
  const statements: string[] = [];
  const lines = markdown.split("\n");
  for (let i = 0; i < lines.length; i++) {
    if (!/^import\s/.test(lines[i])) continue;
    let statement = lines[i];
    while (
      (statement.match(/\{/g)?.length ?? 0) > (statement.match(/\}/g)?.length ?? 0) &&
      i + 1 < lines.length
    ) {
      statement += "\n" + lines[++i];
    }
    statements.push(statement);
  }
  return statements;
}

/**
 * Splits the leading import block from an MDX body: import statements (and
 * blank lines between them) up to the first other content. Mid-document
 * imports stay in the body — restricting to the leading block means fenced
 * code that happens to contain `import` lines is never touched.
 */
export function splitLeadingImports(markdown: string): { imports: string[]; body: string } {
  const lines = markdown.split("\n");
  const imports: string[] = [];
  let consumed = 0;
  for (let i = 0; i < lines.length; i++) {
    if (lines[i].trim() === "") continue;
    if (!/^import\s/.test(lines[i])) break;
    let statement = lines[i];
    while (
      (statement.match(/\{/g)?.length ?? 0) > (statement.match(/\}/g)?.length ?? 0) &&
      i + 1 < lines.length
    ) {
      statement += "\n" + lines[++i];
    }
    imports.push(statement);
    consumed = i + 1;
  }
  if (imports.length === 0) return { imports, body: markdown };
  return { imports, body: lines.slice(consumed).join("\n").replace(/^\n+/, "") };
}

/** Resolves `./x` / `../x` against the directory of `filePath`; null for bare
 * or aliased specifiers we can't locate. */
export function resolveImportPath(filePath: string, spec: string): string | null {
  if (!spec.startsWith("./") && !spec.startsWith("../")) return null;
  const segments = filePath.split("/").slice(0, -1);
  for (const part of spec.split("/")) {
    if (part === "." || part === "") continue;
    if (part === "..") segments.pop();
    else segments.push(part);
  }
  return segments.join("/");
}
