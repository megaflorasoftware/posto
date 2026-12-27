import type { TemplateTags } from "@posto/core/project/project";

/** Hugo's shortcodes, and the tags of Liquid and Nunjucks. A site has those
 * that Rust says. */
const FORMS = [
  { open: "{{<", close: ">}}" },
  { open: "{{%", close: "%}}" },
  { open: "{{{", close: "}}}" },
  { open: "{{", close: "}}" },
  { open: "{%", close: "%}" },
  { open: "{#", close: "#}" },
];

interface Tag {
  raw: string;
  open: string;
  /** The first word in it, with the `/` of a closing shortcode. */
  name: string;
}

function scanTag(source: string, tags: TemplateTags): Tag | null {
  const used = FORMS.filter(({ open }) => tags.openings.includes(open));
  const form = used.find(({ open }) => source.startsWith(open));
  if (!form) return null;
  let quote: string | null = null;
  for (let at = form.open.length; at < source.length; at += 1) {
    const char = source[at];
    if (quote) {
      if (char === "\\" && quote !== "`") at += 1;
      else if (char === quote) quote = null;
    } else if (source.startsWith(form.close, at)) {
      const raw = source.slice(0, at + form.close.length);
      const inner = raw.slice(form.open.length, -form.close.length);
      const name = /^-?\s*(\/?)\s*([\w./-]*)/.exec(inner);
      return { raw, open: form.open, name: name ? name[1] + name[2] : "" };
    } else if (form.open !== "{#" && (char === '"' || char === "`")) {
      quote = char;
    }
  }
  return null;
}

function matchAny(patterns: string[] | undefined, source: string): RegExpExecArray | null {
  for (const pattern of patterns ?? []) {
    const match = new RegExp(`^(?:${pattern})`).exec(source);
    if (match?.[0]) return match;
  }
  return null;
}

/** The block of unknown syntax that `source` starts with: up to the line that
 * ends it, or all that's left. */
export function scanUnknownBlock(source: string, tags: TemplateTags): string | null {
  const lines = source.split("\n");
  const match = matchAny(tags.unknown?.blocks, lines[0]);
  if (!match) return null;
  if (match[1] === undefined) return lines[0];
  let isCode = false;
  // Blocks in it that the same line ends.
  let inside = 0;
  for (let at = 1; at < lines.length; at += 1) {
    const line = lines[at].trim();
    if (/^(```|~~~)/.test(line)) isCode = !isCode;
    if (isCode) continue;
    if (line === match[1]) {
      if (inside === 0) return lines.slice(0, at + 1).join("\n");
      inside -= 1;
    } else if (matchAny(tags.unknown?.blocks, line)?.[1] === match[1]) {
      inside += 1;
    }
  }
  return source;
}

function scanUnknown(source: string, tags: TemplateTags): string | null {
  return matchAny(tags.unknown?.inline, source)?.[0] ?? null;
}

/** Where the next template or unknown syntax among text can start. */
export function nextInline(source: string, tags: TemplateTags): number {
  const starts = (tags.unknown?.inline ?? []).map((pattern) => source.search(new RegExp(pattern)));
  const found = [source.search(/\{[{%#]/), ...starts].filter((at) => at !== -1);
  return found.length > 0 ? Math.min(...found) : -1;
}

/** The template or unknown syntax among text that `source` starts with. */
export function scanInline(source: string, tags: TemplateTags): string | null {
  return scanTemplate(source, tags) ?? scanUnknown(source, tags);
}

/** The template tag that `source` starts with. What's between two tags is part
 * of it when it isn't Markdown. */
export function scanTemplate(source: string, tags: TemplateTags): string | null {
  const tag = scanTag(source, tags);
  if (!tag) return null;
  const isShortcode = tag.open === "{{<";
  if (
    isShortcode ? /^\/|^$/.test(tag.name) : tag.open !== "{%" || !tags.verbatim.includes(tag.name)
  ) {
    return tag.raw;
  }
  if (isShortcode && /\/\s*>}}$/.test(tag.raw)) return tag.raw;
  const end = isShortcode ? `/${tag.name}` : `end${tag.name}`;
  let depth = 0;
  let at = tag.raw.length;
  while ((at = source.indexOf(tag.open, at)) !== -1) {
    const next = scanTag(source.slice(at), tags);
    if (!next) break;
    at += next.raw.length;
    if (next.name === end) {
      if (depth === 0) return source.slice(0, at);
      depth -= 1;
    } else if (next.name === tag.name) {
      depth += 1;
    }
  }
  return tag.raw;
}

/** The template that's a paragraph of its own at the start of `source`. */
export function scanTemplateBlock(source: string, tags: TemplateTags): string | null {
  const raw = scanTemplate(source, tags);
  if (!raw) return null;
  const after = source.slice(raw.length);
  // Content with empty lines in it is never part of a paragraph.
  const ends = /\n[ \t]*\n/.test(raw) ? /^[ \t]*(\n|$)/ : /^[ \t]*(\n[ \t]*(\n|$)|$)/;
  return ends.test(after) ? raw : null;
}

/** The templates in a text, with their places. */
export function findTemplates(
  text: string,
  tags: TemplateTags,
): { index: number; source: string }[] {
  const found = [];
  let at = 0;
  while ((at = text.indexOf("{", at)) !== -1) {
    const source = scanTemplate(text.slice(at), tags);
    if (source) found.push({ index: at, source });
    at += source?.length ?? 1;
  }
  return found;
}
