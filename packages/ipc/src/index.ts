import { Channel, convertFileSrc, invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open as tauriOpen } from "@tauri-apps/plugin-dialog";
import { openPath as tauriOpenPath, openUrl as tauriOpenUrl } from "@tauri-apps/plugin-opener";
import {
  createFileDropRouter,
  type FileDropAcceptance,
  type FileDropHandler,
} from "./fileDropRouter";
import type { DataEntryRef } from "@posto/core/project/project";
export type { FileDropDetails } from "./fileDropRouter";

const inTauri = "__TAURI_INTERNALS__" in window;

export interface FileEntry {
  name: string;
  path: string;
  /** Frontmatter `title:` (else `name:`) for display; filename when absent. */
  title?: string | null;
  /** Top-level scalar frontmatter pairs, for `.posto` collection settings
   * (entry-name templates, sorting). Absent for non-markdown files. */
  frontmatter?: Record<string, string> | null;
  /** Stable UI identity when several logical entries share one physical file. */
  key?: string;
  /** Logical entry inside an Astro file-loader data document. */
  dataEntry?: DataEntryRef;
  /** The collection it belongs to, by name. */
  collection?: string | null;
  /** The folder that is all of the entry, which goes by its name. */
  folder?: string | null;
  /** What the collection's template for labels calls it. */
  label?: string | null;
}

export interface FileGroup {
  label: string;
  path: string;
  /** Synthetic-group marker ("styles" for the tree-wide CSS section). */
  kind?: string | null;
  files: FileEntry[];
  /** Astro collection represented by a synthetic data-document group. */
  dataCollection?: string;
  /** The collection a new file in it would join, by name. */
  collection?: string | null;
}

/** The sidebar as Rust lays it out (crates/posto-engine/src/mobile/sidebar.rs). */
export interface Sidebar {
  /** In order. Files outside of any folder are in nodes without a label. */
  nodes: SidebarNode[];
  /** Those whose order can be changed, as it is now. */
  collections: SidebarCollection[];
}

export interface SidebarCollection {
  name: string;
  label: string;
}

/** A folder, or a data file with its entries. */
export interface SidebarNode {
  key: string;
  label: string;
  path: string;
  kind: string | null;
  /** The collection whose entries are in the data file. */
  dataCollection: string | null;
  /** The collection that this is all of, which has settings. */
  collection: SidebarCollection | null;
  canCreate: boolean;
  /** How it starts out. */
  open: boolean;
  files: SidebarFile[];
  children: SidebarNode[];
}

export interface SidebarFile {
  /** Its key among the listed files. */
  key: string;
  path: string;
  name: string;
  label: string;
  pinned: boolean;
}

/** The site's files, and how they're listed. */
export interface SiteListing {
  groups: FileGroup[];
  sidebar: Sidebar;
}

export interface ChangedFile {
  /** Git porcelain status collapsed to one code: "M", "A", "D", "R", "??", … */
  status: string;
  path: string;
}

export interface ManagedRepo {
  owner: string;
  name: string;
  root: string;
  url: string;
}

export interface CloneProgress {
  received_objects: number;
  total_objects: number;
  indexed_objects: number;
  received_bytes: number;
  checkout_completed: number;
  checkout_total: number;
  phase: "downloading" | "checking_out";
}

export interface GitHubUser {
  id: number;
  login: string;
  name: string;
  avatar_url: string;
  commit_email: string;
}

export interface AuthStatus {
  signed_in: boolean;
  user: GitHubUser | null;
}

export interface DeviceAuthorization {
  user_code: string;
  verification_uri: string;
  expires_in: number;
}

export interface GitHubRepo {
  id: number;
  owner: string;
  name: string;
  full_name: string;
  private: boolean;
  clone_url: string;
  default_branch: string;
  updated_at: string;
}

/** One entry in the branch chooser; `local` is false for branches that only
 * exist on a remote (as of the last fetch). */
export interface BranchInfo {
  name: string;
  current: boolean;
  local: boolean;
}

/** Result of `checkout_branch`. When a safe checkout refused because local
 * changes would be lost, `switched` is false and `conflicts` lists the
 * affected repo-relative paths. */
export interface CheckoutOutcome {
  switched: boolean;
  conflicts: string[];
}

/** `owner/name` parsed from a local repository's GitHub remote. */
export interface GitHubSlug {
  owner: string;
  name: string;
}

