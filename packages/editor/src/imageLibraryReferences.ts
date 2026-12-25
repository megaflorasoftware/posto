import { layoutOf, type SiteLayout } from "@posto/core/media/layout";
import type {
  ContentEntry,
  Field,
  MediaEntry,
  MediaLibrary,
  PagesConfig,
} from "@posto/core/pagescms/config";
import {
  expandMediaEntry,
  mediaInputPath,
  mediaOutputPath,
  resolveMediaForValue,
} from "@posto/core/pagescms/config";
import {
  parseFile,
  requireEditable,
  serializeFile,
  setValue,
  type ValuePath,
} from "@posto/core/pagescms/frontmatter";
import {
  dataDocumentEntries,
  dataEntryValues,
  parseDataDocument,
  serializeDataDocument,
  setDataValue,
} from "@posto/core/project/dataDocument";
import { isRemoteMediaUrl } from "@posto/core/media/sources";
import { invoke, type FileGroup } from "@posto/ipc";
import { markdownMediaOutputPath } from "./markdownMedia";

export interface ImageLibraryRelocation {
  oldEntryId: string;
  newEntryId: string;
  oldImagePath: string;
  newImagePath: string;
  newAlt?: string;
}

export interface ImageLibraryReferenceUpdatePlan {
  writes: Array<{ path: string; previous: string; content: string }>;
  replacements: number;
}

const IMAGE_NAME = /^(src|image|img|imgsrc)$/i;
const REFERENCE_READ_CONCURRENCY = 8;

export async function mapWithConcurrency<T, Result>(
  items: T[],
  concurrency: number,
  task: (item: T) => Promise<Result>,
): Promise<Result[]> {
  const results: Result[] = [];
  let nextIndex = 0;
  let failed = false;
  let failure: unknown;
  const worker = async () => {
    while (!failed && nextIndex < items.length) {
      const index = nextIndex;
      nextIndex += 1;
      try {
        results[index] = await task(items[index]);
      } catch (error) {
        failed = true;
        failure = error;
      }
    }
  };
  await Promise.all(Array.from({ length: Math.min(concurrency, items.length) }, () => worker()));
  if (failed) throw failure;
  return results;
}

function valueAt(root: unknown, path: ValuePath): unknown {
  let value = root;
  for (const key of path) {
    if (value === null || typeof value !== "object") return undefined;
    value = (value as Record<string | number, unknown>)[key];
  }
  return value;
}

/** Whether a schema field can hold a media path that references should follow. */
export function isImageValueField(field: Field): boolean {
  return field.type === "image" || IMAGE_NAME.test(field.name);
}

/** The site's content files with the collection each belongs to, once each. */
export function filesWithEntries(
  config: PagesConfig,
  groups: FileGroup[],
): Array<{ path: string; entry: ContentEntry }> {
  const names = new Map<string, string>();
  for (const group of groups) {
    for (const file of group.files) {
      if (file.collection && !names.has(file.path)) names.set(file.path, file.collection);
    }
  }
  return [...names].flatMap(([path, name]) => {
    const entry = config.content.find((candidate) => candidate.name === name);
    return entry ? [{ path, entry }] : [];
  });
}

