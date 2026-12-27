// Rust's answers, which it recorded: see crates/posto-engine/tests/field_rules.rs.
import { readFileSync } from "node:fs";
import { expect, test } from "vitest";
import type { Field } from "@posto/core/site/config";
import { validateForm } from "@posto/core/site/validate";
import { emptyValue, newItemValue } from "../src/formModel";

const path = "../../../crates/posto-engine/tests/golden/field_rules.json";
const recorded = JSON.parse(readFileSync(new URL(path, import.meta.url), "utf8")) as {
  validate: Array<{ field: Field; value?: unknown; errors: Record<string, string> }>;
  values: Array<{ field: Field; empty?: unknown; item?: unknown }>;
};

test("a value is wrong where Rust says it is, for the same reason", () => {
  for (const { field, errors, ...given } of recorded.validate) {
    const values = "value" in given ? { f: given.value } : {};
    const found = Object.fromEntries(validateForm([field], values));
    expect(found, JSON.stringify([field, given])).toEqual(errors);
  }
});

test("a cleared field and a new item have the values that Rust gives them", () => {
  for (const { field, empty, item } of recorded.values) {
    expect(emptyValue(field), JSON.stringify(field)).toStrictEqual(empty);
    expect(newItemValue(field), JSON.stringify(field)).toStrictEqual(item);
  }
});