/** A GitHub Actions run, trimmed to what the deployment ring needs. */
export interface WorkflowRun {
  id: number;
  name: string;
  /** Groups runs "of that type" for duration averaging. */
  workflow_id: number;
  /** "queued" | "in_progress" | "completed" (other values pass through). */
  status: string;
  /** "success" | "failure" | "cancelled" | …; null while still running. */
  conclusion: string | null;
  run_started_at: string | null;
  updated_at: string;
  created_at: string;
  html_url: string;
}

export interface ImageLibraryImportRequest {
  libraryRoot: string;
  sourceImagePath: string;
  destinationImagePath: string;
  destinationMetadataPath: string;
  serializedMetadata: string;
  entryId: string;
}

export interface ImageLibraryImportResult {
  entryId: string;
  imagePath: string;
  metadataPath: string;
}

export interface MediaFileInspection {
  sha256: string;
  size: number;
  contentType: string;
  /** Display dimensions, or null when the format doesn't declare them. */
  dimensions: { width: number; height: number } | null;
}

/** A storage secret entered by the user. Bunny needs only `secret`. */
export interface MediaCredential {
  accessKeyId?: string;
  secret: string;
}

export type MediaPublishProgress =
  | { stage: "uploading"; completed: number; total: number }
  | { stage: "applying" }
  | { stage: "committing" }
  | { stage: "pushing" }
  | { stage: "finishing" };

export interface MediaPublishRequest {
  root: string;
  message: string;
  sources: unknown[];
  uploads: Array<{
    sourceName: string;
    path: string;
    key: string;
    sha256: string;
    size: number;
    contentType: string;
    /** Smaller copies to make and upload beside the original. */
    derived?: RemoteDeriveRequest["derived"];
  }>;
  writes: Array<{ path: string; previous: string; content: string }>;
  removals: string[];
  deletes: Array<{ sourceName: string; key: string }>;
}

export interface MediaPublishSummary {
  message: string;
  /** Local images left in place because git ignores them. */
  kept: string[];
  /** CDN objects that couldn't be deleted; they're retried next publish. */
  failedDeletes: string[];
}

/** A CDN object waiting to be deleted at the next Publish. */
export interface MediaDeleteIntent {
  sourceName: string;
  key: string;
  url: string;
  /** The library entry whose deletion requested it. Restoring the entry
   * cancels the delete. */
  metadataPath?: string | null;
}

export interface MediaListing {
  objects: Array<{ key: string; size: number; sha256: string | null }>;
  /** Full keys of child folders, without a trailing slash. */
  directories: string[];
}

/** Lists one folder of a CDN source using this device's saved credentials. */
export function listMediaObjects(source: unknown, prefix: string): Promise<MediaListing> {
  return invoke("media_list_objects", { source, prefix });
}

export function saveMediaCredential(
  source: unknown,
  credential: MediaCredential,
  prefix: string,
): Promise<void> {
  return invoke("media_credential_save", { source, credential, prefix });
}

export function recordMediaDelete(root: string, intent: MediaDeleteIntent): Promise<void> {
  return invoke("media_record_delete", { root, intent });
}

export function pendingMediaDeletes(root: string): Promise<MediaDeleteIntent[]> {
  return invoke("media_pending_deletes", { root });
}

export type MediaPublishRecovery =
  | { state: "clean" }
  | { state: "rolledBack" }
  | { state: "finalized" }
  | { state: "blocked"; message: string }
  /** An interrupted update's changes are back in their files. */
  | { state: "restored"; message: string };

/** The changed files a publish will commit once its planned rewrites and
 * removals apply. Nothing on disk changes. */
export function changedFilesPreview(
  root: string,
  writes: Array<{ path: string; content: string }>,
  removals: string[],
): Promise<ChangedFile[]> {
  return invoke("changed_files_preview", { root, writes, removals });
}

export function publishMedia(
  request: MediaPublishRequest,
  onProgress: (progress: MediaPublishProgress) => void,
): Promise<MediaPublishSummary> {
  if (!inTauri) return invoke("media_publish", { request, onProgress: null });
  const channel = new Channel<MediaPublishProgress>();
  channel.onmessage = onProgress;
  return invoke("media_publish", { request, onProgress: channel });
}

export interface PublicMediaImportRequest {
  repositoryRoot: string;
  sourceFilePath: string;
  directory: string;
}