function defaultLibraryMedia(library: MediaLibrary): MediaEntry {
  const input = library.base.replace(/^\.\//, "").replace(/^\/+|\/+$/g, "");
  return { name: `library:${library.collection}`, input, output: `/${input}` };
}

function outputReplacement(
  current: string,
  field: Field,
  values: Record<string, unknown>,
  root: string,
  config: PagesConfig,
  library: MediaLibrary,
  relocations: ImageLibraryRelocation[],
): string | null {
  const media =
    resolveMediaForValue(config, field, current, values) ?? defaultLibraryMedia(library);
  const oldAbsolute = mediaInputPath(root, media, current);
  const relocation = relocations.find((candidate) => candidate.oldImagePath === oldAbsolute);
  if (!relocation) return null;
  return mediaOutputPath(root, media, relocation.newImagePath);
}

function fieldUpdates(
  fields: Field[],
  values: Record<string, unknown>,
  basePath: ValuePath,
  root: string,
  config: PagesConfig,
  library: MediaLibrary,
  relocations: ImageLibraryRelocation[],
): Array<{ path: ValuePath; value: string }> {
  const updates: Array<{ path: ValuePath; value: string }> = [];
  const entryIds = new Map(relocations.map((item) => [item.oldEntryId, item.newEntryId]));

  const visit = (field: Field, path: ValuePath, listItem = false) => {
    const value = valueAt(values, path.slice(basePath.length));
    if (field.list && !listItem) {
      if (Array.isArray(value)) {
        value.forEach((_item, index) => visit(field, [...path, index], true));
      }
      return;
    }
    if (field.fields?.length) {
      for (const child of field.fields) visit(child, [...path, child.name]);
      return;
    }
    if (typeof value !== "string") return;
    if (field.type === "reference" && field.options?.collection === library.collection) {
      const replacement = entryIds.get(value);
      if (replacement && replacement !== value) updates.push({ path, value: replacement });
      return;
    }
    if (isImageValueField(field)) {
      const replacement = outputReplacement(
        value,
        field,
        values,
        root,
        config,
        library,
        relocations,
      );
      if (replacement && replacement !== value) updates.push({ path, value: replacement });
    }
  };

  for (const field of fields) {
    if (field.name !== "body") visit(field, [...basePath, field.name]);
  }
  return updates;
}

function markdownOutputMap(
  documentPath: string,
  values: Record<string, unknown>,
  root: string,
  config: PagesConfig,
  library: MediaLibrary,
  relocations: ImageLibraryRelocation[],
  includeAlt: boolean,
): Map<string, { destination: string; alt?: string }> {
  const layout = layoutOf(config);
  const candidates = [...config.media, defaultLibraryMedia(library)]
    .filter((media): media is MediaEntry => !!media)
    .flatMap((media) => {
      const expanded = expandMediaEntry(media, values);
      return expanded ? [expanded] : [];
    });
  const result = new Map<string, { destination: string; alt?: string }>();
  for (const relocation of relocations) {
    const alt = includeAlt ? relocation.newAlt : undefined;
    // A published image is referenced by its URL in every document.
    if (isRemoteMediaUrl(relocation.oldImagePath)) {
      if (alt !== undefined) {
        result.set(relocation.oldImagePath, { destination: relocation.newImagePath, alt });
      }
      continue;
    }
    const oldOutput = markdownMediaOutputPath(root, documentPath, relocation.oldImagePath, layout);
    const newOutput = markdownMediaOutputPath(root, documentPath, relocation.newImagePath, layout);
    if (oldOutput !== newOutput || alt !== undefined) {
      result.set(oldOutput, { destination: newOutput, alt });
    }
  }
  for (const media of candidates) {
    for (const relocation of relocations) {
      const oldOutput = mediaOutputPath(root, media, relocation.oldImagePath);
      const newOutput = mediaOutputPath(root, media, relocation.newImagePath);
      const alt = includeAlt ? relocation.newAlt : undefined;
      if (!oldOutput || !newOutput || (oldOutput === newOutput && alt === undefined)) continue;
      result.set(oldOutput, { destination: newOutput, alt });
      result.set(oldOutput.replace(/^\//, ""), {
        destination: newOutput.replace(/^\//, ""),
        alt,
      });
    }
  }
  return result;
}

function replacementForDestination<T>(
  destination: string,
  replacements: Map<string, T>,
): { replacement: T; suffix: string } | null {
  for (const [oldPath, replacement] of replacements) {
    if (destination === oldPath) return { replacement, suffix: "" };
    if (destination.startsWith(`${oldPath}?`) || destination.startsWith(`${oldPath}#`)) {
      return { replacement, suffix: destination.slice(oldPath.length) };
    }
  }
  return null;
}

function escapeMarkdownImageAlt(alt: string): string {
  return alt.replace(/\r?\n/g, " ").replace(/([\\[\]])/g, "\\$1");
}

function rewriteMarkdownImages(
  body: string,
  replacements: Map<string, { destination: string; alt?: string }>,
): { content: string; replacements: number } {
  let fencedBy: "`" | "~" | null = null;
  let count = 0;
  const lines = body.split(/(?<=\n)/);
  const content = lines
    .map((line) => {
      const fence = line.match(/^\s*(`{3,}|~{3,})/);
      if (fence) {
        const marker = fence[1][0] as "`" | "~";
        if (fencedBy === marker) fencedBy = null;
        else if (!fencedBy) fencedBy = marker;
        return line;
      }
      if (fencedBy) return line;
      return line.replace(
        /!\[((?:\\.|[^\]\\\n])*)\](\(\s*)(<)?([^\s)>]+)(>)?/g,
        (
          match,
          currentAlt: string,
          destinationPrefix: string,
          open: string | undefined,
          destination: string,
          close: string | undefined,
        ) => {
          const found = replacementForDestination(destination, replacements);
          if (!found) return match;
          const nextDestination = found.replacement.destination + found.suffix;
          const nextAlt =
            found.replacement.alt === undefined
              ? currentAlt
              : escapeMarkdownImageAlt(found.replacement.alt);
          if (nextDestination === destination && nextAlt === currentAlt) return match;
          count += 1;
          return `![${nextAlt}]${destinationPrefix}${open ?? ""}${nextDestination}${close ?? ""}`;
        },
      );
    })
    .join("");
  return { content, replacements: count };
}

/** Rewrites ordinary inline Markdown image destinations while deliberately
 * leaving fenced examples untouched. The document's surrounding formatting is
 * preserved because only the destination token is replaced. */
export function rewriteMarkdownImageDestinations(
  body: string,
  replacements: Map<string, string>,
): { content: string; replacements: number } {
  return rewriteMarkdownImages(
    body,
    new Map(
      [...replacements].map(([oldDestination, destination]) => [oldDestination, { destination }]),
    ),
  );
}

/** Rewrites public-media destinations in Markdown images, ordinary Markdown
 * links, and HTML/MDX `src`/`href` attributes while leaving fenced examples
 * untouched. */
export function rewriteMarkdownMediaDestinations(
  body: string,
  replacements: Map<string, string>,
): { content: string; replacements: number } {
  const images = rewriteMarkdownImageDestinations(body, replacements);
  let fencedBy: "`" | "~" | null = null;
  let replacementsCount = images.replacements;
  const content = images.content
    .split(/(?<=\n)/)
    .map((line) => {
      const fence = line.match(/^\s*(`{3,}|~{3,})/);
      if (fence) {
        const marker = fence[1][0] as "`" | "~";
        if (fencedBy === marker) fencedBy = null;
        else if (!fencedBy) fencedBy = marker;
        return line;
      }
      if (fencedBy) return line;
      const links = line.replace(
        /\[((?:\\.|[^\]\\\n])*)\](\(\s*)(<)?([^\s)>]+)(>)?/g,
        (
          match,
          label: string,
          destinationPrefix: string,
          open: string | undefined,
          destination: string,
          close: string | undefined,
          offset: number,
          source: string,
        ) => {
          // The image pass above already handled destinations prefixed by `!`.
          if (offset > 0 && source[offset - 1] === "!") return match;
          const found = replacementForDestination(destination, replacements);
          if (!found) return match;
          replacementsCount += 1;
          return `[${label}]${destinationPrefix}${open ?? ""}${found.replacement}${found.suffix}${close ?? ""}`;
        },
      );
      return links.replace(
        /(\b(?:src|href)\s*=\s*)(["'])([^"'\n]+)\2/gi,
        (match, prefix: string, quote: string, destination: string) => {
          const found = replacementForDestination(destination, replacements);
          if (!found) return match;
          replacementsCount += 1;
          return `${prefix}${quote}${found.replacement}${found.suffix}${quote}`;
        },
      );
    })
    .join("");
  return { content, replacements: replacementsCount };
}

/** Plans path-only media rewrites in `.md` and `.mdx` files. Filesystem
 * relocations are resolved per document so non-public relative paths remain
 * correct at every nesting depth. */
export async function planMarkdownMediaReferenceUpdates(input: {
  groups: FileGroup[];
  replacements: Map<string, string>;
  layout: SiteLayout;
  root?: string;
  relocations?: Array<{ from: string; to: string }>;
}): Promise<ImageLibraryReferenceUpdatePlan> {
  const paths = new Set(input.groups.flatMap((group) => group.files.map((file) => file.path)));
  const documentPaths = [...paths].filter((path) => /\.(md|mdx)$/i.test(path));
  const results = await mapWithConcurrency(
    documentPaths,
    REFERENCE_READ_CONCURRENCY,
    async (path) => {
      const previous = await invoke<string>("read_text_file", { path });
      const parsed = parseFile(previous);
      if (parsed.error) {
        throw new Error(`Could not update media references in ${path}: ${parsed.error}`);
      }
      const pathReplacements = new Map(input.replacements);
      if (input.root) {
        for (const relocation of input.relocations ?? []) {
          const from = markdownMediaOutputPath(input.root, path, relocation.from, input.layout);
          const to = markdownMediaOutputPath(input.root, path, relocation.to, input.layout);
          if (from !== to) pathReplacements.set(from, to);
        }
      }
      const markdown = rewriteMarkdownMediaDestinations(parsed.body, pathReplacements);
      if (markdown.replacements === 0) return null;
      parsed.body = markdown.content;
      return {
        write: { path, previous, content: serializeFile(parsed) },
        replacements: markdown.replacements,
      };
    },
  );
  return {
    writes: results.flatMap((result) => (result ? [result.write] : [])),
    replacements: results.reduce((total, result) => total + (result?.replacements ?? 0), 0),
  };
}

/** Builds all content writes before the filesystem move starts. Parse errors
 * abort the operation rather than allowing an untracked broken reference. */
export async function planImageLibraryReferenceUpdates(input: {
  root: string;
  config: PagesConfig;
  groups: FileGroup[];
  library: MediaLibrary;
  relocations: ImageLibraryRelocation[];
}): Promise<ImageLibraryReferenceUpdatePlan> {
  const files = filesWithEntries(input.config, input.groups);
  const results = await mapWithConcurrency(files, REFERENCE_READ_CONCURRENCY, async (file) => {
    const { path, entry } = file;
    const previous = await invoke<string>("read_text_file", { path });
    let replacements = 0;
    if (entry.dataFile) {
      const parsed = parseDataDocument(previous, entry.dataFile.format);
      if (parsed.error) throw new Error(`Could not update references in ${path}: ${parsed.error}`);
      for (const locator of dataDocumentEntries(parsed)) {
        const values = dataEntryValues(parsed, locator);
        if (!values) continue;
        const updates = fieldUpdates(
          entry.fields,
          values,
          locator.path,
          input.root,
          input.config,
          input.library,
          input.relocations,
        );
        if (updates.length > 0 && parsed.readOnly) {
          throw new Error(`Could not update references in ${path}: ${parsed.readOnly}`);
        }
        for (const update of updates) setDataValue(parsed, update.path, update.value);
        replacements += updates.length;
      }
      const content = serializeDataDocument(parsed);
      return {
        write: content !== previous ? { path, previous, content } : null,
        replacements,
      };
    }
    if (!/\.(md|mdx|markdown)$/i.test(path)) return null;
    const parsed = parseFile(previous);
    if (parsed.error) throw new Error(`Could not update references in ${path}: ${parsed.error}`);
    const values = (parsed.doc.toJS() ?? {}) as Record<string, unknown>;
    const updates = fieldUpdates(
      entry.fields,
      values,
      [],
      input.root,
      input.config,
      input.library,
      input.relocations,
    );
    if (updates.length > 0) requireEditable(parsed, path);
    for (const update of updates) setValue(parsed.doc, update.path, update.value);
    replacements += updates.length;
    const markdown = rewriteMarkdownImages(
      parsed.body,
      markdownOutputMap(
        path,
        values,
        input.root,
        input.config,
        input.library,
        input.relocations,
        /\.(md|mdx)$/i.test(path),
      ),
    );
    parsed.body = markdown.content;
    replacements += markdown.replacements;
    const content = serializeFile(parsed);
    return {
      write: content !== previous ? { path, previous, content } : null,
      replacements,
    };
  });
  return {
    writes: results.flatMap((result) => (result?.write ? [result.write] : [])),
    replacements: results.reduce((total, result) => total + (result?.replacements ?? 0), 0),
  };
}

/** Applies preplanned writes and restores earlier files if a later write fails. */
export async function applyImageLibraryReferenceUpdates(
  plan: ImageLibraryReferenceUpdatePlan,
): Promise<void> {
  const completed: typeof plan.writes = [];
  try {
    await plan.writes.reduce(
      (previous, write) =>
        previous.then(async () => {
          await invoke("write_text_file", { path: write.path, content: write.content });
          completed.push(write);
        }),
      Promise.resolve(),
    );
  } catch (error) {
    await Promise.allSettled(
      completed.map((write) =>
        invoke("write_text_file", { path: write.path, content: write.previous }),
      ),
    );
    throw error;
  }
}
