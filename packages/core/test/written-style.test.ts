import { describe, expect, test } from "vitest";
import { parseFile, serializeFile, setValue } from "../src/pagescms/frontmatter";
import {
  parseDataDocument,
  serializeDataDocument,
  setDataValue,
} from "../src/project/dataDocument";

/** The lines of a block that change when its title does. */
function changed(block: string): string[] {
  const content = `---\n${block}---\nBody\n`;
  const parsed = parseFile(content);
  setValue(parsed.doc, ["title"], "New");
  const lines = serializeFile(parsed).split("\n");
  const before = content.split("\n");
  expect(lines).toHaveLength(before.length);
  return lines.filter((line, index) => line !== before[index]);
}

describe("an edit leaves other lines as they were", () => {
  test.each([
    "title: Hi # why\ntags: [a, b]\nseo: {noindex: true}\n",
    "title: Hi # why\ntags: [ a, b ]\nseo: { noindex: true }\n",
    "tags:\n- a\n- b\ntitle: Hi # why\n",
    "tags:\n  - a\n  - b\ntitle: Hi # why\n",
    "seo:\n    title: A\n    tags:\n        - a\ntitle: Hi # why\n",
    "seo:\n  links:\n  - url: a\n    text: b\ntitle: Hi # why\nempty: []\nnone:\n",
    "# About\ntitle: Hi # why\n\n# More\nquoted: 'a'\ndate: 2024-01-05\n",
  ])("%j", (block) => {
    expect(changed(block)).toEqual(['title: "New" # why']);
  });
});

describe("data files keep their layout", () => {
  const edited = (source: string, format: "json" | "yaml") => {
    const parsed = parseDataDocument(source, format);
    setDataValue(parsed, [0, "name"], "B");
    return serializeDataDocument(parsed);
  };

  test.each([
    ['[{"id":"a","name":"A"}]', '[{"id":"a","name":"B"}]'],
    ['[{"id":"a","name":"A"}]\n', '[{"id":"a","name":"B"}]\n'],
    ['[\n\t{\n\t\t"name": "A"\n\t}\n]\n', '[\n\t{\n\t\t"name": "B"\n\t}\n]\n'],
    ['[\r\n  {\r\n    "name": "A"\r\n  }\r\n]', '[\r\n  {\r\n    "name": "B"\r\n  }\r\n]'],
  ])("%j", (source, expected) => {
    expect(edited(source, "json")).toBe(expected);
  });

  test("YAML too", () => {
    expect(edited("- name: A\n  tags: [a, b]\n", "yaml")).toBe('- name: "B"\n  tags: [a, b]\n');
  });
});
