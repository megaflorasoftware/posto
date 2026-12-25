// CDN-backed media sources. A site's schema declares that a field or library
// uses a source by name; `.posto/index.json` supplies that source's connection
// details, which Rust parses. Secrets are never part of this model: they stay in each device's
// keychain.

export type CdnProvider = "bunny" | "s3";

/** Smaller copies Publish makes of each image it uploads, for `srcset`. */
export interface CdnImageSizes {
  /** Widths in pixels, smallest first. Wider than the photo are skipped. */
  widths: number[];
  format: "webp" | "jpeg";
  /** 1 to 100. */
  quality: number;
}

export interface CdnSource {
  /** Name referenced by schemas, e.g. `value=posto.media.cdn`. */
  name: string;
  label?: string;
  provider: CdnProvider;
  /** Bunny storage zone name or S3 bucket. */
  bucket: string;
  /** Bunny primary region code or S3 signing region. */
  region?: string;
  /** Folder inside the bucket that holds this source's objects. */
  prefix?: string;
  /** Public base URL stored in content, without a trailing slash. */
  publicUrl: string;
  /** S3 API endpoint. Required for the `s3` provider. */
  endpoint?: string;
  /** Addresses S3 buckets by path instead of by subdomain. */
  pathStyle?: boolean;
  images?: CdnImageSizes;
}

/** WebP can't store larger images. */
const MAX_IMAGE_SIDE = 16_383;
/** Formats Posto can decode to make sizes from. */
const RESIZABLE = new Set(["image/jpeg", "image/png", "image/webp", "image/tiff", "image/bmp"]);

export interface DerivedImageSize {
  key: string;
  width: number;
  height: number;
}

/**
 * The sizes Publish makes of one original. Each is named after the original's
 * key, which already holds its content hash, plus the width and quality, so
 * changing a setting gives new URLs and a size's name says what made it:
 * `photo/harbor-1a2b3c4d.jpg` gets `photo/harbor-1a2b3c4d-1600w-q80.webp`.
 */
export function derivedImageSizes(
  source: Pick<CdnSource, "images">,
  key: string,
  contentType: string,
  dimensions: { width: number; height: number } | null,
): DerivedImageSize[] {
  const images = source.images;
  if (!images || !dimensions || dimensions.width < 1 || !RESIZABLE.has(contentType)) return [];
  // Never upscale. A photo narrower than every width gets one at its own size.
  const fitting = images.widths.filter((width) => width <= dimensions.width);
  const widths = fitting.length > 0 ? fitting : [Math.min(dimensions.width, MAX_IMAGE_SIDE)];
  const base = key.replace(/\.[^./]+$/, "");
  const extension = images.format === "jpeg" ? "jpg" : "webp";
  return widths.map((width) => ({
    key: `${base}-${width}w-q${images.quality}.${extension}`,
    width,
    height: Math.min(
      MAX_IMAGE_SIDE,
      Math.max(1, Math.round((width * dimensions.height) / dimensions.width)),
    ),
  }));
}

/** A `srcset` attribute value listing each size by its width. */
export function srcsetFor(source: Pick<CdnSource, "publicUrl">, sizes: DerivedImageSize[]): string {
  return sizes.map((size) => `${cdnObjectUrl(source, size.key)} ${size.width}w`).join(", ");
}

/** Whether a stored media value is an absolute URL rather than a local path. */
export function isRemoteMediaUrl(value: string): boolean {
  return /^https?:\/\//i.test(value.trim());
}

function safeKeySegment(segment: string): string {
  return segment
    .trim()
    .replace(/[^A-Za-z0-9._-]+/g, "-")
    .replace(/-{2,}/g, "-")
    .replace(/^[.-]+|[.-]+$/g, "");
}

/** Builds a stable object key. The content hash gives replaced images a new URL,
 * so CDN caches can't serve stale files and retries reuse finished uploads. */
export function cdnObjectKey(
  source: Pick<CdnSource, "prefix">,
  folder: string,
  filename: string,
  sha256: string,
): string {
  const dot = filename.lastIndexOf(".");
  const stem = dot > 0 ? filename.slice(0, dot) : filename;
  const extension = dot > 0 ? safeKeySegment(filename.slice(dot + 1)).toLowerCase() : "";
  const name = `${safeKeySegment(stem) || "image"}-${sha256.slice(0, 8)}`;
  return [
    ...(source.prefix ? [source.prefix] : []),
    ...folder.split(/[\\/]/).map(safeKeySegment).filter(Boolean),
    extension ? `${name}.${extension}` : name,
  ].join("/");
}

/** Public URL stored in content for an object key. */
export function cdnObjectUrl(source: Pick<CdnSource, "publicUrl">, key: string): string {
  return `${source.publicUrl}/${key.split("/").map(encodeURIComponent).join("/")}`;
}

/** The source and object key behind a public CDN URL, when it is one of ours. */
export function cdnObjectForUrl(
  sources: CdnSource[],
  url: string,
): { source: CdnSource; key: string } | null {
  for (const source of sources) {
    const base = `${source.publicUrl}/`;
    if (!url.startsWith(base)) continue;
    let key: string;
    try {
      key = url.slice(base.length).split("/").map(decodeURIComponent).join("/");
    } catch {
      return null;
    }
    const safe = key
      .split("/")
      .every((segment) => segment !== "" && segment !== "." && segment !== "..");
    const inPrefix = !source.prefix || key.startsWith(`${source.prefix}/`);
    return safe && inPrefix ? { source, key } : null;
  }
  return null;
}
