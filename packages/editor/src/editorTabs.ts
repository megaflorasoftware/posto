import type { FileEntry } from "@posto/ipc";
import type { Collection } from "@posto/core/site/config";
import { dataDocumentFormat, holdsFields } from "@posto/core/project/dataDocument";
import { parseFile } from "@posto/core/site/frontmatter";

export type EditorTab = "content" | "raw";

export function defaultEditorTabForFile(
  filePath: string,
  dataEntry?: FileEntry["dataEntry"],
): EditorTab {
  // A data file that isn't an entry has no other tab.
  const isData = dataEntry !== undefined || dataDocumentFormat(filePath) !== null;
  return isData || MARKDOWN.test(filePath) ? "content" : "raw";
}

const MARKDOWN = /\.(md|mdx|markdown)$/i;

/** Other text that can have a body or frontmatter, as Rust knows it. */
const TEXT = /\.(html?|njk|liquid|webc|hbs|mustache|ejs|pug|txt|rst|csv)$/i;

/** Whether an entry's file has nothing for a form. All of a data file has to be
 * fields, and text of a type that Posto doesn't know has to start with them. */
function hasNoFields(filePath: string, content: string): boolean {
  const format = dataDocumentFormat(filePath);
  if (format) return !holdsFields(content, format);
  if (MARKDOWN.test(filePath)) return parseFile(content).error !== undefined;
  if (TEXT.test(filePath)) return false;
  const { hadFrontmatter, error } = parseFile(content);
  return !hadFrontmatter || error !== undefined;
}

export function editorTabsForFile(input: {
  filePath: string | null;
  fileContent: string;
  entry: Collection | null;
  dataEntry?: FileEntry["dataEntry"];
  developerMode?: boolean;
  /** The form only shows some of its values (`needsRaw`). */
  needsRaw?: boolean;
}): EditorTab[] {
  if (!input.filePath) return [];
  const showForm = input.entry !== null || MARKDOWN.test(input.filePath);
  if (!showForm) return ["raw"];
  // Raw source is normally a developer-only escape hatch, but malformed
  // frontmatter cannot be repaired through the form editor. Open only the raw
  // view in that case so every user has a recovery path.
  if (
    !input.dataEntry &&
    !input.entry?.dataFile &&
    hasNoFields(input.filePath, input.fileContent)
  ) {
    return ["raw"];
  }
  const offersRaw = input.developerMode === true || input.needsRaw === true;
  return ["content", ...(offersRaw ? (["raw"] as const) : [])];
}

export function resolveEditorTab(tabs: EditorTab[], requested: EditorTab): EditorTab {
  if (tabs.includes(requested)) return requested;
  if (tabs.includes("content")) return "content";
  return tabs[0] ?? "raw";
}