export interface FileMediaImportRequest extends PublicMediaImportRequest {
  mediaRoot: string;
}

export interface FileMediaItemRequest {
  mediaRoot: string;
  path: string;
}

export interface MoveFileMediaItemRequest extends FileMediaItemRequest {
  destinationDirectory: string;
}

export interface RenameFileMediaItemRequest extends FileMediaItemRequest {
  targetPath: string;
}

type BrowserBackend = {
  invoke: typeof tauriInvoke;
  openDirectory: (defaultPath?: string) => Promise<string | null>;
  openFile: () => Promise<string | null>;
  openFiles: () => Promise<string[]>;
  openImageFile: () => Promise<string | null>;
  openImageFiles: () => Promise<string[]>;
  onCloneProgress: (handler: (progress: CloneProgress) => void) => () => void;
  onAuthDeviceCode: (handler: (authorization: DeviceAuthorization) => void) => () => void;
};

let browserBackend: BrowserBackend | null = null;

/** Installs an explicit browser backend. Production Tauri builds never call this. */
export function setBrowserBackend(backend: BrowserBackend): void {
  browserBackend = backend;
}

function requireBrowserBackend(): BrowserBackend {
  if (!browserBackend) {
    throw new Error(
      "No browser IPC backend is installed. Set VITE_POSTO_MOCK=true for browser builds.",
    );
  }
  return browserBackend;
}

const browserInvoke = ((...args: Parameters<typeof tauriInvoke>) =>
  requireBrowserBackend().invoke(...args)) as typeof tauriInvoke;

export const invoke: typeof tauriInvoke = inTauri ? tauriInvoke : browserInvoke;

export function importImageLibraryAsset(
  plan: ImageLibraryImportRequest,
): Promise<ImageLibraryImportResult> {
  return invoke("import_image_library_asset", { plan });
}

export function inspectMediaFile(path: string): Promise<MediaFileInspection> {
  return invoke("media_inspect_file", { path });
}

export function importPublicMediaFile(request: PublicMediaImportRequest): Promise<string> {
  return invoke("import_public_media_file", { request });
}

export function importFileMediaItem(request: FileMediaImportRequest): Promise<string> {
  return invoke("import_file_media_item", { request });
}

export function createFileMediaDirectory(request: {
  repositoryRoot: string;
  mediaRoot: string;
  directory: string;
}): Promise<void> {
  return invoke("create_file_media_directory", request);
}

export function deleteFileMediaItem(request: FileMediaItemRequest): Promise<void> {
  return invoke("delete_media_file", {
    mediaRoot: request.mediaRoot,
    filePath: request.path,
  });
}

export function renameFileMediaItem(request: RenameFileMediaItemRequest): Promise<void> {
  return invoke("rename_media_file", {
    mediaRoot: request.mediaRoot,
    filePath: request.path,
    targetFilePath: request.targetPath,
  });
}

export function deleteFileMediaDirectory(request: FileMediaItemRequest): Promise<void> {
  return invoke("delete_media_directory", {
    mediaRoot: request.mediaRoot,
    directoryPath: request.path,
  });
}

export function moveFileMediaItem(request: MoveFileMediaItemRequest): Promise<void> {
  return invoke("move_media_file", {
    mediaRoot: request.mediaRoot,
    filePath: request.path,
    destinationDirectory: request.destinationDirectory,
  });
}

export function moveFileMediaDirectory(request: MoveFileMediaItemRequest): Promise<void> {
  return invoke("move_media_directory", {
    mediaRoot: request.mediaRoot,
    directoryPath: request.path,
    destinationDirectory: request.destinationDirectory,
  });
}

export const openDirectory: (defaultPath?: string) => Promise<string | null> = inTauri
  ? (defaultPath) => tauriOpen({ directory: true, defaultPath })
  : (defaultPath) => requireBrowserBackend().openDirectory(defaultPath);

export const openFile: () => Promise<string | null> = inTauri
  ? async () => {
      const selected = await tauriOpen({ multiple: false });
      return typeof selected === "string" ? toFilesystemPath(selected) : null;
    }
  : () => requireBrowserBackend().openFile();

export const openFiles: () => Promise<string[]> = inTauri
  ? async () => {
      const selected = await tauriOpen({ multiple: true });
      const paths = Array.isArray(selected) ? selected : selected ? [selected] : [];
      return paths.map(toFilesystemPath);
    }
  : () => requireBrowserBackend().openFiles();

