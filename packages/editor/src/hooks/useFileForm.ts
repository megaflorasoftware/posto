import { useEffect, useReducer, useRef } from "react";
import type { Collection, Field } from "@posto/core/site/config";
import type { FormFields } from "@posto/core/project/project";
import type { FormEmit, FormStore } from "../forms";
import type { FieldContext } from "../components/FieldEditor";
import { formFields } from "../project";

type EditableForm = FormStore & {
  readonly needsRaw: boolean;
  setFields(next: Field[]): void;
  lose?(message: string, content: string): void;
};

/** Keeps a form for the open file while its content changes: the form's own
 * edits come back through `content` and are ignored, and anything else builds
 * it again. Rust says which fields it has, so it's null until that answers. */
export function useFileForm<Form extends EditableForm>(input: {
  root: string;
  path: string;
  /** Where an entry of a data file is, as `content` has it. */
  dataEntry?: Parameters<typeof formFields>[0]["dataEntry"];
  /** Why that can't be found. The form stays, but nothing in it changes. */
  missing?: string | null;
  content: string;
  entry: Collection | null;
  create: (content: string, fields: FormFields, currentEntry: () => Collection | null) => Form;
  onChange: (content: string, valid: boolean) => void;
  /** Told whether the form only shows some value. */
  onNeedsRaw?: (needs: boolean) => void;
}) {
  const [, redraw] = useReducer((count: number) => count + 1, 0);
  // What an answer that arrives later needs.
  const latest = useRef(input);
  latest.current = input;
  const { content } = input;
  const { fields, inherited } = (input.entry ?? {}) as Collection & { inherited?: unknown };
  const schema = JSON.stringify([fields, inherited]);
  const kept = useRef<{ form: Form; schema: string; given: string; emitted: string } | null>(null);
  const isShown = (text: string) =>
    kept.current !== null && (text === kept.current.given || text === kept.current.emitted);
  if (kept.current && input.missing) {
    kept.current.form.lose?.(input.missing, content);
    kept.current.given = kept.current.emitted = content;
  }
  if (kept.current && isShown(content)) kept.current.given = content;

  useEffect(() => {
    if (kept.current?.schema === schema && isShown(content)) return;
    let current = true;
    const { root, path, entry, dataEntry } = latest.current;
    void formFields({ root, collection: entry, path, content, dataEntry }).then((answer) => {
      if (!current) return;
      if (kept.current && isShown(content)) {
        kept.current.form.setFields(answer.fields);
        kept.current.schema = schema;
      } else {
        const form = latest.current.create(content, answer, () => latest.current.entry);
        kept.current = { form, schema, given: content, emitted: content };
      }
      redraw();
    });
    return () => {
      current = false;
    };
  }, [content, schema]);

  const form = kept.current?.form ?? null;
  const needsRaw = form?.needsRaw ?? false;
  const { onNeedsRaw } = input;
  useEffect(() => onNeedsRaw?.(needsRaw), [onNeedsRaw, needsRaw]);

  function emit({ content: next, valid }: FormEmit) {
    if (kept.current) kept.current.emitted = next;
    redraw();
    input.onChange(next, valid);
  }

  /** The file changed under the form, which is about to be another one. Its
   * edits would bring the old text back. */
  function edit(change: (form: Form) => FormEmit) {
    if (form && isShown(latest.current.content)) emit(change(form));
  }

  const values = form?.values() ?? {};
  const errors = form?.errors() ?? new Map<string, string>();
  const context: Pick<
    FieldContext,
    "errors" | "templateValues" | "value" | "edit" | "listAppend" | "listRemove" | "listMove"
  > = {
    errors: () => errors,
    templateValues: () => values,
    value: (path) => {
      let value: unknown = values;
      for (const key of path) {
        if (value === null || typeof value !== "object") return undefined;
        value = (value as Record<string | number, unknown>)[key];
      }
      return value;
    },
    edit: (path, value) => edit((form) => form.edit(path, value)),
    listAppend: (path, value) => edit((form) => form.listAppend(path, value)),
    listRemove: (path, index) => edit((form) => form.listRemove(path, index)),
    listMove: (path, from, to) => edit((form) => form.listMove(path, from, to)),
  };
  return { form, values, edit, context };
}
