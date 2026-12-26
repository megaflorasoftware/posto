/**
 * The form of an open file: its frontmatter, or one entry of a data document.
 * Both apps draw it. It keeps the parsed document between edits, so comments
 * and key order survive.
 *
 * The document only takes values it can be saved with, as on desktop
 * (posto_engine::form). One the schema rejects, and a list item that is still
 * empty, are held here and shown in their place, so they never keep the body or
 * the other fields from being saved. Opening a file changes nothing, and an edit
 * writes only what was edited.
 */
import {
  expandFieldTemplate,
  fieldApplies,
  frontmatterFields,
  namesInKey,
  plainDateField,
  scalarTypes,
  UNSUPPORTED,
  type Collection,
  type Field,
  type Scalar,
} from "@posto/core/site/config";
import {
  appendListItem,
  deleteValue,
  makeList,
  moveListItem,
  parseFile,
  removeListItem,
  serializeFile,
  setValue,
  withLineEndings,
  type ParsedFile,
  type ValuePath,
} from "@posto/core/site/frontmatter";
import {
  fieldLabel,
  misfits,
  misfitsOne,
  onlyShows,
  validateForm,
  valueError,
  withLists,
  type Errors,
} from "@posto/core/site/validate";
import {
  appendDataListItem,
  dataEntryValues,
  deleteDataValue,
  makeDataList,
  moveDataListItem,
  parseDataDocument,
  removeDataListItem,
  serializeDataDocument,
  setDataValue,
  type DataDocumentFormat,
  type ParsedDataDocument,
} from "@posto/core/project/dataDocument";
import type { FormFields } from "@posto/core/project/project";
import {
  asString,
  containerValue,
  emptyValue,
  fieldFor,
  isExpected,
  newBlock,
  newItemValue,
  plainValues,
} from "./formModel";

/** Result of an edit: the file's new text, which can always be saved, and
 * whether it has everything the form shows. */
export interface FormEmit {
  content: string;
  valid: boolean;
}

export interface FormStore {
  /** Those Rust gives for the file: see `formFields`. */
  readonly fields: Field[];
  readonly parseError: string | null;
  /** Why the fields can be seen but not edited. */
  readonly readOnly: string | null;
  values(): Record<string, unknown>;
  errors(): Errors;
  edit(path: ValuePath, value: unknown): FormEmit;
  listAppend(path: ValuePath, value: unknown): FormEmit;
  listRemove(path: ValuePath, index: number): FormEmit;
  listMove(path: ValuePath, from: number, to: number): FormEmit;
}

/** What the form shows that the document doesn't have. */
interface Held {
  path: ValuePath;
  /** Undefined when it was cleared, or is an item without a value yet. */
  value: unknown;
  /** Why it isn't in the document. Null for an item without a value. */
  error: string | null;
  /** The list has no such item. It's always the last one. */
  item: boolean;
}

const keyOf = (path: ValuePath) => path.join(".");

const startsWith = (path: ValuePath, prefix: ValuePath) =>
  path.length > prefix.length && prefix.every((part, index) => path[index] === part);

function valueAt(values: unknown, path: ValuePath): unknown {
  let current = values;
  for (const key of path) {
    if (current === null || typeof current !== "object") return undefined;
    current = (current as Record<string | number, unknown>)[key];
  }
  return current;
}

/** `root` with another value at `path`, sharing what didn't change. */
function withValue(root: unknown, path: ValuePath, value: unknown): unknown {
  if (path.length === 0) return value;
  const [key, ...rest] = path;
  const copy = (
    Array.isArray(root)
      ? [...(root as unknown[])]
      : root && typeof root === "object"
        ? { ...root }
        : typeof key === "number"
          ? []
          : {}
  ) as Record<string | number, unknown>;
  const next = withValue(copy[key], rest, value);
  if (next === undefined && !Array.isArray(copy)) delete copy[key];
  else copy[key] = next;
  return copy;
}

abstract class DocumentForm implements FormStore {
  fields: Field[];
  /** False when the fields come from the values themselves. */
  private hasSchema: boolean;
  abstract readonly readOnly: string | null;
  private held: Held[] = [];
  /** The field that text is typed in, and the kind its value was before. */
  private typing: { key: string; before: string } | null = null;
  private shown: { values: Record<string, unknown>; errors: Errors } | null = null;

