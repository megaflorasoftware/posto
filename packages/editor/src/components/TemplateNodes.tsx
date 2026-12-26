import { Node, nodeInputRule, nodePasteRule } from "@tiptap/core";
import { ReactNodeViewRenderer } from "@tiptap/react";

import type { TemplateTags } from "@posto/core/project/project";
import {
  findTemplates,
  nextInline,
  scanInline,
  scanTemplateBlock,
  scanUnknownBlock,
} from "../templateTags";
import { createSourceChipView } from "./HtmlNodes";

/*
 * Template tags in Markdown, such as Hugo's `{{< figure >}}`, survive the
 * round-trip as they're written. As text they'd be escaped, and the site
 * wouldn't build.
 */

function chipLabel(source: string): string {
  return /[\w./-]+/.exec(source)?.[0] ?? "Template";
}

const TemplateInline = Node.create<{ tags: TemplateTags }>({
  name: "templateInline",
  addOptions: () => ({ tags: { openings: [], verbatim: [] } }),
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
    const { tags } = this.options;
    return [
      nodeInputRule({
        find: (text) => {
          const last = findTemplates(text, tags).pop();
          if (!last || last.index + last.source.length !== text.length) return null;
          return { index: last.index, text: last.source, data: last };
        },
        type: this.type,
        getAttributes: (match) => ({ source: match.data?.source ?? match[0] }),
      }),
    ];
  },
  addPasteRules() {
    const { tags } = this.options;
    return [
      nodePasteRule({
        find: (text) =>
          findTemplates(text, tags).map(({ index, source }) => ({
            index,
            text: source,
            data: { source },
          })),
        type: this.type,
        getAttributes: (match) => ({ source: match.data?.source ?? match[0] }),
      }),
    ];
  },
  parseMarkdown: (token, helpers) => helpers.createNode("templateInline", { source: token.raw }),
  renderMarkdown: (node) => String(node.attrs?.source ?? ""),
});

const TemplateBlock = Node.create<{ tags: TemplateTags }>({
  name: "templateBlock",
  addOptions: () => ({ tags: { openings: [], verbatim: [] } }),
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
  parseMarkdown: (token, helpers) =>
    helpers.createNode("templateBlock", { source: (token.raw ?? "").trimEnd() }),
  renderMarkdown: (node) => String(node.attrs?.source ?? ""),
});

/** The nodes for the template tags a site has. */
export function templateNodes(tags: TemplateTags) {
  if (tags.openings.length === 0 && !tags.unknown) return [];
  // The tokenizers of an extension can't read its options.
  const inline = TemplateInline.configure({ tags }).extend({
    markdownTokenizer: {
      name: "templateInline",
      level: "inline",
      start: (src: string) => nextInline(src, tags),
      tokenize: (src: string) => {
        const raw = scanInline(src, tags);
        return raw ? { type: "templateInline", raw } : undefined;
      },
    },
  });
  const block = TemplateBlock.configure({ tags }).extend({
    markdownTokenizer: {
      name: "templateBlock",
      level: "block",
      // One in the middle of a paragraph doesn't end it.
      start: () => -1,
      tokenize: (src: string) => {
        const raw = scanUnknownBlock(src, tags) ?? scanTemplateBlock(src, tags);
        return raw ? { type: "templateBlock", raw } : undefined;
      },
    },
  });
  return [block, inline];
}
