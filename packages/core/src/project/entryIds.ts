import { slug as githubSlug } from "github-slugger";

/** The IDs image library entries have, from their paths as Astro's glob loader
 * makes them. For other entries, ask Rust. */
export function pathEntryId(relPath: string, slug?: string | null): string {
  if (slug) return slug;
  const withoutExt = relPath.replace(/\.[^./]+$/, "");
  return withoutExt
    .split("/")
    .map((segment) => githubSlug(segment))
    .join("/")
    .replace(/\/index$/, "");
}
