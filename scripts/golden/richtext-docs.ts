// Small builders for the TipTap JSON documents the golden cases start from.

import type { JSONContent } from "@tiptap/core";
import { Editor } from "@tiptap/core";

import { editorExtensions } from "./richtext-harness";

type Inline = JSONContent | string;
type Mark = { type: string; attrs?: Record<string, unknown> };

export const B: Mark = { type: "bold" };
export const I: Mark = { type: "italic" };
export const S: Mark = { type: "strike" };
export const C: Mark = { type: "code" };
export const L = (href: string, target: string | null = null): Mark => ({
  type: "link",
  attrs: { href, target },
});

export function t(text: string, ...marks: Mark[]): JSONContent {
  return marks.length > 0 ? { type: "text", text, marks } : { type: "text", text };
}

function inline(children: Inline[]): JSONContent[] | undefined {
  const content = children
    .filter((child) => child !== "")
    .map((child) => (typeof child === "string" ? t(child) : child));
  return content.length > 0 ? content : undefined;
}

function node(type: string, attrs: Record<string, unknown> | null, content?: JSONContent[]) {
  const result: JSONContent = { type };
  if (attrs) result.attrs = attrs;
  if (content && content.length > 0) result.content = content;
  return result;
}

export const p = (...children: Inline[]) => node("paragraph", null, inline(children));
export const h = (level: number, ...children: Inline[]) =>
  node("heading", { level }, inline(children));
export const bq = (...blocks: JSONContent[]) => node("blockquote", null, blocks);
export const li = (...blocks: JSONContent[]) => node("listItem", null, blocks);
export const ul = (...items: JSONContent[]) => node("bulletList", null, items);
export const ol = (start: number | null, ...items: JSONContent[]) =>
  node("orderedList", start === null ? null : { start }, items);
/** A list item holding one paragraph of text plus optional nested lists. */
export const item = (text: Inline | Inline[], ...nested: JSONContent[]) =>
  li(p(...(Array.isArray(text) ? text : [text])), ...nested);
export const code = (text: string, language: string | null = null) =>
  node("codeBlock", language ? { language } : null, text ? [t(text)] : undefined);
export const hr = () => node("horizontalRule", null);
export const br = () => node("hardBreak", null);
export const img = (src: string, alt: string | null = null) => node("image", { src, alt });
export const bimg = (src: string, alt: string | null = null) => node("blockImage", { src, alt });
export const hInline = (source: string) => node("htmlInline", { source });
export const hBlock = (source: string) => node("htmlBlock", { source });
export const rawInline = (source: string) => node("mdxRawInline", { source });
export const rawBlock = (source: string) => node("mdxRawBlock", { source });
export const imp = (statement: string) => node("mdxImport", { statement });
export const slot = (name: string | null, ...blocks: JSONContent[]) =>
  node("mdxSlot", { slot: name }, blocks.length > 0 ? blocks : [p()]);
export const comp = (name: string, slots: JSONContent[], raw: string | null = null) =>
  node("mdxComponent", { name, props: [], propsSource: "", raw }, slots);
export const doc = (...blocks: JSONContent[]): JSONContent => ({ type: "doc", content: blocks });

/** Parses Markdown with the app's own extensions and returns its JSON, so
 * complex MDX inputs can be written as source. The case itself still starts
 * from this JSON. */
export function fromMarkdown(markdown: string, mdx: boolean): JSONContent {
  const editor = new Editor({
    extensions: editorExtensions(mdx),
    content: markdown,
    contentType: "markdown",
  });
  const json = editor.getJSON();
  editor.destroy();
  return json;
}
