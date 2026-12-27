import { Markdown } from "@tiptap/markdown";
import { Marked, type marked } from "marked";

/** Markdown with a parser of its own. An editor adds the syntax of its nodes to
 * the parser, and the one that they'd share would keep that for the next site,
 * which has other template tags. */
export function ownMarkdown() {
  return Markdown.configure({ marked: new Marked() as unknown as typeof marked });
}
