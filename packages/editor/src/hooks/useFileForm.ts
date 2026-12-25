import { useReducer, useRef } from "react";
import type { ContentEntry } from "@posto/core/pagescms/config";
import type { FormEmit, FormStore } from "../forms";
import type { FieldContext } from "../components/FieldEditor";

/** Keeps a form for the open file while its content changes: the form's own
 * edits come back through `content` and are ignored, and anything else builds
 * it again. */
export function useFileForm<Form extends FormStore>(input: {
  content: string;
  entry: ContentEntry | null;
  create: (content: string, currentEntry: () => ContentEntry | null) => Form;
  onChange: (content: string, valid: boolean) => void;
}) {
  const [, redraw] = useReducer((count: number) => count + 1, 0);
  // Read by the form when it applies templates, which can change without it.
  const entry = useRef(input.entry);
  entry.current = input.entry;
  const schema = JSON.stringify(input.entry?.fields ?? null);
  const kept = useRef<{ form: Form; schema: string; given: string; emitted: string } | null>(null);
  const { content } = input;
  if (
    !kept.current ||
    kept.current.schema !== schema ||
    (content !== kept.current.given && content !== kept.current.emitted)
  ) {
    const form = input.create(content, () => entry.current);
    kept.current = { form, schema, given: content, emitted: content };
  }
  kept.current.given = content;
  const { form } = kept.current;

  function emit({ content: next, valid }: FormEmit) {
    if (kept.current) kept.current.emitted = next;
    redraw();
    input.onChange(next, valid);
  }

  const values = form.values();
  const errors = form.errors();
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
    edit: (path, value) => emit(form.edit(path, value)),
    listAppend: (path, value) => emit(form.listAppend(path, value)),
    listRemove: (path, index) => emit(form.listRemove(path, index)),
    listMove: (path, from, to) => emit(form.listMove(path, from, to)),
  };
  return { form, values, emit, context };
}
