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

/** Whether a stored media value is an absolute URL rather than a local path. */
export function isRemoteMediaUrl(value: string): boolean {
  return /^https?:\/\//i.test(value.trim());
}

/** Public URL stored in content for an object key. */
export function cdnObjectUrl(source: Pick<CdnSource, "publicUrl">, key: string): string {
  return `${source.publicUrl}/${key.split("/").map(encodeURIComponent).join("/")}`;
}
