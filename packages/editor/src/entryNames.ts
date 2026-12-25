import type { FileEntry } from "@posto/ipc";
import type { ContentEntry, FieldTemplateSchema } from "@posto/core/pagescms/config";

/** The last part of a path. */
export function basename(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}

/** The name an open file goes by: a data entry's ID, or its folder's name when
 * that is all of the entry. */
export function entryFilename(file: {
  path: string;
  folder?: string | null;
  dataEntry?: FileEntry["dataEntry"];
}): string {
  return file.dataEntry?.id ?? basename(file.folder ?? file.path);
}

/** Whether the user can change an open file's name, and what gives it one. */
export function filenameRules(
  entry: ContentEntry | null,
  dataEntry: FileEntry["dataEntry"],
  name: string,
): { schema: FieldTemplateSchema | undefined; readOnly: boolean; regenerate: string | null } {
  const schema: FieldTemplateSchema | undefined =
    entry?.fieldSchemas?.filename ??
    (entry?.filename ? { template: entry.filename, editBehavior: "controlled" } : undefined);
  const readOnly =
    dataEntry !== undefined ||
    // `.posto` names a collection that is one file, so renaming it loses it.
    entry?.type === "file" ||
    // Its name is what makes this the page of its folder.
    name.startsWith("_index.") ||
    Boolean(schema?.template && schema.editBehavior === "controlled");
  const manual = !readOnly && schema?.editBehavior === "manual";
  return { schema, readOnly, regenerate: (manual && schema.template) || null };
}