  /** `currentEntry` is the entry as the config has it now: templates apply from
   * the next edit on. */
  protected constructor(
    private readonly given: FormFields,
    private readonly currentEntry: () => Collection | null,
  ) {
    this.fields = given.fields;
    this.hasSchema = this.declared().length > 0;
  }

  private declared(): Field[] {
    const entry = this.currentEntry();
    return entry ? frontmatterFields(entry) : [];
  }

  /** The error of the document itself. */
  protected abstract readonly documentError: string | undefined;

  get parseError(): string | null {
    return this.documentError ?? this.given.error;
  }

  /** The schema changed. Values that aren't in the document stay. */
  setFields(next: Field[]): void {
    this.hasSchema = this.declared().length > 0;
    // A guess doesn't say that a field which is shown isn't one.
    const guessed = next.some((field) => field.options?.inferred === true);
    const shown = guessed ? this.fields : [];
    const more = shown.filter((field) => !next.some(({ name }) => name === field.name));
    this.fields = [...next, ...more];
    this.shown = null;
  }

  protected abstract docValues(): Record<string, unknown>;
  protected abstract serialize(): string;
  protected abstract write(path: ValuePath, value: unknown, dateField: boolean): void;
  protected abstract erase(path: ValuePath): void;
  /** Has the document say as a list what stands for these items. */
  protected abstract list(path: ValuePath, items: unknown[]): void;
  protected abstract append(path: ValuePath, value: unknown): void;
  protected abstract remove(path: ValuePath, index: number): void;
  protected abstract move(path: ValuePath, from: number, to: number): void;
  /** Whether the document can say `null`. */
  protected abstract readonly hasNull: boolean;

  /** The document's values as the form has them. */
  private fileValues(): Record<string, unknown> {
    return withLists(this.fields, this.docValues());
  }

  /** Whether some value can only be changed in the raw file, wherever in the form
   * it is. */
  get needsRaw(): boolean {
    return onlyShows(this.fields, this.values());
  }

  /** The document's values with what's held in place, and what's wrong. */
  private show() {
    if (this.shown) return this.shown;
    let values = this.fileValues();
    for (const { path, value, item } of this.held) {
      for (let end = 1; end < path.length; end += 1) {
        const inside = path.slice(0, end);
        if ((valueAt(values, inside) ?? null) !== null) continue;
        const container = containerValue(this.fields, values, inside);
        if (container !== undefined) values = withValue(values, inside, container) as typeof values;
      }
      values = withValue(values, path, value ?? (item ? "" : undefined)) as typeof values;
    }
    const errors = this.hasSchema ? validateForm(this.fields, values) : new Map<string, string>();
    for (const { path, error } of this.held) {
      if (error === null) errors.delete(keyOf(path));
      else errors.set(keyOf(path), error);
    }
    return (this.shown = { values, errors });
  }

  values(): Record<string, unknown> {
    return this.show().values;
  }

  errors(): Errors {
    return this.show().errors;
  }

  protected emit(): FormEmit {
    this.shown = null;
    return { content: this.serialize(), valid: this.held.every(({ error }) => error === null) };
  }

  private heldAt(path: ValuePath): Held | undefined {
    return this.held.find((held) => keyOf(held.path) === keyOf(path));
  }

  private release(path: ValuePath) {
    this.held = this.held.filter((held) => keyOf(held.path) !== keyOf(path));
  }

  private hold(held: Held) {
    this.release(held.path);
    // Items last: they're added to lists that have everything else.
    this.held = [...this.held, held].sort((a, b) => Number(a.item) - Number(b.item));
  }

  /** Makes a list of a single value that stands for one, now that an edit is
   * `inside` of it. */
  private makeLists(inside: ValuePath) {
    for (let end = 1; end <= inside.length; end += 1) {
      const path = inside.slice(0, end);
      const items = valueAt(this.fileValues(), path);
      if (Array.isArray(items) && !Array.isArray(valueAt(this.docValues(), path))) {
        this.list(path, items);
      }
    }
  }

