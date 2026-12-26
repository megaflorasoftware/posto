// Where a site keeps the files its pages show, and the address each is served
// at. Rust reads it from the framework's config (posto_core::project::layout);
// this turns paths into addresses with it and back.

/** A folder whose files the site serves as they are. */
export interface StaticFolder {
  /** Relative to the site; empty for the site itself. */
  path: string;
  /** What its files' addresses start with, before the slash. */
  url: string;
  /** Files and folders in it that aren't served, relative to the site. */
  except?: string[];
  /** What starts with an underscore isn't served either. */
  skipsUnderscored?: boolean;
}

export interface SiteLayout {
  /** New files go in the first, so there always is one. */
  staticFolders: StaticFolder[];
  /** Files served by themselves. */
  files?: Array<{ path: string; url: string }>;
  /** Folders of images that the framework takes from there when it builds.
   * Without a `url`, content uses their path from the document. */
  sourceFolders?: Array<{ path: string; url?: string }>;
  /** What a page puts before the address of a static file: `/docs`. */
  base?: string;
  /** What shows the documents puts `base` there itself, so it's understood in
   * an address and not written. */
  addsBase?: boolean;
  /** A page that is a folder's `index` has the images in it, and refers to them
   * by their path from there. */
  pageFiles?: boolean;
  /** A folder's `_index` is the page of the section that the folder is. */
  sectionPages?: boolean;
  /** What the site's collections call the files of folders, besides `index`. */
  indexNames?: string[];
}

/** What a site has when its config doesn't say. */
export const DEFAULT_LAYOUT: SiteLayout = { staticFolders: [{ path: "public", url: "" }] };

export function layoutOf(config: { layout?: SiteLayout } | null): SiteLayout {
  return config?.layout ?? DEFAULT_LAYOUT;
}

/** Absolute path of a folder of the site, which can be the site itself. */
export function siteFolder(root: string, path: string): string {
  return path === "" ? root : `${root}/${path}`;
}

/** The folder whose images documents refer to by path, such as Astro's `src`. */
export function sourceFolder(layout: SiteLayout): string | null {
  return layout.sourceFolders?.find((folder) => folder.url === undefined)?.path ?? null;
}

function below(folder: string, path: string): string | null {
  if (folder === "") return path;
  return path.startsWith(`${folder}/`) ? path.slice(folder.length + 1) : null;
}

function serves(folder: StaticFolder, path: string): boolean {
  const inner = below(folder.path, path);
  if (inner === null) return false;
  const hidden = (name: string) =>
    name.startsWith(".") || (folder.skipsUnderscored === true && name.startsWith("_"));
  return (
    !inner.split("/").some(hidden) &&
    !(folder.except ?? []).some((except) => path === except || below(except, path) !== null)
  );
}

function encodePath(path: string): string {
  return path
    .split("/")
    .map((segment) =>
      encodeURIComponent(segment).replace(
        /[!'()*]/g,
        (character) => `%${character.charCodeAt(0).toString(16).toUpperCase()}`,
      ),
    )
    .join("/");
}

/** The address a page uses for the file at `path`, relative to the site,
 * escaped. Null when the site doesn't serve it as it is. */
export function staticAddress(layout: SiteLayout, path: string): string | null {
  const base = layout.addsBase ? "" : (layout.base ?? "");
  const single = layout.files?.find((file) => file.path === path);
  if (single) return base + encodePath(single.url);
  const [folder] = layout.staticFolders
    .filter((candidate) => serves(candidate, path))
    .sort((a, b) => b.path.length - a.path.length);
  return folder ? base + encodePath(`${folder.url}/${below(folder.path, path)}`) : null;
}

/** Whether a file is one of the page's own, which it refers to by path:
 * `content/posts/trip/index.md` has what's in its folder. Both are relative to
 * the site. */
function isPageFile(layout: SiteLayout, document: string, path: string): boolean {
  const slash = document.lastIndexOf("/");
  const stem = document.slice(slash + 1).split(".")[0];
  const isIndex =
    stem === "index" ||
    (stem === "_index" && layout.sectionPages === true) ||
    (layout.indexNames ?? []).includes(stem);
  const hasFiles =
    layout.pageFiles === true || layout.staticFolders.some((folder) => serves(folder, document));
  return slash > 0 && isIndex && hasFiles && below(document.slice(0, slash), path) !== null;
}

/** The address the text of a document has for a file of the site, or null when
 * it goes by the file's path from the document. */
export function addressInDocument(
  layout: SiteLayout,
  document: string,
  path: string,
): string | null {
  if (isPageFile(layout, document, path)) return null;
  const address = staticAddress(layout, path);
  if (address !== null) return address;
  for (const folder of layout.sourceFolders ?? []) {
    const inner = folder.url === undefined ? null : below(folder.path, path);
    if (inner !== null) return `${folder.url}/${encodePath(inner)}`;
  }
  return null;
}

/** Where the file at an address from the site's top would be, relative to the
 * site. `address` has no escapes. */
export function fileAtAddress(layout: SiteLayout, address: string): string | null {
  if (!address.startsWith("/")) return null;
  const base = layout.base ?? "";
  const path = base !== "" && address.startsWith(`${base}/`) ? address.slice(base.length) : address;
  const single = layout.files?.find((file) => file.url === path);
  if (single) return single.path;
  const addressed = (layout.sourceFolders ?? []).flatMap(({ path: folder, url }) =>
    url === undefined ? [] : [{ path: folder, url }],
  );
  const [folder] = [
    ...[...layout.staticFolders].reverse().sort((a, b) => b.url.length - a.url.length),
    ...addressed,
  ].filter((candidate) => path.startsWith(`${candidate.url}/`));
  if (!folder) return null;
  const inner = path.slice(folder.url.length + 1);
  return folder.path === "" ? inner : `${folder.path}/${inner}`;
}
