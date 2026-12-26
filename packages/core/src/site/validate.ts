import { fieldApplies, scalarTypes, UNSUPPORTED, type Field, type Scalar } from "./config";

// Validates plain frontmatter values (doc.toJS() output) against the schema.
// Keys are dotted paths ("author.email", "images.1.alt") so the form can show
// errors next to the offending control.
//
// The rules are Rust's (posto_core::schema::validate). They're here as well
// because an edit has to know at once whether the file can take a value, and
// Rust answers later. crates/posto-engine/tests/golden/field_rules.json holds
// both to the same answers.

export type Errors = Map<string, string>;

type Values = Record<string, unknown>;

const isNothing = (value: unknown) => value === undefined || value === null;

const isBlank = (value: unknown) => typeof value === "string" && value.trim() === "";

/** An object of values. TOML's dates are JavaScript objects too. */
const isRecord = (value: unknown): value is Values =>
  typeof value === "object" && value !== null && !Array.isArray(value) && !(value instanceof Date);

const isNumber = (value: unknown) => typeof value === "number" || typeof value === "bigint";

/** Whether a field has nothing a build could read. */
function isMissing(field: Field, value: unknown): boolean {
  // Only a path or an ID says something here.
  return isNothing(value) || (["image", "reference"].includes(field.type) && isBlank(value));
}

export function fieldLabel(field: Field): string {
  return typeof field.label === "string" ? field.label : field.name;
}

const KINDS: Record<Scalar, string> = {
  string: "text",
  number: "a number",
  boolean: "true or false",
};

/** What's wrong with a value of another kind than the field's. Text that holds a
 * number isn't listed, unless the field says what it takes. */
function wrongKind(field: Field, value: unknown): string | null {
  const nested = Array.isArray(value) || isRecord(value);
  const types = scalarTypes(field);
  if (types) {
    const kind = isNumber(value) ? "number" : typeof value;
    if (types.some((type) => type === kind)) return null;
    return `Must be ${types.map((type) => KINDS[type]).join(" or ")}`;
  }
  switch (field.type) {
    case "number":
      return isNumber(value) ? null : "Must be a number";
    case "boolean":
      return typeof value === "boolean" ? null : "Must be true or false";
    case "date":
      return nested || typeof value === "boolean" || isBlank(value) ? "Must be a date" : null;
    case "string":
    case "text":
      return nested ? "Must be text" : null;
    case "object":
      return isRecord(value) ? null : "Must be a group of fields";
    default:
      return null;
  }
}

/** Whether a select offers this value, as this kind: `"1"` isn't `1`. */
function isChoice(options: unknown[], value: unknown): boolean {
  return options.some((option) => {
    const chosen = isRecord(option) ? (option.value ?? option.name ?? null) : option;
    return (
      chosen === value || (isNumber(chosen) && isNumber(value) && Number(chosen) === Number(value))
    );
  });
}

/** Whether a value of a field for blocks is of a kind that the field doesn't
 * list, or no block at all: Rust's `is_unlisted_block`. It's shown as it is and
 * never written. */
export function isUnlistedBlock(field: Field, value: unknown): boolean {
  const key = field.options?.blockKey;
  if (typeof key !== "string" || isNothing(value)) return false;
  if (!isRecord(value)) return true;
  const known = field.fields?.find(({ name }) => name === key)?.options?.values;
  return !isNothing(value[key]) && !isChoice(Array.isArray(known) ? known : [], value[key]);
}

/** The same for all that a field has, which is a list for one that repeats:
 * Rust's `has_no_blocks`. */
export function hasNoBlocks(field: Field, value: unknown): boolean {
  if (!field.list) return isUnlistedBlock(field, value);
  return field.options?.blockKey !== undefined && !isNothing(value) && !Array.isArray(value);
}

const plural = (count: number) => (count === 1 ? "" : "s");

