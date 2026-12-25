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
