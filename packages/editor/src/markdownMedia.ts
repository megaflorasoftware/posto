import { relativeMediaPath } from "@posto/core/pagescms/config";
import { addressInDocument, staticAddress, type SiteLayout } from "@posto/core/media/layout";
import { normalizeFilePath } from "./filePaths";

export type MarkdownMediaKind = "image" | "audio" | "video" | "link";

export interface MarkdownMediaPick {
  outputPath: string;
  /** Absolute source file used to derive a document-relative path at drop time. */
  sourcePath?: string;
  label: string;
  kind: MarkdownMediaKind;
  alt?: string;
  /** Present when the image came from a metadata-backed media library. */
  library?: { collection: string; entryId: string };
}

const IMAGE_EXTENSIONS = new Set([
  "apng",
  "avif",
  "bmp",
  "gif",
  "ico",
  "jfif",
  "jpeg",
  "jpg",
  "pjp",
  "pjpeg",
  "png",
  "svg",
  "tif",
  "tiff",
  "webp",
]);
const AUDIO_EXTENSIONS = new Set(["aac", "flac", "m4a", "mp3", "oga", "ogg", "opus", "wav"]);
const VIDEO_EXTENSIONS = new Set(["avi", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg", "ogv", "webm"]);

function extension(path: string): string {
  const name = path.split(/[\\/]/).pop() ?? "";
  return name.includes(".") ? name.slice(name.lastIndexOf(".") + 1).toLowerCase() : "";
}

export function markdownMediaKind(path: string): MarkdownMediaKind {
  const ext = extension(path);
  if (IMAGE_EXTENSIONS.has(ext)) return "image";
  if (AUDIO_EXTENSIONS.has(ext)) return "audio";
  if (VIDEO_EXTENSIONS.has(ext)) return "video";
  return "link";
}

/** An absolute path relative to the site, or null outside of it. */
function siteRelative(root: string, absolutePath: string): string | null {
  const start = `${normalizeFilePath(root).replace(/\/+$/, "")}/`;
  const path = normalizeFilePath(absolutePath);
  const windows = /^[A-Za-z]:\//.test(start) || start.startsWith("//");
  const given = path.slice(0, start.length);
  const inside = windows ? given.toLowerCase() === start.toLowerCase() : given === start;
  return inside ? path.slice(start.length) : null;
}

/** The address the site serves a file at, or null when it doesn't serve it as
 * it is. */
export function staticOutputPath(
  root: string,
  absolutePath: string,
  layout: SiteLayout,
): string | null {
  const path = siteRelative(root, absolutePath);
  return path === null ? null : staticAddress(layout, path);
}

/** Returns what a Markdown/MDX document should store for an on-disk asset: its
 * address if it has one, else its path from the document. */
export function markdownMediaOutputPath(
  root: string,
  documentPath: string,
  absolutePath: string,
  layout: SiteLayout,
): string {
  const document = siteRelative(root, documentPath);
  const path = siteRelative(root, absolutePath);
  const address =
    document !== null && path !== null ? addressInDocument(layout, document, path) : null;
  return address ?? relativeMediaPath(documentPath, absolutePath);
}

function escapeHtmlAttribute(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/"/g, "&quot;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

export function markdownMediaHtml(pick: MarkdownMediaPick): string | null {
  const src = escapeHtmlAttribute(pick.outputPath);
  if (pick.kind === "audio") return `<audio controls src="${src}"></audio>`;
  if (pick.kind === "video") return `<video controls src="${src}"></video>`;
  return null;
}

export function markdownMediaEditorContent(pick: MarkdownMediaPick): Record<string, unknown> {
  if (pick.kind === "image") {
    return {
      type: "image",
      attrs: { src: pick.outputPath, alt: pick.alt ?? pick.label },
    };
  }
  const html = markdownMediaHtml(pick);
  if (html) return { type: "htmlBlock", attrs: { source: html } };
  return {
    type: "text",
    text: pick.label,
    marks: [{ type: "link", attrs: { href: pick.outputPath } }],
  };
}
