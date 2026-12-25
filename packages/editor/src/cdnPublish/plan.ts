import { fileAtAddress, layoutOf } from "@posto/core/media/layout";
import {
  cdnObjectKey,
  cdnObjectUrl,
  derivedImageSizes,
  isRemoteMediaUrl,
  srcsetFor,
  type CdnSource,
  type DerivedImageSize,
} from "@posto/core/media/sources";
import {
  expandMediaEntry,
  mediaInputPath,
  mediaOutputPath,
  resolveMedia,
  resolveMediaForValue,
  resolveRelativeMediaPath,
  type ContentEntry,
  type Field,
  type MediaEntry,
  type MediaLibrary,
  type PagesConfig,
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
  dataDocumentFormat,
  dataEntryValues,
  parseDataDocument,
  serializeDataDocument,
  setDataValue,
} from "@posto/core/project/dataDocument";
import {
  discoverImageLibraryAssets,
  imageDetailUpdates,
  imageDimensionFields,
  usesPlaceholder,
  type ImageLibraryAsset,
} from "@posto/core/project/mediaLibrary";
import {
  inspectMediaFile,
  invoke,
  mediaPlaceholder,
  pendingMediaDeletes,
  type FileEntry,
  type FileGroup,
  type MediaFileInspection,
} from "@posto/ipc";
import { normalizeFilePath } from "../filePaths";
import {
  filesWithEntries,
  isImageValueField,
  mapWithConcurrency,
  rewriteMarkdownMediaDestinations,
} from "../imageLibraryReferences";
import { markdownMediaKind, markdownMediaOutputPath } from "../markdownMedia";

const INSPECT_CONCURRENCY = 4;
const READ_CONCURRENCY = 8;
/** Text formats that can reference an image outside the fields Posto rewrites. */
const REFERENCE_EXTENSIONS = [
  "astro",
  "cjs",
  "css",
  "html",
  "js",
  "json",
  "jsx",
  "less",
  "markdown",
  "md",
  "mdx",
  "mjs",
  "njk",
  "sass",
  "scss",
  "svelte",
  "toml",
  "ts",
  "tsx",
  "vue",
  "yaml",
  "yml",
];
const CONTENT_CONFIG_PATHS = [
  "src/content.config.ts",
  "src/content.config.mts",
  "src/content.config.js",
  "src/content.config.mjs",
  "src/content/config.ts",
  "src/content/config.mts",
  "src/content/config.js",
  "src/content/config.mjs",
];

export interface CdnUpload {
  sourceName: string;
  /** Absolute path of the local image. */
  path: string;
  key: string;
  url: string;
  sha256: string;
  size: number;
  contentType: string;
  /** Smaller copies Publish makes and uploads beside the original. */
  derived?: {
    format: "webp" | "jpeg";
    quality: number;
    sizes: DerivedImageSize[];
  };
}

/** A CDN object whose library entry was deleted, removed after Publish lands. */
export interface CdnDelete {
  sourceName: string;
  key: string;
  url: string;
}

export interface CdnPlanWrite {
  path: string;
  previous: string;
  content: string;
}

/** An image that won't be fully moved to the CDN. A `referenced` or
 * `outside-library` image still uploads, but its local copy stays; an
 * `unreadable` one doesn't upload at all. */
export type CdnPlanWarning =
  | { path: string; reason: "referenced"; /** Repository-relative file naming it. */ by: string }
  | { path: string; reason: "outside-library" }
  | { path: string; reason: "unreadable"; error: string };

/** Everything Publish would change. Building a plan changes nothing. */
export interface CdnPublishPlan {
  uploads: CdnUpload[];
  writes: CdnPlanWrite[];
  /** Local images that are safe to remove once their uploads are committed. */
  removals: string[];
  deletes: CdnDelete[];
  warnings: CdnPlanWarning[];
  /** Problems that must be fixed before Publish can continue. */
  blockers: string[];
}

interface PendingImage {
  path: string;
  source: CdnSource;
  folder: string;
  /** Whether the file lives in the location owned by the CDN source. */
  managed: boolean;
}

interface LibraryImage {
  library: MediaLibrary;
  asset: ImageLibraryAsset;
  previous: string;
}

interface ContentDocument {
  path: string;
  entry: ContentEntry;
  previous: string;
}

interface DocumentRecord {
  values: Record<string, unknown>;
  basePath: ValuePath;
}