  /** Makes the lists and objects `inside` that aren't in the file yet. */
  private openContainers(inside: ValuePath) {
    this.makeLists(inside);
    for (let end = 1; end <= inside.length; end += 1) {
      const path = inside.slice(0, end);
      const before = valueAt(this.docValues(), path);
      if ((before ?? "") !== "") continue;
      const value = this.hasSchema ? containerValue(this.fields, this.values(), path) : undefined;
      const field = fieldFor(this.fields, this.values(), path);
      // Nothing can be put in a key that says `null` or `""`.
      const isObject = field?.type === "object" && !field.list;
      if (value !== undefined) this.write(path, value, false);
      else if (before !== undefined && isObject) this.write(path, {}, false);
    }
  }

  /** The optional object that has nothing left in it once the value at `path` is
   * cleared. With required fields it would stay behind, half filled in. */
  private blankWithout(path: ValuePath): ValuePath | null {
    let found: ValuePath | null = null;
    for (let end = path.length - 1; end > 0; end -= 1) {
      const [parent, leaf] = [path.slice(0, end), path[end]];
      const field = fieldFor(this.fields, this.values(), parent);
      const object = valueAt(this.fileValues(), parent);
      const inList = typeof leaf === "number" || typeof parent[end - 1] === "number";
      if (!field || inList || isExpected(field) || field.options?.buildDefault != null) break;
      // Which kind of block it is was a choice.
      if (field.options?.blockKey !== undefined) break;
      if (!object || typeof object !== "object" || Array.isArray(object)) break;
      const start = newItemValue(field) as Record<string, unknown>;
      const same = ([key, value]: [string, unknown]) =>
        key === leaf || JSON.stringify(value) === JSON.stringify(start[key]);
      const holds = this.held.some(
        (held) => startsWith(held.path, parent) && held.path[end] !== leaf,
      );
      if (holds || !Object.entries(object).every(same)) break;
      found = parent;
    }
    return found;
  }

  /** Whether the value at `path` doesn't fit its field, or is in one that doesn't.
   * The form only shows those. */
  private inMisfit(path: ValuePath): boolean {
    const values = this.values();
    return path.some((part, index) => {
      const inside = path.slice(0, index + 1);
      const field = fieldFor(this.fields, values, inside);
      const value = valueAt(values, inside);
      if (!field) return false;
      return typeof part === "number" ? misfitsOne(field, value) : misfits(field, value);
    });
  }

  /** Gives a block that gets another kind what one of that kind starts with, for
   * as long as it has nothing else than what the kind before started with: see
   * Rust's `Form::restart_block`. After that, all of it stays. */
  private restartBlock(path: ValuePath, kind: unknown) {
    const block = path.slice(0, -1);
    const key = path[path.length - 1];
    const field = fieldFor(this.fields, this.values(), block);
    if (!field || typeof key !== "string" || field.options?.blockKey !== key) return;
    const before = valueAt(this.fileValues(), block) ?? null;
    if (before !== null && (typeof before !== "object" || Array.isArray(before))) return;
    const known = Object.entries(before ?? {});
    const started = before && key in before ? newBlock(field, valueAt(before, [key])) : {};
    const isNew =
      known.length === Object.keys(started).length &&
      known.every(([name, value]) => JSON.stringify(started[name]) === JSON.stringify(value));
    const holds = this.held.some(
      (held) => startsWith(held.path, block) && keyOf(held.path) !== keyOf(path),
    );
    if (kind === undefined || !isNew || holds) return;
    const next = newBlock(field, kind);
    this.openContainers(block.slice(0, -1));
    if (before === null) return this.write(block, next, false);
    for (const [name] of known) if (!(name in next)) this.erase([...block, name]);
    for (const [name, value] of Object.entries(next)) {
      const child = field.fields?.find((child) => child.name === name && fieldApplies(child, next));
      this.write([...block, name], value, plainDateField(child));
    }
  }

