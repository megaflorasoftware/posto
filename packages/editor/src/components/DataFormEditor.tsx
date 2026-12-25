import type { ReactNode } from "react";
import { Alert } from "@mantine/core";
import type { ContentEntry, PagesConfig } from "@posto/core/pagescms/config";
import type { FileEntry, FileGroup } from "@posto/ipc";
import { DataEntryForm } from "../forms";
import { useFileForm } from "../hooks/useFileForm";
import type { LoadedProject } from "../project";
import { FieldList, type FieldContext } from "./FieldEditor";

/** The form of one entry in a data document. */
export function DataFormEditor(props: {
  content: string;
  /** Absolute path of the data file. */
  path: string;
  entry: ContentEntry;
  dataEntry: NonNullable<FileEntry["dataEntry"]>;
  config: PagesConfig;
  root: string;
  groups: FileGroup[];
  project: LoadedProject;
  fieldsHeader?: ReactNode;
  onChange: (content: string, valid: boolean) => void;
  onPostoSaved?: () => void;
  onReferenceCreated?: FieldContext["onReferenceCreated"];
}) {
  const { form, context } = useFileForm({
    root: props.root,
    path: props.path,
    dataEntry: props.dataEntry,
    content: props.content,
    entry: props.entry,
    create: (content, fields, currentEntry) =>
      new DataEntryForm(content, fields, props.dataEntry, currentEntry),
    onChange: props.onChange,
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
  if (form.missing) {
    return <Alert color="yellow">This entry no longer exists in the backing data file.</Alert>;
  }
  return (
    <div className="form-editor">
      <FieldList form={form} ctx={ctx} header={props.fieldsHeader} />
    </div>
  );
}
