import { describe, expect, it } from "vitest";
import { answer } from "../src/formatter";

const format = async (path: string, text: string, options = {}) =>
  answer({ id: 1, path, text, options });

describe("the formatter for what's saved", () => {
  it("formats pages, with the code in them", async () => {
    const page =
      "---\ntitle:   'A'\n---\n* a\n\n```ts\nlet a : string='b'\n```\n\n```css\na{b:c}\n```\n\n" +
      "```html\n<p  >a</p>\n```\n\n```yaml\na:   1\n```\n";
    expect((await format("/site/a.md", page)).text).toBe(
      '---\ntitle: "A"\n---\n\n- a\n\n```ts\nlet a: string = "b";\n```\n\n```css\na {\n  b: c;\n}\n```\n\n' +
        "```html\n<p>a</p>\n```\n\n```yaml\na: 1\n```\n",
    );
  });

  it("knows other files by their names", async () => {
    expect((await format("/site/a.mdx", "<A   b />\n")).text).toBe("<A b />\n");
    expect((await format("/site/a.json", '{"a":1}')).text).toBe('{ "a": 1 }\n');
    expect((await format("/site/a.yml", "a:   1\n")).text).toBe("a: 1\n");
  });

  it("goes by the site's options", async () => {
    const options = { proseWrap: "always", printWidth: 10 };
    expect((await format("/site/a.md", "one two three\n", options)).text).toBe("one two\nthree\n");
  });

  it("says why it can't", async () => {
    const failed = await format("/site/a.json", '{"a":');
    expect(failed.text).toBeNull();
    expect(failed.error).toMatch(/^\S.*\(1:6\)$/);
  });
});
