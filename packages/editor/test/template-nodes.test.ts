// @vitest-environment jsdom

import { Editor } from "@tiptap/core";
import StarterKit from "@tiptap/starter-kit";
import { describe, expect, test } from "vitest";

import type { TemplateTags } from "@posto/core/project/project";
import { htmlNodes } from "../src/components/HtmlNodes";
import { ownMarkdown } from "../src/ownMarkdown";
import { templateNodes } from "../src/components/TemplateNodes";

const ANY: TemplateTags = {
  openings: ["{{<", "{{%", "{{{", "{{", "{%", "{#"],
  verbatim: ["raw"],
};

function markdownEditor(content: string, tags = ANY): Editor {
  return new Editor({
    extensions: [StarterKit, ownMarkdown(), ...htmlNodes, ...templateNodes(tags)],
    content,
    contentType: "markdown",
  });
}

function sources(editor: Editor): string[] {
  const found: string[] = [];
  editor.state.doc.descendants((node) => {
    if (node.type.name.startsWith("template")) found.push(String(node.attrs.source));
  });
  return found;
}

describe("template tags", () => {
  test.each([
    ['{{< figure src="a_b.jpg" alt="x *y* >}} z" >}}'],
    ["{{< code >}}\na --> b_c\n\n  indented <b>\n{{< /code >}}"],
    ["{{< a >}}{{< a >}}_b_{{< /a >}}{{< /a >}}"],
    ["{% raw %}\n{{ a_b }} *c*\n\n<d>\n{% endraw %}"],
    ["{{% note a_b_c=1 %}}"],
    ["{# a_b <c> #}"],
  ])("keeps %s as it is", (source) => {
    for (const text of [source, `Before\n\n${source}\n\nafter`]) {
      const editor = markdownEditor(text);
      expect(sources(editor)).toEqual([source]);
      expect(editor.getMarkdown()).toBe(text);
      editor.destroy();
    }
  });

  test.each([
    ['See {{< ref "p_q_r.md" >}} and {{ x_y_z }}.', 2],
    ["a\n{{ b_c_d }}\ne", 1],
    ["{{% note %}}\n\n*a*\n\n{{% /note %}}", 2],
    ["{% if a < b %}c{% endif %}", 2],
    ["- a {{< b_c_d >}}\n- e", 1],
  ])("keeps the tags in %s", (text, count) => {
    const editor = markdownEditor(text);
    expect(sources(editor)).toHaveLength(count);
    expect(editor.getMarkdown()).toBe(text);
    editor.destroy();
  });

  test("leaves what isn't a tag on this site as text", () => {
    const hugo = { openings: ["{{<", "{{%"], verbatim: [] };
    const editor = markdownEditor("{{ x }} {% y %} {{< z >}}", hugo);
    expect(sources(editor)).toEqual(["{{< z >}}"]);
    editor.destroy();
    const astro = markdownEditor("{{ x }}", { openings: [], verbatim: [] });
    expect(sources(astro)).toEqual([]);
    astro.destroy();
  });

  test("keeps syntax that nobody knows as it is", () => {
    // What Rust sends for a library with MDC: `UnknownSyntax`.
    const mdc: TemplateTags = {
      openings: [],
      verbatim: [],
      unknown: {
        blocks: [
          String.raw` {0,3}(:{2,})[a-zA-Z][\w-]*(?:\[[^\]\n]*\])?(?:\{(?:"[^"\n]*"|'[^'\n]*'|[^}"'\n])*\})?[ \t]*$`,
        ],
        inline: [
          String.raw`:[a-zA-Z][\w-]*(?:\[[^\]\n]*\](?:\{(?:"[^"]*"|'[^']*'|[^}"'])*\})?|\{(?:"[^"]*"|'[^']*'|[^}"'])*\}(?:\[[^\]\n]*\])?)`,
          String.raw`\[[^\[\]\n]*\]\{(?:"[^"]*"|'[^']*'|[^}"'])*\}`,
          String.raw`\{\s*(?:[.#][\w-]|:?[a-zA-Z@][\w:.-]*=)(?:"[^"]*"|'[^']*'|[^}"'])*\}`,
        ],
      },
    };
    const card = "::card{to='a_b_c'}\n---\nicon: a_b\n---\n\n#title\n__a__\n\n```\n::\n```\n::";
    const inline = ':icon{name="a_b_c"}';
    const nested = "::a\n::b\nText\n::\n  ::c\n  ::\n::";
    for (const [text, found] of [
      [card, [card]],
      [`${nested}\n\nafter`, [nested]],
      ["A [span]{.a_b} and **bold**{#x}.", ["[span]{.a_b}", "{#x}"]],
      [`Before\n\n${card}\n\nafter`, [card]],
      [`An ${inline} at 12:30, note: this.`, [inline]],
      ["::card\n\nSome *text*", ["::card\n\nSome *text*"]],
    ] as const) {
      const editor = markdownEditor(text, mdc);
      expect(sources(editor)).toEqual(found);
      expect(editor.getMarkdown()).toBe(text);
      editor.destroy();
    }
  });

  test("leaves other braces as text", () => {
    const editor = markdownEditor("a {b} {{ c");
    expect(sources(editor)).toEqual([]);
    expect(editor.getMarkdown()).toBe("a {b} {{ c");
    editor.destroy();
  });

  test("one that's typed isn't escaped", () => {
    const editor = markdownEditor("");
    editor.commands.insertContent({ type: "text", text: "a {{< b_c >}" });
    const { from } = editor.state.selection;
    const handled = editor.view.someProp("handleTextInput", (handler) =>
      handler(editor.view, from, from, "}"),
    );
    expect(handled).toBe(true);
    expect(editor.getMarkdown()).toBe("a {{< b_c >}}");
    editor.destroy();
  });
});
