// Where `.posto/` keeps a site's settings, and how lists show and sort their
// entries by them. Rust reads and writes the files (crates/posto-core).

export const POSTO_INDEX_PATH = ".posto/index.json";
export const POSTO_COLLECTIONS_DIR = ".posto/collections";

export interface PostoSort {
  /** Frontmatter field the entries sort by (`fields.date` or plain `date`),
   * or LABEL_SORT for the composite entry label. */
  by: string;
  direction: "asc" | "desc";
}

/** Field name a sort/template token refers to (`fields.date` → `date`). */
function fieldName(token: string): string {
  return token.startsWith("fields.") ? token.slice("fields.".length) : token;
}

/**
 * Expands an entry-name template over a file's frontmatter scalars:
 * `{fields.x}` (or `{x}`) inserts the raw value, missing fields insert
 * nothing. Returns null when the result is effectively empty, so callers
 * fall back to the frontmatter title / filename.
 */
export function expandEntryName(
  template: string,
  frontmatter: Record<string, string> | null | undefined,
): string | null {
  const expanded = template
    .replace(/\{([^}]+)\}/g, (_, token: string) => frontmatter?.[fieldName(token)] ?? "")
    .trim();
  return expanded === "" ? null : expanded;
}

/** Sort token for the composite entry label (the expanded `entryName`
 * template, else the frontmatter title / filename) instead of a single
 * frontmatter field. Bare on purpose — field tokens are written
 * `fields.<name>`, so the two can't collide. */
export const LABEL_SORT = "label";

export type SortComparisonMode = "numeric" | "lexical";

/** Chooses one comparison mode for a complete list, avoiding pairwise mode changes. */
export function sortComparisonMode(values: string[]): SortComparisonMode {
  const populated = values.filter((value) => value !== "");
  return populated.length > 0 && populated.every((value) => Number.isFinite(Number(value)))
    ? "numeric"
    : "lexical";
}

/**
 * Ordered comparison of two sort values using the mode selected for the full
 * list. Lexical mode keeps natural collation for embedded numbers. Missing or
 * empty values are always smallest, so direction alone determines which end
 * they occupy.
 */
export function compareSortValues(
  va: string,
  vb: string,
  direction: "asc" | "desc",
  mode: SortComparisonMode = sortComparisonMode([va, vb]),
): number {
  const cmp =
    va === vb
      ? 0
      : va === ""
        ? -1
        : vb === ""
          ? 1
          : mode === "numeric"
            ? Number(va) - Number(vb)
            : va.localeCompare(vb, undefined, { sensitivity: "base", numeric: true });
  return direction === "desc" ? -cmp : cmp;
}

/** Comparator over frontmatter scalars for a collection's sort spec. */
export function compareBySort(
  a: Record<string, string> | null | undefined,
  b: Record<string, string> | null | undefined,
  sort: PostoSort,
  mode?: SortComparisonMode,
): number {
  const name = fieldName(sort.by);
  return compareSortValues(a?.[name] ?? "", b?.[name] ?? "", sort.direction, mode);
}

export function sortValue(
  frontmatter: Record<string, string> | null | undefined,
  sort: PostoSort,
): string {
  return frontmatter?.[fieldName(sort.by)] ?? "";
}
