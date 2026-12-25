import type { Field } from "../pagescms/config";

// Fields that take their value from an entry's image. Rust reads which ones do
// from the schema's descriptions and puts it in `options.defaultFrom`.

/** Values Posto can take from an entry's image. `srcset` and `placeholder`
 * are set when Publish uploads the image to a CDN. */
export const FIELD_DEFAULTS = ["capture-date", "width", "height", "srcset", "placeholder"] as const;
export type FieldDefault = (typeof FIELD_DEFAULTS)[number];

/** A value taken from the image in another field. */
export interface FieldDefaultSource {
  /** Path to the image field, from the entry's root. */
  field: string[];
  value: FieldDefault;
  /** `value=` annotations are locked; `initial=` ones are editable defaults. */
  locked: boolean;
}

export function defaultSourceOf(field: Field): FieldDefaultSource | undefined {
  const source = field.options?.defaultFrom as FieldDefaultSource | undefined;
  return source && Array.isArray(source.field) && typeof source.value === "string"
    ? source
    : undefined;
}

/** Whether Posto controls the field's value, so editors can't change it. */
export function isLockedField(field: Field): boolean {
  return defaultSourceOf(field)?.locked === true;
}

function samePath(left: string[], right: string[]): boolean {
  return left.length === right.length && left.every((part, index) => part === right[index]);
}

export interface AnnotatedField {
  path: string[];
  field: Field;
  source: FieldDefaultSource;
}

/** Every annotated field outside lists, with the path it's stored at. */
export function annotatedFields(fields: Field[], prefix: string[] = []): AnnotatedField[] {
  return fields.flatMap((field) => {
    if (field.list) return [];
    const path = [...prefix, field.name];
    const source = defaultSourceOf(field);
    return [
      ...(source ? [{ path, field, source }] : []),
      ...annotatedFields(field.fields ?? [], path),
    ];
  });
}

/** Annotated fields that take their value from the image at `imageField`. */
export function imageFields(fields: Field[], imageField: string[]): AnnotatedField[] {
  return annotatedFields(fields).filter(({ source }) => samePath(source.field, imageField));
}

/** Paths of the fields filled with `value` from the image at `imageField`. */
export function fieldsWithDefault(
  fields: Field[],
  value: FieldDefault,
  imageField: string[],
): string[][] {
  return imageFields(fields, imageField)
    .filter(({ source }) => source.value === value)
    .map(({ path }) => path);
}
