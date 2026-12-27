import { isScalar } from "yaml";
import { parseFile } from "./frontmatter";

/**
 * Returns non-empty scalar frontmatter values in their sidebar representation,
 * by the names templates have for them: `title`, and `seo.title` for one in an
 * object. YAML numbers and booleans are normalized with `String`; sequences,
 * nulls, and invalid frontmatter are omitted.
 */
export function scalarFrontmatter(content: string): Record<string, string> | null {
  const parsed = parseFile(content);
  if (parsed.error || !parsed.hadFrontmatter) return null;
  const values = parsed.doc.toJSON() as unknown;
  if (!values || typeof values !== "object" || Array.isArray(values)) return null;

  const texts = namedTexts(values as Record<string, unknown>, (path, value) => {
    if (typeof value === "string") return value.trim() === "" ? null : value;
    if (typeof value === "boolean") return String(value);
    if (typeof value !== "number") return null;
    const node = parsed.doc.getIn(path, true);
    // The YAML package accepts leading-zero integers as numbers even though
    // the editor's filename/sort metadata treats that spelling as an ID.
    const source = isScalar(node) ? node.source : undefined;
    return typeof source === "string" && /^[+-]?0\d+$/.test(source) ? source : String(value);
  });
  const pairs = [...texts].filter((pair): pair is [string, string] => pair[1] !== null);
  return pairs.length > 0 ? Object.fromEntries(pairs) : null;
}

/** As Rust's `texts_by_name`. A name without a text still takes it from whatever
 * a dot would lead to. */
function namedTexts(
  values: Record<string, unknown>,
  text: (path: string[], value: unknown) => string | null,
  path: string[] = [],
): Map<string, string | null> {
  const entries = Object.entries(values);
  const named = new Map(entries.map(([key, value]) => [key, text([...path, key], value)]));
  const dots = (key: string) => key.split(".").length;
  const objects = entries.filter(
    (entry): entry is [string, Record<string, unknown>] =>
      entry[1] !== null && typeof entry[1] === "object" && !Array.isArray(entry[1]),
  );
  for (const [key, object] of objects.sort(([a], [b]) => dots(a) - dots(b))) {
    for (const [name, found] of namedTexts(object, text, [...path, key])) {
      if (!named.has(`${key}.${name}`)) named.set(`${key}.${name}`, found);
    }
  }
  return named;
}
