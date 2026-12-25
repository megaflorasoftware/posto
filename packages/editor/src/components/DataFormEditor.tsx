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
  entry: ContentEntry;
  dataEntry: NonNullable<FileEntry["dataEntry"]>;
  config: PagesConfig;
  root: string;
  groups: FileGroup[];
  project: LoadedProject;
  fieldsHeader?: ReactNode;
  onChange: (content: string, valid: boolean) => void;
  onPostoSaved?: () => void;
  onReferenceCreated?: (collection: ContentEntry) => Promise<void> | void;
}) {
  const { form, context } = useFileForm({
    content: props.content,
    entry: props.entry,
    create: (content, currentEntry) =>
      new DataEntryForm(content, props.entry, props.dataEntry, currentEntry),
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