const IMAGE_FILE_FILTERS = [
  {
    name: "Images",
    extensions: ["avif", "gif", "heic", "heif", "jpeg", "jpg", "png", "svg", "tif", "tiff", "webp"],
  },
];

async function decodeBitmap(blob: Blob): Promise<ImageBitmap> {
  // EXIF orientation is baked in so portrait photos aren't rotated; retry
  // without the option for engines that reject it.
  try {
    return await createImageBitmap(blob, { imageOrientation: "from-image" });
  } catch {
    return createImageBitmap(blob);
  }
}

/** Transcodes already-read image bytes to a JPEG temp file and returns its
 * absolute path. Decoding from an in-memory Blob keeps the canvas same-origin
 * (no asset-protocol taint blocking the export); WKWebView supplies the HEIC
 * decoder. */
async function convertBytesToJpeg(bytes: Uint8Array): Promise<string> {
  let bitmap: ImageBitmap;
  try {
    bitmap = await decodeBitmap(new Blob([bytes]));
  } catch {
    throw new Error("Could not decode the selected image.");
  }
  try {
    const canvas = document.createElement("canvas");
    canvas.width = bitmap.width;
    canvas.height = bitmap.height;
    const context = canvas.getContext("2d");
    if (!context) throw new Error("Could not prepare the image for import.");
    context.drawImage(bitmap, 0, 0);
    const output = await new Promise<Blob>((resolve, reject) => {
      canvas.toBlob(
        (result) =>
          result ? resolve(result) : reject(new Error("Could not convert the image to JPEG.")),
        "image/jpeg",
        0.92,
      );
    });
    const out = Array.from(new Uint8Array(await output.arrayBuffer()));
    return invoke<string>("write_temp_image", { bytes: out, extension: "jpg" });
  } finally {
    bitmap.close();
  }
}

/** Converted JPEGs mapped to the originals they came from. Converting drops
 * the original's metadata, so metadata is read from the original. */
const convertedSources = new Map<string, string>();

async function prepareImageSource(path: string): Promise<string> {
  // The picker's extension can't be trusted — iOS hands HEIFs back named
  // ".jpeg" — so sniff the file's actual content server-side and only re-encode
  // true HEIFs, which the site (and most browsers) can't render.
  if (!(await invoke<boolean>("probe_image_is_heif", { path }))) return path;
  const bytes = new Uint8Array(await invoke<number[]>("read_image_bytes", { path }));
  const converted = await convertBytesToJpeg(bytes);
  convertedSources.set(converted, path);
  return converted;
}

export interface ImageDetails {
  captureDate: string | null;
  dimensions: { width: number; height: number } | null;
}

/** The size, and when needed the capture date, of an image on a CDN. Only the
 * start of the file is downloaded unless the rest is needed. */
export function readRemoteImageDetails(url: string, needsDate: boolean): Promise<ImageDetails> {
  return invoke("media_remote_image_details", { url, needsDate });
}

/** A tiny copy of a local image as a `data:` URI, for a placeholder field. */
export function mediaPlaceholder(path: string): Promise<string> {
  return invoke("media_placeholder", { path });
}

export interface RemoteDeriveRequest {
  source: unknown;
  /** The original's object key, and where it can be downloaded. */
  key: string;
  url: string;
  derived?: {
    format: "webp" | "jpeg";
    quality: number;
    sizes: Array<{ key: string; width: number; height: number }>;
  };
  placeholder: boolean;
}

/** Makes what an image already on a CDN is missing: sizes, uploaded beside
 * it, and a placeholder. The original is only downloaded when needed. */
export function deriveRemoteMedia(
  request: RemoteDeriveRequest,
): Promise<{ placeholder: string | null; uploaded: number }> {
  return invoke("media_derive_remote", { request });
}

/** A photo's capture date and display size. A converted HEIC is measured as
 * imported, while its date comes from the original, since converting drops it. */
export async function readImageDetails(path: string): Promise<ImageDetails> {
  const details = await invoke<ImageDetails>("media_image_details", { path });
  const original = convertedSources.get(path);
  if (!original) return details;
  const source = await invoke<ImageDetails>("media_image_details", { path: original });
  return { ...details, captureDate: source.captureDate ?? details.captureDate };
}

