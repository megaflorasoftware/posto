// Where `.posto/` keeps a site's settings, which Rust reads and writes
// (crates/posto-core).

export const POSTO_INDEX_PATH = ".posto/index.json";
export const POSTO_COLLECTIONS_DIR = ".posto/collections";

/** Sort token for the composite entry label (the expanded `entryName`
 * template, else the frontmatter title / filename) instead of a single
 * frontmatter field. Bare on purpose — field tokens are written
 * `fields.<name>`, so the two can't collide. */
export const LABEL_SORT = "label";