  private applyControlledTemplates() {
    const controlled = Object.entries(this.currentEntry()?.fieldSchemas ?? {}).flatMap(
      ([name, { template, editBehavior }]) =>
        name !== "filename" && template && editBehavior === "controlled"
          ? [{ path: namesInKey(name), template }]
          : [],
    );
    // Controlled fields can feed one another.
    for (let pass = 0; pass <= controlled.length; pass += 1) {
      let changed = false;
      for (const { path, template } of controlled) {
        const values = this.docValues();
        const expanded = expandFieldTemplate(template, values);
        if (expanded === null || valueAt(values, path) === expanded) continue;
        // A template in a list has no item to fill.
        const parents = path.slice(1).map((_, end) => valueAt(values, path.slice(0, end + 1)));
        const isObject = (value: unknown) => typeof value === "object" && !Array.isArray(value);
        if (!parents.every((value) => value === undefined || isObject(value))) continue;
        this.write(path, expanded, false);
        changed = true;
      }
      if (!changed) break;
    }
  }

  /** What the document says for a value the user gave, or null when it's held
   * and there is nothing to write. */
  private accept(path: ValuePath, field: Field | null, value: unknown): { value: unknown } | null {
    const inList = typeof path[path.length - 1] === "number";
    const item = this.heldAt(path)?.item ?? false;
    const inFile = valueAt(this.fileValues(), path) !== undefined;
    if (value === undefined && inList && field?.type !== "object") {
      const list = path.slice(0, -1);
      const last = (valueAt(this.fileValues(), list) as unknown[] | undefined)?.length ?? 0;
      const index = path[path.length - 1] as number;
      if (!item && index < last - 1) return { value: undefined };
      if (!item) {
        this.makeLists(list);
        this.remove(list, index);
      }
      this.hold({ path, value: undefined, error: null, item: true });
      return null;
    }
    if (value === undefined && !this.hasSchema) {
      // The field exists only while its key does.
      const text = !field || !["date", "number", "boolean"].includes(field.type);
      return { value: text ? "" : null };
    }
    if (value === undefined && field) {
      const blank = this.blankWithout(path);
      if (blank) {
        this.release(path);
        this.erase(blank);
        return null;
      }
      const parent = path.slice(0, -1);
      // What isn't there needs nothing, whatever it requires.
      const expected =
        isExpected(field) &&
        (parent.length === 0 || valueAt(this.fileValues(), parent) !== undefined);
      let empty = expected ? emptyValue(field) : undefined;
      if (empty === null && !this.hasNull) {
        empty = field.type === "string" || field.type === "text" ? "" : undefined;
      }
      if (empty !== undefined) return { value: empty };
      if (expected && inFile) {
        const error = `${fieldLabel(field)} is required`;
        this.hold({ path, value: undefined, error, item: false });
        return null;
      }
    }
    const scalar = value === null || typeof value !== "object";
    const error = field && this.hasSchema && scalar ? valueError(field, value) : null;
    if (error === null) return { value };
    this.hold({ path, value, error, item });
    return null;
  }

  /** What was typed in a field for several kinds of value: see valueOfText. */
  private typed(path: ValuePath, field: Field | null, value: unknown): unknown {
    const key = keyOf(path);
    const typing = this.typing?.key === key ? this.typing : null;
    this.typing = null;
    if (!field || !scalarTypes(field)) return value;
    // A number stays a number, also when it was `5.` on the way to `5.2`.
    const before = typing?.before ?? kindOf(valueAt(this.values(), path));
    this.typing = { key, before };
    return typeof value === "string" ? valueOfText(field, value, before) : value;
  }

  edit(path: ValuePath, given: unknown): FormEmit {
    const field = fieldFor(this.fields, this.values(), path);
    if (this.readOnly || this.parseError || field?.type === UNSUPPORTED) return this.emit();
    if (this.inMisfit(path)) return this.emit();
    const item = this.heldAt(path)?.item ?? false;
    const accepted = this.accept(path, field, this.typed(path, field, choice(field, given)));
    if (accepted) {
      this.release(path);
      this.restartBlock(path, accepted.value);
      this.openContainers(path.slice(0, -1));
      if (accepted.value === undefined) this.erase(path);
      else if (item) this.append(path.slice(0, -1), accepted.value);
      else this.write(path, accepted.value, plainDateField(field));
    }
    this.applyControlledTemplates();
    return this.emit();
  }

  private listField(path: ValuePath): Field | null | false {
    if (this.inMisfit(path)) return false;
    const field = fieldFor(this.fields, this.values(), path);
    return !this.readOnly && !this.parseError && field?.type !== UNSUPPORTED && field;
  }

