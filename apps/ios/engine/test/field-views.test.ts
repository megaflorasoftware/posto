import { describe, expect, test } from "vitest";
import type { Field } from "@posto/core/site/config";
import { fieldViews, shownValues, type FieldView } from "../src/fieldViews";

const when = (kind: string) => ({ when: { field: "type", values: [kind] } });
const blocks: Field = {
  name: "sections",
  type: "object",
  options: { blockKey: "type" },
  fields: [
    { name: "type", type: "select", required: true, options: { values: ["hero", "quote"] } },
    { name: "title", type: "string", options: when("hero") },
    { name: "title", type: "number", options: when("quote") },
  ],
};

type Shown = Record<string, unknown> | undefined;

/** What the Swift side shows of a view's fields, as `FieldView.isShown` has it. */
function visible(view: FieldView, block: Shown): string[] {
  const shown = view.fields.filter(
    ({ when }) =>
      !when || (block && when.field in block && when.values.includes(block[when.field])),
  );
  return shown.map(({ name, type, locked }) => `${name}:${type}${locked ? " locked" : ""}`);
}

describe("blocks", () => {
  const view = (field: Field) => fieldViews([field], null, { media: [], content: [] }, false)[0];

  test("show the fields of their kind, and another kind as it is", () => {
    const list = { ...blocks, list: true };
    const items = [
      { type: "hero", title: "A" },
      { type: "quote" },
      { title: "x" },
      { type: "video", url: "/x" },
      "text",
    ];
    const shown = shownValues([list], { sections: items }) as { sections: Shown[] };
    expect(shown.sections.map((block) => visible(view(list), block))).toEqual([
      ["type:select", "title:string"],
      ["type:select", "title:number"],
      ["type:select"],
      ["#raw:text locked"],
      ["#raw:text locked"],
    ]);
    expect(shown.sections[3]?.["#raw"]).toBe("type: video\nurl: /x");
    expect(shown.sections[4]?.["#raw"]).toBe("text");
    expect(shownValues([list], {})).toEqual({});
  });

  test("a single one that isn't there yet offers its kinds", () => {
    const shown = shownValues([blocks], {}) as { sections: Shown };
    expect(visible(view(blocks), shown.sections)).toEqual(["type:select"]);
  });
});

test("a value that doesn't fit its field is shown as its text", () => {
  const tags: Field = { name: "tags", type: "string", list: true };
  const seo: Field = { name: "seo", type: "object", fields: [tags, { name: "a", type: "string" }] };
  const links = { ...seo, name: "links", list: true };
  const values = { tags: "news", seo: { tags: { a: 1 }, a: [1] }, links: ["text", { tags: "x" }] };
  expect(shownValues([tags, seo, links], values)).toEqual({
    tags: ["news"],
    seo: { tags: { "#raw": "a: 1" }, a: { "#raw": "- 1" } },
    links: [{ "#raw": "text" }, { tags: ["x"] }],
  });
  expect(shownValues([seo, links], { seo: "text", links: "text" })).toEqual({
    seo: { "#raw": "text" },
    links: { "#raw": "text" },
  });
});
