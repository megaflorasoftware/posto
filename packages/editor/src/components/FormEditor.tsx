import type { RunChange } from "../fileChanges";
import type { ReactNode } from "react";
import { Alert } from "@mantine/core";

import type { Collection, SiteConfig } from "@posto/core/site/config";
import type { FileGroup } from "@posto/ipc";
import { FrontmatterForm } from "../forms";
import { useFileForm } from "../hooks/useFileForm";
import type { LoadedProject } from "../project";
import { BodyEditor } from "./BodyEditor";
import { FieldList, type FieldContext } from "./FieldEditor";

/**
 * The Form tab: a file's frontmatter fields with its body below. One form owns
 * both, so edits round-trip through the same parsed document. Emits the full
 * serialized file on every edit.
 */
export function FormEditor(props: {
  content: string;
  /** Absolute path of the open file; decides rich vs plain body editing. */
  path: string;
  /** null for markdown files without a schema — fields are inferred from the
   * frontmatter's shape instead, with no validation. */
  entry: Collection | null;
  config: SiteConfig;
  root: string;
  groups: FileGroup[];
  project: LoadedProject;
  componentSchemaVersion?: number;
  fieldsHeader?: ReactNode;
  onMediaChange?: RunChange;
  onMediaChanged?: (options?: { silent?: boolean }) => void;
  /** `valid` is false while the form shows values that aren't in `content`. */
  onChange: (content: string, valid: boolean) => void;
  onNeedsRaw?: (needs: boolean) => void;
  onPostoSaved?: () => void;
  onReferenceCreated?: FieldContext["onReferenceCreated"];
}) {
  const { form, values, edit, context } = useFileForm({
    root: props.root,
    path: props.path,
    content: props.content,
    entry: props.entry,
    create: (content, fields, currentEntry) => new FrontmatterForm(content, fields, currentEntry),
    onChange: props.onChange,
    onNeedsRaw: props.onNeedsRaw,
  });
  const ctx: FieldContext = {
    ...context,
    config: props.config,
    root: props.root,
    entry: props.entry,
    documentPath: props.path,
    groups: props.groups,
    project: props.project,
    onPostoSaved: props.onPostoSaved,
    onReferenceCreated: props.onReferenceCreated,
  };

  if (!form) return null;
  if (form.parseError) {
    return (
      <div className="form-unavailable">
        <Alert color="yellow">
          Form editing is unavailable: the frontmatter can&apos;t be read. Fix it in the raw file
          view.
        </Alert>
      </div>
    );
  }

  const body = form.body();
  const onBodyEdit = (text: string) => edit((form) => form.setBody(text));
  const bodyEditor = /\.(md|mdx|markdown)$/i.test(props.path) ? (
    <BodyEditor
      value={body}
      path={props.path}
      mdx={/\.mdx$/i.test(props.path)}
      root={props.root}
      configuredMedia={null}
      entry={props.entry}
      templateValues={values}
      config={props.config}
      groups={props.groups}
      project={props.project}
      componentSchemaVersion={props.componentSchemaVersion}
      onMediaChange={props.onMediaChange}
      onMediaChanged={props.onMediaChanged}
      onChange={onBodyEdit}
    />
  ) : (
    <>
      <label className="field-label" htmlFor="form-editor-body">
        Body
      </label>
      <textarea
        id="form-editor-body"
        className="editor"
        spellCheck={false}
        placeholder="Start writing..."
        value={body}
        onChange={(e) => onBodyEdit(e.currentTarget.value)}
      />
    </>
  );

  return (
    <div className="form-editor form-editor-combined">
      <FieldList form={form} ctx={ctx} header={props.fieldsHeader} />
      <section className="form-body-section" aria-label="Body">
        {bodyEditor}
      </section>
    </div>
  );
}