/** Normalizes chosen or dropped source images so the importer always receives a
 * format the app can preview and the published site can render — HEIC/HEIF are
 * transcoded to JPEG, everything else passes through untouched. */
export async function prepareImageSources(paths: string[]): Promise<string[]> {
  if (!inTauri) return paths;
  return Promise.all(paths.map(prepareImageSource));
}

/** The iOS picker returns `file://` URLs, but every filesystem consumer (the
 * native importer, the byte reader, the format probe) expects a plain path, so
 * strip the scheme and percent-decode. Plain paths (desktop) pass through. */
function toFilesystemPath(path: string): string {
  if (!path.startsWith("file://")) return path;
  try {
    return decodeURIComponent(new URL(path).pathname);
  } catch {
    return decodeURIComponent(path.slice("file://".length));
  }
}

export const openImageFile: () => Promise<string | null> = inTauri
  ? async () => {
      const selected = await tauriOpen({ multiple: false, filters: IMAGE_FILE_FILTERS });
      return typeof selected === "string" ? toFilesystemPath(selected) : null;
    }
  : () => requireBrowserBackend().openImageFile();

export const openImageFiles: () => Promise<string[]> = inTauri
  ? async () => {
      const selected = await tauriOpen({ multiple: true, filters: IMAGE_FILE_FILTERS });
      const paths = Array.isArray(selected) ? selected : selected ? [selected] : [];
      return paths.map(toFilesystemPath);
    }
  : () => requireBrowserBackend().openImageFiles();

const fileDropRouter = createFileDropRouter();
let fileDropUnlisten: Promise<() => void> | null = null;

/** Routes native desktop file drops through one shared integration point.
 * The highest-priority surface owns the event; recency breaks priority ties. */
export function onFileDrop(
  handler: FileDropHandler,
  options: { priority: number; accepts?: FileDropAcceptance },
): () => void {
  const unregister = fileDropRouter.register(handler, options.priority, options.accepts);
  if (inTauri && !fileDropUnlisten) {
    fileDropUnlisten = getCurrentWebview().onDragDropEvent((event) => {
      if (event.payload.type === "drop") {
        const { paths, position } = event.payload;
        void getCurrentWindow()
          .scaleFactor()
          .then((scaleFactor) => {
            const pointer = position.toLogical(scaleFactor);
            fileDropRouter.dispatch(paths, { pointer: { x: pointer.x, y: pointer.y } });
          })
          .catch(() => fileDropRouter.dispatch(paths));
      }
    });
  }
  return () => {
    unregister();
    if (fileDropRouter.size === 0 && fileDropUnlisten) {
      const unlisten = fileDropUnlisten;
      fileDropUnlisten = null;
      void unlisten.then((stop) => stop());
    }
  };
}

/** URL that loads a local file in the webview, or null outside Tauri. */
export function assetUrl(absolutePath: string): string | null {
  return inTauri ? convertFileSrc(absolutePath) : null;
}

const thumbnailRequests = new Map<string, Promise<string | null>>();

/** Returns a cached, bounded preview URL and falls back to the source when its
 * format cannot be decoded by the native thumbnailer. Requests are only
 * deduplicated while in flight so filesystem edits get a fresh cache key. */
export function thumbnailUrl(
  absolutePath: string,
  maxWidth = 320,
  maxHeight = 240,
): Promise<string | null> {
  const original = assetUrl(absolutePath);
  if (!original) return Promise.resolve(null);
  const key = `${absolutePath}:${maxWidth}:${maxHeight}`;
  const pending = thumbnailRequests.get(key);
  if (pending) return pending;
  const request = invoke<string>("image_thumbnail", {
    path: absolutePath,
    maxWidth,
    maxHeight,
  })
    .then((path) => assetUrl(path) ?? original)
    .catch(() => original)
    .finally(() => thumbnailRequests.delete(key));
  thumbnailRequests.set(key, request);
  return request;
}

/** Open a path in the OS file manager; no-op outside Tauri. */
export const openPath: (absolutePath: string) => Promise<void> = inTauri
  ? tauriOpenPath
  : async () => {};

/** Open an external URL in the system browser. */
export const openUrl: (url: string) => Promise<void> = inTauri
  ? tauriOpenUrl
  : async (url) => {
      window.open(url, "_blank", "noopener,noreferrer");
    };

/** Open a URL in an in-app browser tab over the app (mobile; falls back to
 * the system browser where no in-app tab exists). */
