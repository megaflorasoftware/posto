// Checks the UTF-16 to UTF-8 position conversion used by the rich-text
// golden generator. Run with the generator (see richtext-editor.test.ts).

import { expect, test } from "vitest";
import { Schema } from "@tiptap/pm/model";

import { byteToPm, pmToByte, utf8Length } from "./richtext-positions";

const schema = new Schema({
  nodes: {
    doc: { content: "block+" },
    paragraph: { group: "block", content: "inline*" },
    list: { group: "block", content: "paragraph+" },
    image: { group: "inline", inline: true, atom: true },
    text: { group: "inline" },
  },
  marks: { bold: {} },
});

function para(...children: Parameters<typeof schema.node>[2][]) {
  return schema.node("paragraph", null, children.flat() as never);
}

test("utf8Length counts code points by their encoded size", () => {
  expect(utf8Length("abc")).toBe(3);
  expect(utf8Length("é")).toBe(2);
  expect(utf8Length("中")).toBe(3);
  expect(utf8Length("👍")).toBe(4);
  expect(utf8Length("👍🏽")).toBe(8);
  expect(utf8Length("👨‍👩‍👧")).toBe(18);
});

test("converts positions inside and after multibyte text", () => {
  const bold = schema.marks.bold.create();
  const doc = schema.node("doc", null, [
    para(schema.text("é👍"), schema.text("中", [bold]), schema.nodes.image.create()),
    schema.node("list", null, [para(schema.text("ü"))]),
  ]);
  // <p>é👍中<img></p><list><p>ü</p></list>
  // PM:   0 1 é 2 👍 4 中 5 img 6 /p 7 list 8 p 9 ü 10 /p 11 /list 12
  // byte: 0 1 é 3 👍 7 中 10 img 11 /p 12 list 13 p 14 ü 16 /p 17 /list 18
  const expected = [0, 1, 3, null, 7, 10, 11, 12, 13, 14, 16, 17, 18];
  expected.forEach((byte, pos) => {
    if (byte === null) {
      expect(() => pmToByte(doc, pos)).toThrow(/surrogate/);
    } else {
      expect(pmToByte(doc, pos)).toBe(byte);
      expect(byteToPm(doc, byte)).toBe(pos);
    }
  });
  expect(() => byteToPm(doc, 2)).toThrow();
  expect(() => byteToPm(doc, 5)).toThrow();
  expect(() => pmToByte(doc, 13)).toThrow();
});
