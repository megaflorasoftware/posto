// @vitest-environment jsdom

import { Editor } from "@tiptap/core";
import { Markdown } from "@tiptap/markdown";
import StarterKit from "@tiptap/starter-kit";
import { describe, expect, test } from "vitest";

import { htmlNodes } from "../src/components/HtmlNodes";
import { templateNodes } from "../src/components/TemplateNodes";

function markdownEditor(content: string): Editor {
  return new Editor({
    extensions: [StarterKit, Markdown, ...htmlNodes, ...templateNodes],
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