export function openUrlInApp(url: string): Promise<void> {
  return invoke("open_in_app_browser", { url });
}

/** Dismiss the in-app browser tab if one is presented. */
export function closeInAppBrowser(): Promise<void> {
  return invoke("close_in_app_browser");
}

/**
 * Subscribes to the backend's debounced `fs-changed` events (absolute paths
 * touched outside or inside the app). Returns an unsubscribe function; no-op
 * outside Tauri, where there is no real filesystem to watch.
 */
export function onFsChanged(handler: (paths: string[]) => void): () => void {
  if (!inTauri) return () => {};
  const unlisten = listen<string[]>("fs-changed", (event) => handler(event.payload));
  return () => {
    void unlisten.then((fn) => fn());
  };
}

/** Subscribes to the native application menu's request to open settings. */
export function onOpenSettings(handler: () => void): () => void {
  if (!inTauri) return () => {};
  const unlisten = listen("open-settings", handler);
  return () => {
    void unlisten.then((fn) => fn());
  };
}

/** Subscribes to the native File menu's recognized-file picker command. */
export function onOpenFile(handler: () => void): () => void {
  if (!inTauri) return () => {};
  const unlisten = listen("open-file", handler);
  return () => {
    void unlisten.then((fn) => fn());
  };
}

/** Keeps the native open-file item disabled until a project is active. */
export function setOpenFileMenuEnabled(enabled: boolean): Promise<void> {
  if (!inTauri) return Promise.resolve();
  return invoke("set_open_file_menu_enabled", { enabled });
}

/** Subscribes to the native File menu's repository-opening commands. */
export function onOpenRepository(handler: () => void): () => void {
  if (!inTauri) return () => {};
  const unlisten = listen("open-repository", handler);
  return () => {
    void unlisten.then((fn) => fn());
  };
}

export function onOpenRecent(handler: () => void): () => void {
  if (!inTauri) return () => {};
  const unlisten = listen("open-recent", handler);
  return () => {
    void unlisten.then((fn) => fn());
  };
}

export function onOpenSiblingProject(handler: () => void): () => void {
  if (!inTauri) return () => {};
  const unlisten = listen("open-sibling-project", handler);
  return () => {
    void unlisten.then((fn) => fn());
  };
}

/** Keeps repository commands in sync with the current app session. */
export function setRepositoryMenuItemsEnabled(
  hasRecent: boolean,
  canOpenSibling: boolean,
): Promise<void> {
  if (!inTauri) return Promise.resolve();
  return invoke("set_repository_menu_items_enabled", { hasRecent, canOpenSibling });
}

/** Subscribes to the native View menu's fullscreen-editor command. */
export function onOpenFullscreenEditor(handler: () => void): () => void {
  if (!inTauri) return () => {};
  const unlisten = listen("open-fullscreen-editor", handler);
  return () => {
    void unlisten.then((fn) => fn());
  };
}

/** Subscribes to the native View menu's shared sidebar toggle command. */
export function onToggleSidebar(handler: () => void): () => void {
  if (!inTauri) return () => {};
  const unlisten = listen("toggle-sidebar", handler);
  return () => {
    void unlisten.then((fn) => fn());
  };
}

/** Keeps the native fullscreen-editor menu item in sync with project availability. */
export function setFullscreenEditorMenuEnabled(enabled: boolean): Promise<void> {
  if (!inTauri) return Promise.resolve();
  return invoke("set_fullscreen_editor_menu_enabled", { enabled });
}

/** Subscribes to progress updates for the active managed-repository clone. */
export function onCloneProgress(handler: (progress: CloneProgress) => void): () => void {
  if (!inTauri) return requireBrowserBackend().onCloneProgress(handler);
  const unlisten = listen<CloneProgress>("clone-progress", (event) => handler(event.payload));
  return () => {
    void unlisten.then((fn) => fn());
  };
}

/** Subscribes to the public code emitted while GitHub sign-in is pending. */
export function onAuthDeviceCode(
  handler: (authorization: DeviceAuthorization) => void,
): () => void {
  if (!inTauri) return requireBrowserBackend().onAuthDeviceCode(handler);
  const unlisten = listen<DeviceAuthorization>("auth-device-code", (event) =>
    handler(event.payload),
  );
  return () => {
    void unlisten.then((fn) => fn());
  };
}