  listAppend(path: ValuePath, value: unknown): FormEmit {
    if (this.listField(path) === false) return this.emit();
    const stays = value === undefined || value === "";
    // An empty item leaves a single value as it is.
    if (!stays || valueAt(this.docValues(), path) === undefined) this.openContainers(path);
    if (!stays) {
      this.held = this.held.filter(({ path: held, item }) => !(item && startsWith(held, path)));
      this.append(path, value);
      return this.emit();
    }
    // One empty item at a time, which isn't in the file until it's filled in.
    const items = valueAt(this.fileValues(), path);
    const index = Array.isArray(items) ? items.length : 0;
    this.hold({ path: [...path, index], value: undefined, error: null, item: true });
    return this.emit();
  }

  /** What's held in a list follows its items. */
  private remap(list: ValuePath, next: (index: number) => number | null) {
    this.typing = null;
    this.held = this.held.flatMap((held) => {
      if (!startsWith(held.path, list)) return [held];
      const index = next(held.path[list.length] as number);
      if (index === null) return [];
      const path = [...held.path];
      path[list.length] = index;
      return [{ ...held, path }];
    });
  }

  listRemove(path: ValuePath, index: number): FormEmit {
    if (this.listField(path) === false) return this.emit();
    if (!this.heldAt([...path, index])?.item) {
      this.openContainers(path);
      this.remove(path, index);
    }
    this.remap(path, (at) => (at === index ? null : at > index ? at - 1 : at));
    return this.emit();
  }

  listMove(path: ValuePath, from: number, to: number): FormEmit {
    const items = valueAt(this.fileValues(), path);
    const length = Array.isArray(items) ? items.length : 0;
    // The empty item stays last.
    const target = Math.min(to, length - 1);
    if (this.listField(path) === false || from >= length || target < 0) return this.emit();
    this.makeLists(path);
    this.move(path, from, target);
    this.remap(path, (at) => {
      if (at === from) return target;
      if (from < at && at <= target) return at - 1;
      return target <= at && at < from ? at + 1 : at;
    });
    return this.emit();
  }
}

const kindOf = (value: unknown) => (typeof value === "bigint" ? "number" : typeof value);

/** What something typed is, as `schema::values::value_of_text` has it: a value
 * keeps its kind for as long as the text is one of that kind. Otherwise it's the
 * first kind that the field takes it as, text before others. */
function valueOfText(field: Field, text: string, before: string): unknown {
  const types = scalarTypes(field) ?? [];
  const read = (kind: Scalar): unknown => {
    if (kind === "string") return text;
    if (kind === "boolean") return text === "true" ? true : text === "false" ? false : undefined;
    const number = Number(text);
    return Number.isFinite(number) && String(number) === text ? number : undefined;
  };
  const kept = types.find((kind) => kind !== "string" && kind === before);
  const value = kept && read(kept);
  if (value !== undefined) return value;
  const all: Scalar[] = ["string", "number", "boolean"];
  const values = all.filter((kind) => types.includes(kind)).map(read);
  const fits = values.find((read) => read !== undefined && valueError(field, read) === null);
  return fits ?? text;
}

/** A select's choice as the schema has it: the control only knows text. */
function choice(field: Field | null, value: unknown): unknown {
  if (field?.type !== "select" || typeof value !== "string") return value;
  if (!Array.isArray(field.options?.values)) return value;
  for (const option of field.options.values as unknown[]) {
    const record =
      option && typeof option === "object" ? (option as Record<string, unknown>) : null;
    const chosen = record ? (record.value ?? record.name) : option;
    if (asString(chosen) === value) return chosen;
  }
  return value;
}

export class FrontmatterForm extends DocumentForm {
  private readonly parsed: ParsedFile;
  /** The block as it was read, for as long as no field changes. */
  private block: string | null;
  private readonly bodyPrefix: string;
  /** The body as the editor last gave it, whose lines can end otherwise. */
  private shownBody: string;
  readonly hasNull = true;

  constructor(
    private readonly content: string,
    given: FormFields,
    currentEntry: () => Collection | null,
  ) {
    super(given, currentEntry);
    this.parsed = parseFile(content);
    this.block = content.slice(0, content.length - this.parsed.body.length);
    this.bodyPrefix = this.parsed.body.match(/^\r?\n/)?.[0] ?? "";
    this.shownBody = this.parsed.body.slice(this.bodyPrefix.length);
  }

