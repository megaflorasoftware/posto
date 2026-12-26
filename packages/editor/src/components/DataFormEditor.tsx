import type { ReactNode } from "react";
import { Alert } from "@mantine/core";
import type { Collection, SiteConfig } from "@posto/core/site/config";
import type { DataDocumentFormat } from "@posto/core/project/dataDocument";
import type { KnownEntry } from "@posto/core/project/project";
import type { FileGroup } from "@posto/ipc";
import { DataEntryForm } from "../forms";
import { useFileForm } from "../hooks/useFileForm";
import type { LoadedProject } from "../project";
import { FieldList, type FieldContext } from "./FieldEditor";

/** The form of one entry in a data document, or of a data file that is one. */
export function DataFormEditor(props: {
  content: string;
  /** Absolute path of the data file. */
  path: string;
  entry: Collection;
  /** Null when the entry is all of the file. */
  dataEntry: KnownEntry | null;
  format: DataDocumentFormat;
  /** Why the entry can't be found any more. */
  missing: string | null;
  config: SiteConfig;
  root: string;
  groups: FileGroup[];
  project: LoadedProject;
  fieldsHeader?: ReactNode;
  onChange: (content: string, valid: boolean) => void;
  onNeedsRaw?: (needs: boolean) => void;
  onPostoSaved?: () => void;
  onReferenceCreated?: FieldContext["onReferenceCreated"];
}) {
  const { form, context } = useFileForm({
    root: props.root,
    path: props.path,
    dataEntry: props.dataEntry,
    missing: props.missing,
    content: props.content,
    entry: props.entry,
    create: (content, fields, currentEntry) =>
      new DataEntryForm(content, fields, props.format, currentEntry),
    onChange: props.onChange,
    onNeedsRaw: props.onNeedsRaw,
  });
  const ctx: FieldContext = {
    ...context,
    config: props.config,
    root: props.root,
    entry: props.entry,
    groups: props.groups,
    project: props.project,
    onPostoSaved: props.onPostoSaved,
    onReferenceCreated: props.onReferenceCreated,
  };

  if (!form) return null;
  if (form.parseError) {
    return <Alert color="yellow">Form editing is unavailable: {form.parseError}</Alert>;
  }
  return (
    <div className="form-editor">
      <FieldList form={form} ctx={ctx} header={props.fieldsHeader} />
    </div>
  );
}