/** What's wrong with a value that isn't a list or an object, by itself. */
export function valueError(field: Field, value: unknown): string | null {
  const kind = wrongKind(field, value);
  if (kind !== null) return kind;
  const options = field.options ?? {};
  if (typeof value === "string" && field.pattern) {
    const { regex, message } =
      typeof field.pattern === "string" ? { regex: field.pattern, message: "" } : field.pattern;
    try {
      if (!new RegExp(regex).test(value)) return message || `Must match pattern ${regex}`;
    } catch {
      // An invalid regex in the config doesn't count against the user's content.
    }
  }
  if (field.type === "select" && Array.isArray(options.values)) {
    if (!isChoice(options.values, value)) {
      return `${fieldLabel(field)} must be one of the allowed options`;
    }
  }
  if (typeof value === "string") {
    const { minlength: min, maxlength: max } = options;
    if (typeof min === "number" && value.length < min) {
      return `Must be at least ${min} character${plural(min)}`;
    }
    if (typeof max === "number" && value.length > max) {
      return `Must be at most ${max} character${plural(max)}`;
    }
  }
  if ((field.type === "number" || scalarTypes(field)) && isNumber(value)) {
    const number = Number(value);
    const { min, max } = options;
    const above = options.exclusiveMin === true;
    const below = options.exclusiveMax === true;
    if (typeof min === "number" && (number < min || (above && number === min))) {
      return `Must be ${above ? "more than" : "at least"} ${min}`;
    }
    if (typeof max === "number" && (number > max || (below && number === max))) {
      return `Must be ${below ? "less than" : "at most"} ${max}`;
    }
    if (options.integer === true && !Number.isInteger(number)) return "Must be a whole number";
  }
  return null;
}

const requiredError = (field: Field) => `${fieldLabel(field)} is required`;

function validateObject(field: Field, record: Values, key: string, errors: Errors): void {
  for (const child of field.fields ?? []) {
    if (fieldApplies(child, record)) {
      validateField(child, record[child.name], `${key}.${child.name}`, errors);
    }
  }
}

function validateOne(field: Field, value: unknown, key: string, errors: Errors): void {
  if (isMissing(field, value)) {
    if (!field.required) return;
    const found = errors.size;
    // What the object needs says more than that it isn't there.
    if (field.type === "object") validateObject(field, {}, key, errors);
    if (errors.size === found) errors.set(key, requiredError(field));
    return;
  }
  // As for a value without a control: only the raw file can change it.
  if (isUnlistedBlock(field, value)) return;
  if (field.type === "object" && isRecord(value)) {
    validateObject(field, value, key, errors);
    return;
  }
  const error = valueError(field, value);
  if (error !== null) {
    errors.set(key, field.required && isBlank(value) ? requiredError(field) : error);
  }
}

function validateField(field: Field, value: unknown, key: string, errors: Errors): void {
  // Nobody could fix it in the form, so it's never an error there.
  if (field.type === UNSUPPORTED) return;
  if (!field.list) {
    validateOne(field, value, key, errors);
    return;
  }
  if (isNothing(value)) {
    if (field.required) errors.set(key, requiredError(field));
    return;
  }
  const items: unknown[] = Array.isArray(value) ? value : [value];
  if (typeof field.list === "object") {
    const { min, max } = field.list;
    if (typeof min === "number" && items.length < min) {
      errors.set(key, `Needs at least ${min} item${plural(min)}`);
    } else if (typeof max === "number" && items.length > max) {
      errors.set(key, `Allows at most ${max} item${plural(max)}`);
    }
  }
  items.forEach((item, i) => {
    // Whether an item may be `null` isn't part of the schema.
    if (!isNothing(item)) validateOne(field, item, `${key}.${i}`, errors);
  });
}

/** Validates all frontmatter fields against `values` (plain doc.toJS()). */
export function validateForm(fields: Field[], values: Values): Errors {
  const errors: Errors = new Map();
  for (const field of fields) {
    if (field.name === "body" || !fieldApplies(field, values)) continue;
    validateField(field, values[field.name], field.name, errors);
  }
  return errors;
}
