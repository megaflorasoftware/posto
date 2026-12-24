// Input rules and autolinking, typed one character at a time, then
// Backspace right after the rule fires (TipTap's undoInputRule).

import { B, bq, code, comp, h, item, p, slot, t, ul } from "./richtext-docs";
import { after, cur, inside, key, select, type, undo, type CaseDef } from "./richtext-harness";

/** Types `trigger` into an empty paragraph, presses Backspace right after
 * the rule fires (undoInputRule), then types `rest`. */
function rule(name: string, trigger: string, rest = "", opts: { mdx?: boolean } = {}): CaseDef {
  return {
    name: `input rule ${name}`,
    mdx: opts.mdx ?? false,
    doc: [p("before"), p(), p("after")],
    sel: cur(inside("paragraph", 1)),
    steps: rest ? [type(trigger), key("Backspace"), type(rest)] : [type(trigger), key("Backspace")],
  };
}

/** Types `text` into an empty paragraph with no Backspace. */
function ruleThenText(name: string, text: string): CaseDef {
  return {
    name: `input rule ${name} then text`,
    doc: [p("before"), p()],
    sel: cur(inside("paragraph", 1)),
    steps: [type(text)],
  };
}

/** Types `text` after existing words, then presses Backspace. */
function inlineRule(name: string, text: string, opts: { mdx?: boolean } = {}): CaseDef {
  return {
    name: `inline input rule ${name}`,
    mdx: opts.mdx ?? false,
    doc: [p("Say ü ")],
    sel: cur(after("Say ü ")),
    steps: [type(text), key("Backspace")],
  };
}

export const inputRuleCases: CaseDef[] = [
  ...[1, 2, 3, 4, 5, 6].map((level) => rule(`heading ${level}`, "#".repeat(level) + " ", "Tí")),
  rule("seven hashes", "####### ", "x"),
  rule("blockquote", "> ", "quote é"),
  rule("bullet dash", "- ", "one"),
  rule("bullet star", "* ", "one"),
  rule("bullet plus", "+ ", "one"),
  rule("ordered 1", "1. ", "one"),
  rule("ordered 3", "3. ", "three"),
  rule("ordered 0", "0. ", "zero"),
  rule("code fence space", "``` ", "x"),
  rule("code fence language", "```js ", "x"),
  rule("code fence no space", "```"),
  rule("tilde fence", "~~~ ", "x"),
  rule("horizontal rule dashes", "---", "x"),
  rule("horizontal rule underscores", "___ "),
  rule("horizontal rule stars", "*** "),
  rule("em dash rule", "—-"),
  ruleThenText("heading", "## Título 中"),
  ruleThenText("ordered 3", "3. three"),
  ruleThenText("code fence language", "```py print()"),
  ruleThenText("horizontal rule", "---next"),
  ruleThenText("blockquote", "> q"),
  inlineRule("bold stars", "**bold**"),
  inlineRule("bold underscores", "__bold__"),
  inlineRule("italic star", "*it*"),
  inlineRule("italic underscore", "_it_"),
  inlineRule("code", "`code`"),
  inlineRule("strike", "~~strike~~"),
  inlineRule("bold with emoji", "**👍🏽 ok**"),
  inlineRule("image", "![alt](/img.png) "),
  inlineRule("kbd html inline", "<kbd>x</kbd>"),
  inlineRule("html inline in mdx", "<kbd>x</kbd>", { mdx: true }),
  inlineRule("capitalized tag in mdx", "<Card>x</Card>", { mdx: true }),
  inlineRule("capitalized tag in md", "<Card>x</Card>"),
  rule("standalone div html block", "<div>x</div>"),
  rule("standalone div html block in mdx", "<div>x</div>", "", { mdx: true }),
  rule("nested html waits for outer close", "<div><b>x</b></div>"),
  rule("self closing html", '<br data-x="1"/>'),
  {
    name: "heading rule inside list item",
    doc: [ul(item(""), item("b"))],
    sel: cur(inside("paragraph", 0)),
    steps: [type("## h")],
  },
  {
    name: "bullet rule inside blockquote",
    doc: [bq(p())],
    sel: cur(inside("paragraph")),
    steps: [type("- x")],
  },
  {
    name: "bullet rule inside list item nests",
    doc: [ul(item("a"), item(""))],
    sel: cur(inside("paragraph", 1)),
    steps: [type("- x")],
  },
  {
    name: "blockquote rule inside slot",
    mdx: true,
    doc: [comp("Card", [slot(null, p())])],
    sel: cur(inside("paragraph")),
    steps: [type("> q"), key("Backspace")],
  },
  {
    name: "rules do not fire inside code block",
    doc: [code("")],
    sel: cur(inside("codeBlock")),
    steps: [type("# **x** - ")],
  },
  {
    name: "heading rule after text does not fire",
    doc: [p("text")],
    sel: cur(after("text")),
    steps: [type(" # x")],
  },
  {
    name: "heading rule in heading changes level",
    doc: [h(1, "")],
    sel: cur(inside("heading")),
    steps: [type("### x")],
  },
  {
    name: "bold rule inside code mark does not fire",
    doc: [p(t("a "), t("code", { type: "code" }))],
    sel: cur(after("co")),
    steps: [type("**b**")],
  },
  {
    name: "bold rule across existing bold",
    doc: [p(t("x "), t("b", B))],
    sel: cur(after("b")),
    steps: [type("**y**")],
  },
  {
    name: "undo right after input rule",
    doc: [p()],
    sel: cur(1),
    steps: [type("- "), undo, undo],
  },
  {
    name: "Backspace after rule then retype",
    doc: [p()],
    sel: cur(1),
    steps: [type("> "), key("Backspace"), key("Backspace"), type("> ")],
  },
  {
    name: "Backspace after typing past rule does not undo it",
    doc: [p()],
    sel: cur(1),
    steps: [type("# a"), key("Backspace"), key("Backspace")],
  },
  {
    name: "autolink https url",
    doc: [p()],
    sel: cur(1),
    steps: [type("see https://example.com "), type("ok")],
  },
  {
    name: "autolink www url",
    doc: [p()],
    sel: cur(1),
    steps: [type("www.example.com ")],
  },
  {
    name: "autolink email",
    doc: [p()],
    sel: cur(1),
    steps: [type("foo@bar.com ")],
  },
  {
    name: "autolink with Enter",
    doc: [p()],
    sel: cur(1),
    steps: [type("https://example.org/ü"), key("Enter")],
  },
  {
    name: "autolink bare domain",
    doc: [p()],
    sel: cur(1),
    steps: [type("example.com ")],
  },
  {
    name: "autolink url with trailing period",
    doc: [p()],
    sel: cur(1),
    steps: [type("go to https://example.com/a. ")],
  },
  {
    name: "autolink not in code mark",
    doc: [p(t("x", { type: "code" }))],
    sel: cur(after("x")),
    steps: [type("https://example.com ")],
  },
  {
    name: "autolink in code block",
    doc: [code("")],
    sel: cur(inside("codeBlock")),
    steps: [type("https://example.com ")],
  },
  {
    name: "autolink then undo",
    doc: [p()],
    sel: cur(1),
    steps: [type("https://a.example "), undo],
  },
  {
    name: "autolink edit inside existing autolink",
    doc: [p()],
    sel: cur(1),
    steps: [type("https://example.com "), select(cur(after("example"))), type("s")],
  },
  {
    name: "autolink in slot",
    mdx: true,
    doc: [comp("Card", [slot(null, p())])],
    sel: cur(inside("paragraph")),
    steps: [type("https://example.com ")],
  },
];
