/**
 * Schema fields shaped for native rendering. Each field carries the widget
 * decisions FieldEditor makes inline (locks, templates, select values, the
 * "choose image" affordance) so SwiftUI can render without re-deriving them.
 */
import { stringify } from "yaml";
import {
  fieldKey,
  UNSUPPORTED,
  type Collection,
  type Field,
  type SiteConfig,
} from "@posto/core/site/config";
import { isLockedField } from "@posto/core/posto/annotations";
import {
  controlValue,
  inheritedNote,
  placeholderOf,
  selectValues,
  type SelectValue,
} from "../../../../packages/editor/src/formModel";

export interface FieldView {
  name: string;
  /** The schema's type; unknown types render as multi-line text. */
  type: string;
  label: string;
  showLabel: boolean;
  description: string | null;
  /** What the site has while the file has no text here. */
  placeholder: string | null;
  required: boolean;
  hidden: boolean;
  /** Only shown while the field beside it has one of these values: it belongs
   * to one branch of a union. */
  when: { field: string; values: unknown[] } | null;
  list: boolean;
  listMin: number | null;
  listMax: number | null;
  /** Its key among the schema's fields (`fieldKey`), e.g. `images.alt`. */
  schemaPath: string;
  fields: FieldView[];
  locked: boolean;
  /** Field templates from `.posto` (developer settings). */
  template: { template: string | null; controlled: boolean; rows: number | null } | null;
  /** A select's options, when there are at most INLINE_SELECT_OPTIONS of
   * them; longer lists are fetched with `form.selectOptions`. */
  selectValues: SelectValue[];
  /** How many options the select has in all. */
  selectCount: number;
  numberMin: number | null;
  numberMax: number | null;
  /** Date fields that store a time of day. */
  dateTime: boolean;
  /** Text fields named like an image get a picker beside the input. */
  chooseImage: boolean;
  /** Reference target collection. */
  referenceCollection: string | null;
  /** Set when the reference points at an image library (framework ids). */
  imageLibrary: string | null;
}

/** Selects with more options than this (an icon-name enum can have
 * thousands) leave them out of the field view, which travels with every
 * form edit; the control fetches them once (`form.selectOptions`). */
export const INLINE_SELECT_OPTIONS = 50;

function numberOption(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

/** Values as the fields show them: one the form can't edit as its YAML text, and
 * a control without one as the site has it. Edits never write these. */
export function shownValues(fields: Field[], values: unknown): unknown {
  if (Array.isArray(values)) return values.map((item) => shownValues(fields, item));
  if (!values || typeof values !== "object") return values;
  const shown: Record<string, unknown> = { ...values };
  for (const field of fields) {
    const value = shown[field.name];
    if (field.type === UNSUPPORTED) {
      if (value !== undefined && value !== null) shown[field.name] = stringify(value).trimEnd();
    } else if (field.fields) {
      if (value !== undefined) shown[field.name] = shownValues(field.fields, value);
    } else if (value === undefined) {
      const given = controlValue(field, value);
      if (given !== undefined) shown[field.name] = given;
    }
  }
  return shown;
}

/** What a file inherits for its fields, by dotted path. */
export function inheritedNotes(
  fields: Field[],
  values: unknown,
  base: string[] = [],
  out: Record<string, string> = {},
): Record<string, string> {
  const record = (values && typeof values === "object" ? values : {}) as Record<string, unknown>;
  for (const field of fields) {
    const path = [...base, field.name];
    const note = inheritedNote(field, record[field.name]);
    if (note) out[path.join(".")] = note;
    if (field.fields && !field.list) inheritedNotes(field.fields, record[field.name], path, out);
  }
  return out;
}

/** As many as selectValues returns, without building them. */
function selectCount(field: Field): number {
  return field.type === "select" && Array.isArray(field.options?.values)
    ? field.options.values.length
    : 0;
}

export function fieldViews(
  fields: Field[],
  entry: Collection | null,
  config: SiteConfig,
  hasEntryIds: boolean,
  base: string[] = [],
): FieldView[] {
  return fields
    .filter((field) => field.name !== "body" || base.length > 0)
    .map((field) => {
      const path = [...base, field.name];
      const schemaPath = fieldKey(path);
      const schema = entry?.fieldSchemas?.[schemaPath];
      const limits = typeof field.list === "object" ? field.list : null;
      const referenceCollection =
        field.type === "reference" && typeof field.options?.collection === "string"
          ? field.options.collection
          : null;
      const options = selectCount(field);
      const unsupported = field.type === UNSUPPORTED;
      const library =
        referenceCollection && field.options?.idScheme === "framework" && hasEntryIds
          ? (config.mediaLibraries?.find(
              (candidate) => candidate.collection === referenceCollection,
            )?.collection ?? null)
          : null;
      return {
        name: field.name,
        type: unsupported ? "text" : field.type,
        label: typeof field.label === "string" ? field.label : field.name,
        showLabel: field.label !== false,
        description: field.description ?? null,
        placeholder: placeholderOf(field, undefined) ?? null,
        required: field.required === true,
        hidden: field.hidden === true,
        when: (field.options?.when as FieldView["when"] | undefined) ?? null,
        list: Boolean(field.list) && !unsupported,
        listMin: numberOption(limits?.min),
        listMax: numberOption(limits?.max),
        schemaPath,
        fields: field.fields ? fieldViews(field.fields, entry, config, hasEntryIds, path) : [],
        locked: unsupported || isLockedField(field),
        template: schema
          ? {
              template: schema.template ?? null,
              controlled: schema.editBehavior === "controlled",
              rows: schema.rows ?? null,
            }
          : null,
        selectValues: options > 0 && options <= INLINE_SELECT_OPTIONS ? selectValues(field) : [],
        selectCount: options,
        numberMin: numberOption(field.options?.min),
        numberMax: numberOption(field.options?.max),
        dateTime: field.type === "date" && field.options?.time === true,
        // As desktop's imagePickable; a prop edited as source text (a raw
        // row, like a video path type) gets no picker there either.
        chooseImage:
          !field.list &&
          (field.type === "string" || field.type === "text") &&
          /^(src|image|img|imgsrc)$/i.test(field.name) &&
          !field.options?.mdxRawType &&
          !field.options?.mdxRawField,
        referenceCollection,
        imageLibrary: library,
      };
    });
}
