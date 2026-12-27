/**
 * A form over a plain metadata object (image library entries, import drafts),
 * with the same edit/list API as the document forms so SwiftUI renders both
 * through one field renderer.
 */
import { UNSUPPORTED, type Field } from "@posto/core/site/config";
import type { ValuePath } from "@posto/core/site/frontmatter";
import {
  listItems,
  misfits,
  misfitsOne,
  validateForm,
  type Errors,
} from "@posto/core/site/validate";
import { editValueAtPath, valueAtPath } from "../../../../packages/editor/src/imageLibraryMetadata";
import { fieldFor } from "../../../../packages/editor/src/formModel";
import type { FormEmit, FormStore } from "../../../../packages/editor/src/forms";

export class MetadataForm implements FormStore {
  readonly parseError = null;
  readonly readOnly = null;
  private currentErrors: Errors;

  constructor(
    readonly fields: Field[],
    private metadata: Record<string, unknown>,
  ) {
    this.currentErrors = validateForm(fields, metadata);
  }

  values(): Record<string, unknown> {
    return this.metadata;
  }

  errors(): Errors {
    return this.currentErrors;
  }

  get valid(): boolean {
    return this.currentErrors.size === 0;
  }

  replace(metadata: Record<string, unknown>): void {
    this.metadata = metadata;
    this.currentErrors = validateForm(this.fields, metadata);
  }

  private emit(): FormEmit {
    this.currentErrors = validateForm(this.fields, this.metadata);
    return { content: "", valid: this.valid };
  }

  edit(path: ValuePath, value: unknown): FormEmit {
    if (this.isKept(path)) return this.emit();
    const list = path.slice(0, -1);
    // An item of a single value that stands for a list.
    if (typeof path[path.length - 1] === "number") {
      this.metadata = editValueAtPath(this.metadata, list, this.list(list));
    }
    this.metadata = editValueAtPath(this.metadata, path, value);
    return this.emit();
  }

  /** Whether the value at `path` is only shown, or in one that is. */
  private isKept(path: ValuePath): boolean {
    return path.some((part, index) => {
      const inside = path.slice(0, index + 1);
      const field = fieldFor(this.fields, this.metadata, inside);
      if (!field) return false;
      const value = valueAtPath(this.metadata, inside);
      const fits = typeof part === "number" ? !misfitsOne(field, value) : !misfits(field, value);
      return field.type === UNSUPPORTED || !fits;
    });
  }

  private list(path: ValuePath): unknown[] {
    const field = fieldFor(this.fields, this.metadata, path);
    const current = valueAtPath(this.metadata, path);
    return [...((field && listItems(field, current)) ?? [])];
  }

  listAppend(path: ValuePath, value: unknown): FormEmit {
    if (this.isKept(path)) return this.emit();
    this.metadata = editValueAtPath(this.metadata, path, [...this.list(path), value]);
    return this.emit();
  }

  listRemove(path: ValuePath, index: number): FormEmit {
    if (this.isKept(path)) return this.emit();
    const items = this.list(path);
    items.splice(index, 1);
    this.metadata = editValueAtPath(this.metadata, path, items);
    return this.emit();
  }

  listMove(path: ValuePath, from: number, to: number): FormEmit {
    const items = this.list(path);
    if (this.isKept(path) || to < 0 || to >= items.length) return this.emit();
    const [moved] = items.splice(from, 1);
    items.splice(to, 0, moved);
    this.metadata = editValueAtPath(this.metadata, path, items);
    return this.emit();
  }
}