  protected get documentError() {
    return this.parsed.error;
  }

  get readOnly(): string | null {
    const kept = this.parsed.kept;
    return kept
      ? `These fields are ${kept.format}, which Posto can't edit on this device yet. Edit them on a computer.`
      : null;
  }

  /** The body as the editor shows it: without the frontmatter's blank line. */
  body(): string {
    return this.shownBody;
  }

  setBody(text: string): FormEmit {
    this.shownBody = text;
    this.parsed.body = this.bodyPrefix + withLineEndings(text, this.content);
    return this.emit();
  }

  protected docValues() {
    return plainValues(this.parsed);
  }
  protected serialize() {
    return this.block === null ? serializeFile(this.parsed) : this.block + this.parsed.body;
  }
  protected write(path: ValuePath, value: unknown, dateField: boolean) {
    this.block = null;
    setValue(this.parsed.doc, path, value, { dateField });
  }
  protected erase(path: ValuePath) {
    this.block = null;
    deleteValue(this.parsed.doc, path);
  }
  protected list(path: ValuePath, items: unknown[]) {
    this.block = null;
    makeList(this.parsed.doc, path, items);
  }
  protected append(path: ValuePath, value: unknown) {
    this.block = null;
    appendListItem(this.parsed.doc, path, value);
  }
  protected remove(path: ValuePath, index: number) {
    this.block = null;
    removeListItem(this.parsed.doc, path, index);
  }
  protected move(path: ValuePath, from: number, to: number) {
    this.block = null;
    moveListItem(this.parsed.doc, path, from, to);
  }
}

export class DataEntryForm extends DocumentForm {
  private readonly parsed: ParsedDataDocument;
  /** The document as it was read, for as long as nothing changes. */
  private source: string | null;
  /** Null when the entry isn't in the document. */
  private readonly entryPath: ValuePath | null;
  /** Why the entry can't be edited any more. */
  private lost: string | null;
  readonly hasNull: boolean;

  /** Without a `given.dataEntry` or a reason that it's missing, the entry is all
   * of the file. */
  constructor(
    content: string,
    given: FormFields,
    format: DataDocumentFormat,
    currentEntry: () => Collection | null,
  ) {
    super(given, currentEntry);
    this.parsed = parseDataDocument(content, format);
    this.source = content;
    this.hasNull = format !== "toml";
    this.entryPath = given.dataEntry?.path ?? (given.missing ? null : []);
    this.lost = given.missing ?? null;
  }

  /** The entry isn't in the document any more, which has this content. What the
   * form shows stays, for the user to read. */
  lose(message: string, content: string): void {
    this.lost = message;
    this.source = content;
  }

  protected get documentError() {
    return this.parsed.error;
  }

  get readOnly(): string | null {
    return this.lost ?? this.parsed.readOnly ?? null;
  }

  private full(path: ValuePath): ValuePath {
    return [...(this.entryPath ?? []), ...path];
  }

  protected docValues() {
    const path = this.entryPath;
    return (path && dataEntryValues(this.parsed, { id: "", path })) ?? {};
  }
  protected serialize() {
    return this.source ?? serializeDataDocument(this.parsed);
  }
  protected write(path: ValuePath, value: unknown, dateField: boolean) {
    this.source = null;
    setDataValue(this.parsed, this.full(path), value, { dateField });
  }
  protected erase(path: ValuePath) {
    this.source = null;
    deleteDataValue(this.parsed, this.full(path));
  }
  protected list(path: ValuePath, items: unknown[]) {
    this.source = null;
    makeDataList(this.parsed, this.full(path), items);
  }
  protected append(path: ValuePath, value: unknown) {
    this.source = null;
    appendDataListItem(this.parsed, this.full(path), value);
  }
  protected remove(path: ValuePath, index: number) {
    this.source = null;
    removeDataListItem(this.parsed, this.full(path), index);
  }
  protected move(path: ValuePath, from: number, to: number) {
    this.source = null;
    moveDataListItem(this.parsed, this.full(path), from, to);
  }
}
