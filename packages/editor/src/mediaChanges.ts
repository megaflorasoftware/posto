/**
 * Changes to a site's media, and what publishing would do with media for a CDN.
 * Rust makes them, with everything on the site that mentions the media
 * (crates/posto-engine/src/mobile/media.rs). Save open edits first.
 */
import { invoke, type MediaPublishRequest } from "@posto/ipc";
import type { ImageLibraryAsset } from "@posto/core/project/mediaLibrary";
import type { LoadedProject } from "@posto/core/project/project";
import type { SiteConfig } from "@posto/core/site/config";

/** What to ask before a change: some files mention the media in a way that
 * can't be updated. Nothing has changed yet. The same change with `agreed` goes
 * on regardless. */
export interface MediaQuestion {
  title: string;
  message: string;
}

export function renameMedia(
  root: string,
  config: SiteConfig,
  change: { mediaRoot: string; path: string; filename: string; agreed: boolean },
): Promise<MediaQuestion | null> {
  return invoke("rename_media", { root, config, ...change });
}

export function moveMedia(
  root: string,
  config: SiteConfig,
  change: {
    mediaRoot: string;
    files: string[];
    folders: string[];
    destination: string;
    agreed: boolean;
  },
): Promise<MediaQuestion | null> {
  return invoke("move_media", { root, config, ...change });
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
    agreed: boolean;
  },
): Promise<MediaQuestion | null> {
  const { project, config } = loaded;
  return invoke("save_library_image", { root, project: project.type, config, ...change });
}

export function moveLibraryImages(
  root: string,
  loaded: LoadedProject,
  change: {
    library: string;
    /** The paths of their metadata. */
    entries: string[];
    folders: string[];
    destination: string;
    agreed: boolean;
  },
): Promise<MediaQuestion | null> {
  const { project, config } = loaded;
  return invoke("move_library_images", { root, project: project.type, config, ...change });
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
