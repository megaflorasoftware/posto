import { invoke, type FileEntry, type FileGroup } from "@posto/ipc";
import { fieldApplies, type ContentEntry } from "@posto/core/pagescms/config";
import {
  appendDataEntry,
  parseDataDocument,
  removeDataEntry,
  serializeDataDocument,
} from "@posto/core/project/dataDocument";

function nextId(group: FileGroup): string {
  const taken = new Set(group.files.map((file) => file.name));
  if (!taken.has("untitled")) return "untitled";
  for (let index = 2; ; index++) {
    if (!taken.has(`untitled-${index}`)) return `untitled-${index}`;
  }
}

export async function createDataDocumentEntry(
  group: FileGroup,
  collection: ContentEntry,
  draft?: Record<string, unknown>,
): Promise<string> {
  if (!collection.dataFile) throw new Error("Collection is not backed by a data document");
  const source = await invoke<string>("read_text_file", { path: group.path });
  const parsed = parseDataDocument(source, collection.dataFile.format);
  if (parsed.error) throw new Error(parsed.error);
  const requestedId = draft?.id ?? draft?.slug;
  const requested =
    typeof requestedId === "string" ||
    typeof requestedId === "number" ||
    typeof requestedId === "bigint"
      ? String(requestedId).trim()
      : "";
  if (requested && group.files.some((file) => file.name === requested)) {
    throw new Error(`An entry named ${requested} already exists`);
  }
  const id = requested || nextId(group);
  const value: Record<string, unknown> = draft ? { ...draft } : { id };
  if (!draft) {
    for (const field of collection.fields) {
      if (field.name === "body" || field.name === "id") continue;
      if (!fieldApplies(field, value)) continue;
      if (field.default !== undefined) value[field.name] = field.default;
      else if (field.options?.emptyAsNull === true) value[field.name] = null;
    }
    const primary =
      collection.fields.find((field) => field.name === "title") ??
      collection.fields.find((field) => field.name === "name");
    if (primary && value[primary.name] === undefined) value[primary.name] = "Untitled";
  }
  if (!requested) value.id = id;
  if (!appendDataEntry(parsed, value)) throw new Error("Unsupported data document shape");
  await invoke("write_text_file", { path: group.path, content: serializeDataDocument(parsed) });
  return id;
}

export async function deleteDataDocumentEntry(file: FileEntry): Promise<void> {
  if (!file.dataEntry) throw new Error("File is not a data-document entry");
  if (file.dataEntry.path.length === 0) {
    throw new Error(`${file.dataEntry.id} is a single file, so it has no entry to delete.`);
  }
  const source = await invoke<string>("read_text_file", { path: file.path });
  const parsed = parseDataDocument(source, file.dataEntry.format);
  if (parsed.error) throw new Error(parsed.error);
  const locator = {
    id: file.dataEntry.id,
    path: file.dataEntry.path,
  };
  removeDataEntry(parsed, locator);
  await invoke("write_text_file", { path: file.path, content: serializeDataDocument(parsed) });
}