/** One parsed content file, whether Markdown frontmatter or a data document. */
interface OpenDocument {
  records: DocumentRecord[];
  set: (path: ValuePath, value: string) => void;
  body: string | null;
  setBody: (body: string) => void;
  serialize: () => string;
}

interface PlanContext {
  root: string;
  config: PagesConfig;
  sources: Map<string, CdnSource>;
  /** CDN URLs still used by a library entry, which must never be deleted. */
  liveUrls: Set<string>;
}

function inside(root: string, path: string): string | null {
  const base = normalizeFilePath(root).replace(/\/+$/, "");
  const target = normalizeFilePath(path);
  return target.startsWith(`${base}/`) ? target.slice(base.length + 1) : null;
}

function directoryOf(path: string): string {
  return path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "";
}

function basename(path: string): string {
  return normalizeFilePath(path).split("/").pop() ?? path;
}

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function libraryMedia(library: MediaLibrary): MediaEntry {
  const input = library.base.replace(/^\.\//, "").replace(/^\/+|\/+$/g, "");
  return { name: `library:${library.collection}`, input, output: `/${input}` };
}

function addPending(pending: Map<string, PendingImage>, image: PendingImage): void {
  if (!pending.has(image.path)) pending.set(image.path, image);
}

function usesCdnBinding(fields: Field[]): boolean {
  return fields.some(
    (field) => typeof field.options?.mediaSource === "string" || usesCdnBinding(field.fields ?? []),
  );
}

/** A schema can name a CDN source that this device can't read, such as on iOS
 * when generated schemas aren't committed. Publishing then would skip uploads. */
async function unreadableBindingBlockers(context: PlanContext): Promise<string[]> {
  const { config, root } = context;
  const resolved =
    (config.mediaLibraries ?? []).some((library) => library.mediaSource) ||
    config.content.some((entry) => usesCdnBinding(entry.fields));
  if (resolved) return [];
  for (const path of CONTENT_CONFIG_PATHS) {
    const source = await invoke<string | null>("read_text_file_optional", {
      path: `${root}/${path}`,
    });
    if (source?.includes("value=posto.media.")) {
      return [
        `${path} assigns images to a CDN source, but Posto can't read this site's generated schemas. Run the site once and commit .astro/collections, then publish again.`,
      ];
    }
  }
  return [];
}

async function collectLibraryImages(
  context: PlanContext,
  pending: Map<string, PendingImage>,
): Promise<LibraryImage[]> {
  const images: LibraryImage[] = [];
  for (const library of context.config.mediaLibraries ?? []) {
    const source = library.mediaSource ? context.sources.get(library.mediaSource) : undefined;
    if (!source) continue;
    const libraryRoot = `${context.root}/${library.base}`;
    const files = await invoke<FileEntry[] | null>("list_dir_files_optional", {
      dir: libraryRoot,
      extensions: [],
    });
    if (!files) continue;
    const metadataFiles = files.filter((file) =>
      (library.metadataExtensions as string[]).includes(
        file.name.split(".").pop()?.toLowerCase() ?? "",
      ),
    );
    const documents = await mapWithConcurrency(metadataFiles, READ_CONCURRENCY, async (file) => ({
      path: file.path,
      content: await invoke<string>("read_text_file", { path: file.path }),
    }));
    const assets = discoverImageLibraryAssets(
      library,
      context.root,
      documents,
      files.map((file) => file.path),
    );
    for (const asset of assets) {
      if (asset.imageUrl) context.liveUrls.add(asset.imageUrl);
      if (!asset.imagePath || asset.health.includes("missing-image")) continue;
      const relative = inside(libraryRoot, asset.imagePath);
      addPending(pending, {
        path: asset.imagePath,
        source,
        folder: directoryOf(relative ?? ""),
        managed: relative !== null,
      });
      images.push({ library, asset, previous: asset.metadataSource });
    }
  }
  return images;
}

/** A media folder named after a CDN source hands that whole folder to
 * the CDN, matching how its picker offers every file inside. */
async function collectMediaSourceImages(
  context: PlanContext,
  pending: Map<string, PendingImage>,
): Promise<void> {
  for (const media of context.config.media) {
    const source = context.sources.get(media.name);
    if (!source || media.relative) continue;
    const input = `${context.root}/${media.input}`;
    const files = await invoke<FileEntry[] | null>("list_dir_files_optional", {
      dir: input,
      extensions: [],
    });
    for (const file of files ?? []) {
      if (markdownMediaKind(file.path) !== "image") continue;
      const relative = inside(input, file.path) ?? file.name;
      addPending(pending, {
        path: normalizeFilePath(file.path),
        source,
        folder: directoryOf(relative),
        managed: true,
      });
    }
  }
}

/** Recorded deletes whose object no remaining library entry uses. A delete for
 * a source this device can't see stays recorded for later. */
async function collectDeletes(context: PlanContext): Promise<CdnDelete[]> {
  const intents = await pendingMediaDeletes(context.root);
  return intents
    .filter((intent) => context.sources.has(intent.sourceName))
    .filter((intent) => !context.liveUrls.has(intent.url))
    .map(({ sourceName, key, url }) => ({ sourceName, key, url }));
}

async function readDocuments(
  context: PlanContext,
  groups: FileGroup[],
): Promise<ContentDocument[]> {
  const candidates = filesWithEntries(context.config, groups).filter(
    ({ path, entry }) => entry.dataFile || /\.(md|mdx|markdown)$/i.test(path),
  );
  return mapWithConcurrency(candidates, READ_CONCURRENCY, async ({ path, entry }) => ({
    path,
    entry,
    previous: await invoke<string>("read_text_file", { path }),
  }));
}

function openDocument(document: ContentDocument): OpenDocument | { error: string } {
  const { entry, path, previous } = document;
  if (entry.dataFile) {
    const parsed = parseDataDocument(previous, entry.dataFile.format);
    if (parsed.error) return { error: `${path}: ${parsed.error}` };
    return {
      records: dataDocumentEntries(parsed).flatMap((locator) => {
        const values = dataEntryValues(parsed, locator);
        return values ? [{ values, basePath: locator.path }] : [];
      }),
      set: (valuePath, value) => {
        if (parsed.readOnly) throw new Error(`${path}: ${parsed.readOnly}`);
        setDataValue(parsed, valuePath, value);
      },
      body: null,
      setBody: () => undefined,
      serialize: () => serializeDataDocument(parsed),
    };
  }
  const parsed = parseFile(previous);
  if (parsed.error) return { error: `${path}: ${parsed.error}` };
  return {
    records: [{ values: (parsed.doc.toJS() ?? {}) as Record<string, unknown>, basePath: [] }],
    set: (valuePath, value) => {
      requireEditable(parsed, path);
      setValue(parsed.doc, valuePath, value);
    },
    body: parsed.body,
    setBody: (body) => {
      parsed.body = body;
    },
    serialize: () => serializeFile(parsed),
  };
}

function valueAt(values: unknown, path: ValuePath): unknown {
  let value = values;
  for (const key of path) {
    if (value === null || typeof value !== "object") return undefined;
    value = (value as Record<string | number, unknown>)[key];
  }
  return value;
}

/** Calls back for each string held by a media-capable field in a record. */
function visitImageValues(
  fields: Field[],
  record: DocumentRecord,
  visitor: (field: Field, path: ValuePath, value: string) => void,
): void {
  const visit = (field: Field, path: ValuePath, listItem = false) => {
    const value = valueAt(record.values, path.slice(record.basePath.length));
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
    if (typeof value === "string" && value !== "" && isImageValueField(field)) {
      visitor(field, path, value);
    }
  };
  for (const field of fields) {
    if (field.name !== "body") visit(field, [...record.basePath, field.name]);
  }
}

/** Local files a stored value could mean, most specific location first. */
function localCandidates(
  context: PlanContext,
  document: ContentDocument,
  field: Field,
  values: Record<string, unknown>,
  value: string,
): string[] {
  if (isRemoteMediaUrl(value)) return [];
  const { config, root } = context;
  let decoded = value;
  try {
    decoded = decodeURIComponent(value);
  } catch {
    // Malformed escapes remain literal filenames.
  }
  const media = [
    resolveMediaForValue(config, field, value, values),
    resolveMedia(config, field, values),
    ...config.media,
    ...(config.mediaLibraries ?? []).map(libraryMedia),
  ].filter((candidate): candidate is MediaEntry => candidate !== null);
  const candidates = media.flatMap((candidate) => {
    const path = mediaInputPath(root, candidate, decoded, document.path);
    return path ? [path] : [];
  });
  const served = fileAtAddress(layoutOf(config), decoded);
  const fallback = decoded.startsWith("/")
    ? served && `${root}/${served}`
    : resolveRelativeMediaPath(document.path, value);
  return [...new Set([...candidates, ...(fallback ? [fallback] : [])].map(normalizeFilePath))];
}

/** A file's path within the static or source folder it's in. */
function withoutMediaFolder(config: PagesConfig, path: string): string {
  const layout = layoutOf(config);
  const folders = [...layout.staticFolders, ...(layout.sourceFolders ?? [])];
  const [inner] = folders
    .filter((folder) => folder.path !== "" && path.startsWith(`${folder.path}/`))
    .map((folder) => path.slice(folder.path.length + 1))
    .sort((a, b) => a.length - b.length);
  return inner ?? path;
}

function boundSource(
  context: PlanContext,
  field: Field,
  values: Record<string, unknown>,
): CdnSource | null {
  if (field.type !== "image") return null;
  const name =
    typeof field.options?.mediaSource === "string"
      ? field.options.mediaSource
      : resolveMedia(context.config, field, values)?.name;
  return (name ? context.sources.get(name) : undefined) ?? null;
}

/** Image fields bound to a CDN source upload whichever local file they use. */
async function collectFieldImages(
  context: PlanContext,
  documents: ContentDocument[],
  pending: Map<string, PendingImage>,
): Promise<void> {
  const found: Array<{ source: CdnSource; candidates: string[] }> = [];
  for (const document of documents) {
    const open = openDocument(document);
    if ("error" in open) continue;
    for (const record of open.records) {
      visitImageValues(document.entry.fields, record, (field, _path, value) => {
        const source = boundSource(context, field, record.values);
        if (!source) return;
        const candidates = localCandidates(context, document, field, record.values, value);
        if (candidates.length > 0) {
          found.push({ source, candidates });
        }
      });
    }
  }
  for (const { source, candidates } of found) {
    for (const path of candidates) {
      if (!(await invoke<boolean>("path_exists", { path }))) continue;
      const relative = inside(context.root, path) ?? basename(path);
      addPending(pending, {
        path,
        source,
        folder: directoryOf(withoutMediaFolder(context.config, relative)),
        managed: inside(context.root, path) !== null,
      });
      break;
    }
  }
}

/** Every spelling a document might use for one local image. */
function bodyReplacements(
  context: PlanContext,
  document: ContentDocument,
  values: Record<string, unknown>,
  uploads: Map<string, CdnUpload>,
): Map<string, string> {
  const { config, root } = context;
  const media = [...config.media, ...(config.mediaLibraries ?? []).map(libraryMedia)].flatMap(
    (candidate) => {
      const expanded = candidate ? expandMediaEntry(candidate, values) : null;
      return expanded ? [expanded] : [];
    },
  );
  const replacements = new Map<string, string>();
  const add = (destination: string | null, url: string) => {
    if (!destination) return;
    for (const spelling of [destination, encodeURI(destination)]) {
      replacements.set(spelling, url);
      if (spelling.startsWith("/")) replacements.set(spelling.slice(1), url);
      else if (!spelling.startsWith(".")) replacements.set(`./${spelling}`, url);
    }
  };
  for (const [path, upload] of uploads) {
    add(markdownMediaOutputPath(root, document.path, path, layoutOf(config)), upload.url);
    for (const candidate of media) {
      add(mediaOutputPath(root, candidate, path, document.path), upload.url);
    }
  }
  return replacements;
}

/** Returns the rewritten file, or null when nothing in it refers to an upload.
 * Untouched files are never reserialized, which could reformat their YAML. */
function rewriteDocument(
  context: PlanContext,
  document: ContentDocument,
  open: OpenDocument,
  uploads: Map<string, CdnUpload>,
): string | null {
  let changed = false;
  for (const record of open.records) {
    const updates: Array<{ path: ValuePath; url: string }> = [];
    visitImageValues(document.entry.fields, record, (field, path, value) => {
      const candidates = localCandidates(context, document, field, record.values, value);
      const match = candidates.find((candidate) => uploads.has(candidate));
      if (match) updates.push({ path, url: uploads.get(match)!.url });
    });
    for (const update of updates) open.set(update.path, update.url);
    changed ||= updates.length > 0;
  }
  if (open.body !== null) {
    const values = open.records[0]?.values ?? {};
    const replacements = bodyReplacements(context, document, values, uploads);
    const body = rewriteMarkdownMediaDestinations(open.body, replacements);
    if (body.replacements > 0) {
      open.setBody(body.content);
      changed = true;
    }
  }
  return changed ? open.serialize() : null;
}

function fieldAtPath(fields: Field[], path: string[]): Field | undefined {
  let current = fields;
  let found: Field | undefined;
  for (const segment of path) {
    found = current.find((field) => field.name === segment);
    current = found?.fields ?? [];
  }
  return found;
}

/** Points a library entry at its uploaded image. Empty dimension fields are
 * filled too, since the original file leaves the device with this publish. */
function rewriteMetadata(
  image: LibraryImage,
  upload: CdnUpload,
  inspection: MediaFileInspection,
  source: CdnSource,
  placeholder: string | null,
): { content: string } | { blocker: string } {
  const { asset, library } = image;
  const format = dataDocumentFormat(asset.metadataPath);
  if (!format) return { blocker: `${asset.metadataPath}: unsupported metadata format.` };
  const parsed = parseDataDocument(image.previous, format);
  if (parsed.error) return { blocker: `${asset.metadataPath}: ${parsed.error}` };
  setDataValue(parsed, library.imageFieldPath, upload.url);
  // Capture dates are only taken at import. Publishing fills what uploading
  // decides: the size, and the copies made for the CDN.
  const details = {
    captureDate: null,
    dimensions: inspection.dimensions,
    srcset: upload.derived ? srcsetFor(source, upload.derived.sizes) : null,
    placeholder,
  };
  for (const { path, value } of imageDetailUpdates(library, asset.metadata, details)) {
    setDataValue(parsed, path, value);
  }
  if (!inspection.dimensions) {
    const fields = imageDimensionFields(library);
    const missing = (fields ? [...fields.width, ...fields.height] : []).filter((path) => {
      const value = valueAt(asset.metadata, path);
      return value === undefined || value === null || value === "";
    });
    const required = missing.some((path) => fieldAtPath(library.fields, path)?.required === true);
    if (required) {
      return {
        blocker: `Posto couldn't read the dimensions of ${basename(upload.path)}, which ${library.collection} requires. Add its width and height, then publish again.`,
      };
    }
  }
  return { content: serializeDataDocument(parsed) };
}

/** Finds images something other than Posto's rewrites still refers to. */
async function stillReferenced(
  root: string,
  uploads: CdnUpload[],
  rewritten: Map<string, string>,
): Promise<Map<string, string>> {
  const listed =
    (await invoke<FileEntry[] | null>("list_dir_files_optional", {
      dir: root,
      extensions: REFERENCE_EXTENSIONS,
    })) ?? [];
  // Ignored files, such as build caches, never reach the site. If git can't
  // say, every file counts, which only keeps more local copies.
  const ignored = new Set(
    await invoke<string[]>("ignored_paths", {
      root,
      paths: listed.map((file) => file.path),
    }).catch(() => []),
  );
  const files = listed.filter((file) => !ignored.has(file.path));
  const contents = await mapWithConcurrency(files, READ_CONCURRENCY, async (file) => ({
    path: file.path,
    content:
      rewritten.get(file.path) ??
      (await invoke<string>("read_text_file", { path: file.path }).catch(() => "")),
  }));
  const references = new Map<string, string>();
  for (const upload of uploads) {
    const names = [basename(upload.path), encodeURIComponent(basename(upload.path))];
    const reference = contents.find(({ content }) => names.some((name) => content.includes(name)));
    if (reference) references.set(upload.path, reference.path);
  }
  return references;
}

/**
 * Works out what publishing CDN-bound media would do. Local images stay in the
 * working tree until Publish, so this reads them, computes their object keys
 * and URLs, and prepares every content rewrite without changing anything.
 */
export async function planCdnPublish(input: {
  root: string;
  config: PagesConfig;
  groups: FileGroup[];
}): Promise<CdnPublishPlan> {
  const context = planContext(input.root, input.config);
  const warnings: CdnPlanWarning[] = [];
  const empty = { uploads: [], writes: [], removals: [], deletes: [] };
  // Without a defined source, annotated images simply stay local.
  if (context.sources.size === 0) return { ...empty, warnings, blockers: [] };
  const blockers = await unreadableBindingBlockers(context);

  const pending = new Map<string, PendingImage>();
  const libraryImages = await collectLibraryImages(context, pending);
  const deletes = await collectDeletes(context);
  await collectMediaSourceImages(context, pending);
  const documents = await readDocuments(context, input.groups);
  await collectFieldImages(context, documents, pending);

  const inspected = await mapWithConcurrency(
    [...pending.values()],
    INSPECT_CONCURRENCY,
    async (image) => {
      try {
        return { image, inspection: await inspectMediaFile(image.path) };
      } catch (error) {
        warnings.push({ path: image.path, reason: "unreadable", error: errorText(error) });
        return null;
      }
    },
  );
  const uploads = new Map<string, CdnUpload>();
  const inspections = new Map<string, MediaFileInspection>();
  for (const result of inspected) {
    if (!result) continue;
    const { image, inspection } = result;
    const key = cdnObjectKey(image.source, image.folder, basename(image.path), inspection.sha256);
    const images = image.source.images;
    const sizes = derivedImageSizes(
      image.source,
      key,
      inspection.contentType,
      inspection.dimensions,
    );
    uploads.set(image.path, {
      sourceName: image.source.name,
      path: image.path,
      key,
      url: cdnObjectUrl(image.source, key),
      sha256: inspection.sha256,
      size: inspection.size,
      contentType: inspection.contentType,
      ...(images && sizes.length > 0
        ? { derived: { format: images.format, quality: images.quality, sizes } }
        : {}),
    });
    inspections.set(image.path, inspection);
  }
  if (uploads.size === 0) return { ...empty, deletes, warnings, blockers };

  // Placeholders are small but need each photo decoded, so they're made only
  // for libraries with a placeholder field. An unreadable image just has none.
  const placeholders = new Map<string, string | null>();
  await mapWithConcurrency(
    libraryImages.filter(
      (image) => usesPlaceholder(image.library) && uploads.has(image.asset.imagePath!),
    ),
    INSPECT_CONCURRENCY,
    async (image) => {
      const path = image.asset.imagePath!;
      placeholders.set(path, await mediaPlaceholder(path).catch(() => null));
    },
  );

  const rewritten = new Map<string, string>();
  const previous = new Map<string, string>();
  for (const image of libraryImages) {
    const upload = uploads.get(image.asset.imagePath!);
    const inspection = inspections.get(image.asset.imagePath!);
    const source = upload && context.sources.get(upload.sourceName);
    if (!upload || !inspection || !source) continue;
    const result = rewriteMetadata(
      image,
      upload,
      inspection,
      source,
      placeholders.get(upload.path) ?? null,
    );
    if ("blocker" in result) {
      blockers.push(result.blocker);
      continue;
    }
    rewritten.set(image.asset.metadataPath, result.content);
    previous.set(image.asset.metadataPath, image.previous);
  }
  for (const document of documents) {
    const open = openDocument(document);
    if ("error" in open) {
      blockers.push(`Could not read ${open.error}`);
      continue;
    }
    let content: string | null;
    try {
      content = rewriteDocument(context, document, open, uploads);
    } catch (error) {
      blockers.push(error instanceof Error ? error.message : String(error));
      continue;
    }
    if (content !== null) {
      rewritten.set(document.path, content);
      previous.set(document.path, document.previous);
    }
  }

  const uploadList = [...uploads.values()].sort((a, b) => a.key.localeCompare(b.key));
  const references = await stillReferenced(input.root, uploadList, rewritten);
  const removals: string[] = [];
  for (const upload of uploadList) {
    const reference = references.get(upload.path);
    if (reference) {
      warnings.push({
        path: upload.path,
        reason: "referenced",
        by: inside(input.root, reference) ?? reference,
      });
    } else if (pending.get(upload.path)?.managed) {
      removals.push(upload.path);
    } else {
      warnings.push({ path: upload.path, reason: "outside-library" });
    }
  }
  return {
    uploads: uploadList,
    writes: [...rewritten].map(([path, content]) => ({
      path,
      previous: previous.get(path)!,
      content,
    })),
    removals,
    deletes,
    warnings,
    blockers,
  };
}

function planContext(root: string, config: PagesConfig): PlanContext {
  return {
    root,
    config,
    sources: new Map((config.cdnSources ?? []).map((source) => [source.name, source])),
    liveUrls: new Set(),
  };
}

/** Counts CDN work waiting for Publish without reading or hashing images, so
 * Publish can be offered when only a migration or a retried delete is pending.
 * Images used only by CDN-bound content fields are found when that content is
 * next published. */
export async function countPendingCdnMedia(root: string, config: PagesConfig): Promise<number> {
  const context = planContext(root, config);
  if (context.sources.size === 0) return 0;
  const pending = new Map<string, PendingImage>();
  await collectLibraryImages(context, pending);
  await collectMediaSourceImages(context, pending);
  return pending.size + (await collectDeletes(context)).length;
}
