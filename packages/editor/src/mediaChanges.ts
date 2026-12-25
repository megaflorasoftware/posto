/**
 * A site's media: what there is, changes to it, and what publishing would do
 * with media for a CDN. Rust does it all, with everything on the site that
 * mentions the media (crates/posto-engine/src/mobile/media.rs). Run changes
 * between the open file's saves ({@link RunChange}).
 */
import { invoke, type FileEntry, type MediaPublishRequest } from "@posto/ipc";
import type { ImageLibraryAsset } from "@posto/core/project/mediaLibrary";
import type { LoadedProject } from "@posto/core/project/project";
import type { CdnSource } from "@posto/core/media/sources";
import type { SiteConfig } from "@posto/core/site/config";
import type { FileChanges } from "./fileChanges";

export interface MediaFolderFiles {
  directoryRoot: string;
  files: FileEntry[];
  directories: string[];
}

/** The media in a folder of the site, by its path from there, and the folders in
 * it to show. */
export function listMedia(
  root: string,
  config: SiteConfig,
  folder: string,
): Promise<MediaFolderFiles> {
  return invoke("list_media", { root, config, folder });
}

/** Copies files on this device into a folder of static files, but for those that
 * aren't media. Resolves to their new paths. */
export function importMedia(
  root: string,
  config: SiteConfig,
  input: { folder: string; directory: string; sources: string[] },
): Promise<string[]> {
  return invoke("import_media", { root, config, ...input });
}

/** What to ask before a change. Nothing has changed yet. */
export interface MediaQuestion {
  title: string;
  message: string;
  /** What it's about. The same change goes on once it's given these as
   * `agreed`. */
  files: string[];
}

export interface MediaChanged extends FileChanges {
  question: MediaQuestion | null;
  /** What went wrong after a part of it was done. */
  error: string | null;
}

export function renameMedia(
  root: string,
  config: SiteConfig,
  change: { folder: string; path: string; filename: string; agreed: string[] },
): Promise<MediaChanged> {
  return invoke("rename_media", { root, config, ...change });
}

/** Files and folders in a folder of static files. */
interface ChosenMedia {
  folder: string;
  files: string[];
  folders: string[];
  agreed: string[];
}

export function moveMedia(
  root: string,
  config: SiteConfig,
  change: ChosenMedia & { destination: string },
): Promise<MediaChanged> {
  return invoke("move_media", { root, config, ...change });
}

export function deleteMedia(
  root: string,
  config: SiteConfig,
  change: ChosenMedia,
): Promise<MediaChanged> {
  return invoke("delete_media", { root, config, ...change });
}

/** Saves the edited values of a library's entry. `filename` is its image's new
 * name, or null to keep it. */
export function saveLibraryImage(
  root: string,
  loaded: LoadedProject,
  change: {
    library: string;
    asset: ImageLibraryAsset;
    metadata: Record<string, unknown>;
    filename: string | null;
    agreed: string[];
  },
): Promise<MediaChanged> {
  const { project, config } = loaded;
  return invoke("save_library_image", { root, project: project.type, config, ...change });
}

/** Entries of a library, by the paths of their metadata, and folders in it. */
export interface ChosenImages {
  library: string;
  entries: string[];
  folders: string[];
}

export function moveLibraryImages(
  root: string,
  loaded: LoadedProject,
  change: ChosenImages & { destination: string; agreed: string[] },
): Promise<MediaChanged> {
  const { project, config } = loaded;
  return invoke("move_library_images", { root, project: project.type, config, ...change });
}

/** Publish deletes those that are on a CDN from there. */
export function deleteLibraryImages(
  root: string,
  config: SiteConfig,
  change: ChosenImages & { agreed: string[] },
): Promise<MediaChanged> {
  return invoke("delete_library_images", { root, config, ...change });
}

/** What validating entries needs. */
export interface ValidationNeeds {
  /** Why there's nothing to validate in the library. */
  notApplicable: string | null;
  /** The CDN sources it uploads to, which need a password first. */
  sources: CdnSource[];
}

export function libraryValidationNeeds(
  root: string,
  config: SiteConfig,
  chosen: ChosenImages,
): Promise<ValidationNeeds> {
  return invoke("library_validation_needs", { root, config, ...chosen });
}

/** What Publish would do with media for a CDN. Planning changes nothing. */
export interface MediaPublishPlan extends Pick<
  MediaPublishRequest,
  "uploads" | "writes" | "removals" | "deletes"
> {
  /** Problems that must be fixed before Publish can continue. */
  blockers: string[];
  uploadNotes: string[];
  deleteNote: string | null;
  /** Why some images keep their local copy, or don't upload. */
  keptNotes: string[];
}

export function planMediaPublish(root: string, config: SiteConfig): Promise<MediaPublishPlan> {
  return invoke("plan_media_publish", { root, config });
}

/** How many images wait for a CDN, so that Publish can be offered for only
 * those. */
export function countPendingMedia(root: string, config: SiteConfig): Promise<number> {
  return invoke("count_pending_media", { root, config });
}
