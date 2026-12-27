/**
 * Creating a referenced entry from a reference field: a draft form over a
 * throwaway frontmatter document, seeded like a new file, that becomes a
 * real entry (a file, or a data-document item) on save. The same flow as
 * FieldEditor's ReferenceEntryDraft.
 */
import { Document } from "yaml";
import {
  entryFilenamePattern,
  newEntryValues,
  type Collection,
  type Field,
} from "@posto/core/site/config";
import { serializeFile, type ValuePath } from "@posto/core/site/frontmatter";
import { fieldFor } from "../../../../packages/editor/src/formModel";
import { FrontmatterForm } from "../../../../packages/editor/src/forms";
import { createReferencedEntry, formFields } from "../../../../packages/editor/src/project";
import { dateControls } from "./dates";
import type { FieldScope } from "./document";
import { fieldViews, inheritedNotes, shownValues } from "./fieldViews";
import type { RepoSession } from "./repo";

interface Draft {
  collection: Collection;
  /** The reference field the new entry fills. */
  path: ValuePath;
  form: FrontmatterForm;
}

let draft: Draft | null = null;

export function referenceDraftForm(): FrontmatterForm {
  if (!draft) throw new Error("No entry is being created");
  return draft.form;
}

export async function startReferenceDraft(repo: RepoSession, path: ValuePath) {
  const field = referenceField(repo, path);
  const name = typeof field?.options?.collection === "string" ? field.options.collection : null;
  const collection = repo.config.content.find(
    (entry) => entry.type === "collection" && entry.name === name,
  );
  if (!collection) throw new Error("The reference's collection is unavailable.");
  const seeded = new Document(newEntryValues(entryFilenamePattern(collection), collection));
  const content = serializeFile({ doc: seeded, body: "", hadFrontmatter: true });
  const fields = await formFields({
    root: repo.root,
    collection,
    path: provisionalPath(repo, collection),
    content,
  });
  draft = { collection, path, form: new FrontmatterForm(content, fields, () => collection) };
  return referenceDraftView(repo);
}

/** Where the entry-to-be is taken to be: the data file, or an `untitled` file in
 * the collection's folder. */
function provisionalPath(repo: RepoSession, collection: Collection): string {
  if (collection.dataFile) return `${repo.root}/${collection.dataFile.path}`;
  const folder = repo.project.newEntryFolders[collection.name] ?? collection.path;
  return `${repo.root}/${folder}/untitled.md`;
}

/** What the draft's image fields resolve against, as the desktop draft's
 * context: the referenced collection (its media and templates), the draft's
 * own values, and a provisional path. */
export function referenceDraftScope(repo: RepoSession): FieldScope {
  if (!draft) throw new Error("No entry is being created");
  const { collection, form } = draft;
  return {
    entry: collection,
    documentPath: provisionalPath(repo, collection),
    templateValues: () => form.values(),
  };
}

/** The schema field a document path lands on (list indices skipped). */
function referenceField(repo: RepoSession, path: ValuePath): Field | null {
  const document = repo.requireDocument();
  return fieldFor(document.formFields, document.formValues, path);
}

export function referenceDraftView(repo: RepoSession) {
  if (!draft) throw new Error("No entry is being created");
  const { form, collection } = draft;
  return {
    collection: { name: collection.name, label: collection.label ?? collection.name },
    fields: fieldViews(form.fields, collection, repo.config, repo.project.capabilities.entryIds),
    values: shownValues(form.fields, form.values()),
    errors: Object.fromEntries(form.errors()),
    dates: dateControls(form.fields, shownValues(form.fields, form.values())),
    inherited: inheritedNotes(form.fields, form.values()),
  };
}

/** Creates the entry and points the reference field (or a new list item)
 * at it. */
export async function finishReferenceDraft(repo: RepoSession): Promise<void> {
  if (!draft) throw new Error("No entry is being created");
  const { collection, path, form } = draft;
  if (form.errors().size > 0) throw new Error("Fix the highlighted fields first.");
  const document = repo.requireDocument();
  const target = referenceField(repo, path);
  if (!target) throw new Error("The field for this entry is gone.");
  const created = await createReferencedEntry({
    root: repo.root,
    project: repo.project,
    collection: collection.name,
    field: target,
    values: form.values(),
  });
  await repo.files.refresh(repo.root, repo.config).catch(() => {});
  if (target.list) document.listAppend(path, created.value);
  else document.edit(path, created.value);
  draft = null;
  repo.warn(created.notices);
  void repo.git.refreshLocalChanges();
  repo.changed();
}

export function cancelReferenceDraft(): void {
  draft = null;
}
