import { Node, nodeInputRule, nodePasteRule } from "@tiptap/core";
import { ReactNodeViewRenderer } from "@tiptap/react";

import { findTemplates, scanTemplate, scanTemplateBlock } from "../templateTags";
import { createSourceChipView } from "./HtmlNodes";

/*
 * Template tags in Markdown, such as Hugo's `{{< figure >}}`, survive the
 * round-trip as they're written. As text they'd be escaped, and the site
 * wouldn't build.
 */

function chipLabel(source: string): string {
  return /[\w./-]+/.exec(source)?.[0] ?? "Template";
}

export const TemplateInline = Node.create({
  name: "templateInline",
  group: "inline",
  inline: true,
  atom: true,
  addAttributes() {
    return { source: { default: "" } };
  },
  parseHTML() {
    return [{ tag: "span[data-template-inline]" }];
  },
  renderHTML() {
    return ["span", { "data-template-inline": "" }];
  },
  addNodeView() {
    return ReactNodeViewRenderer(createSourceChipView(true, "Template", chipLabel));
  },
  addInputRules() {
    return [
      nodeInputRule({
        find: (text) => {
          const last = findTemplates(text).pop();
          if (!last || last.index + last.source.length !== text.length) return null;
          return { index: last.index, text: last.source, data: last };
        },
        type: this.type,
        getAttributes: (match) => ({ source: match.data?.source ?? match[0] }),
      }),
    ];
  },
  addPasteRules() {
    return [
      nodePasteRule({
        find: (text) =>
          findTemplates(text).map(({ index, source }) => ({
            index,
            text: source,
            data: { source },
          })),
        type: this.type,
        getAttributes: (match) => ({ source: match.data?.source ?? match[0] }),
      }),
    ];
  },
  markdownTokenizer: {
    name: "templateInline",
    level: "inline",
    start: (src: string) => src.search(/\{[{%#]/),
    tokenize: (src: string) => {
      const raw = scanTemplate(src);
      return raw ? { type: "templateInline", raw } : undefined;
    },
  },
  parseMarkdown: (token, helpers) => helpers.createNode("templateInline", { source: token.raw }),
  renderMarkdown: (node) => String(node.attrs?.source ?? ""),
});

export const TemplateBlock = Node.create({
  name: "templateBlock",
  group: "block",
  atom: true,
  addAttributes() {
    return { source: { default: "" } };
  },
  parseHTML() {
    return [{ tag: "div[data-template-block]" }];
  },
  renderHTML() {
    return ["div", { "data-template-block": "" }];
  },
  addNodeView() {
    return ReactNodeViewRenderer(createSourceChipView(false, "Template", chipLabel));
  },
  markdownTokenizer: {
    name: "templateBlock",
    level: "block",
    // One in the middle of a paragraph doesn't end it.
    start: () => -1,
    tokenize: (src: string) => {
      const raw = scanTemplateBlock(src);
      return raw ? { type: "templateBlock", raw } : undefined;
    },
  },
  parseMarkdown: (token, helpers) =>
    helpers.createNode("templateBlock", { source: (token.raw ?? "").trimEnd() }),
  renderMarkdown: (node) => String(node.attrs?.source ?? ""),
});

export const templateNodes = [TemplateBlock, TemplateInline];
