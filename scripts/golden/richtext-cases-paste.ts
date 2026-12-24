// Paste through ProseMirror's own paste handler (a synthetic DOM paste event
// carrying text/plain and/or text/html), so TipTap's paste rules, the Link
// paste handler and clipboard parsing all run. `plain: true` is a Shift
// paste: ProseMirror then prefers the plain text.

import { B, L, bq, code, comp, h, img, item, ol, p, slot, t, ul } from "./richtext-docs";
import {
  after,
  at,
  cur,
  inside,
  nsel,
  before,
  pasteHtml,
  pasteText,
  rng,
  ALL,
  type CaseDef,
} from "./richtext-harness";

const target = [p("Start 中 end"), p("next")];

const texts: Record<string, string> = {
  "single line": "plain é text",
  "blank lines": "first para\n\nsecond 👍\n\n\nthird",
  "single newlines": "line one\nline two\nline three",
  "trailing newline": "line\n",
  crlf: "a\r\nb\r\n\r\nc",
  "markdown-looking": "# Heading\n\n- item **bold**\n\n> quote",
  "tabs and spaces": "\tindented  two  spaces",
  "only newline": "\n",
};

function textCases(): CaseDef[] {
  const cases: CaseDef[] = [];
  for (const [label, text] of Object.entries(texts)) {
    cases.push({
      name: `paste text ${label} into paragraph`,
      doc: target,
      sel: cur(after("Start ")),
      steps: [pasteText(text)],
    });
  }
  for (const label of ["blank lines", "single newlines", "markdown-looking"]) {
    const text = texts[label];
    cases.push(
      {
        name: `paste text ${label} into code block`,
        doc: [code("fn main() {}", "rust")],
        sel: cur(after("main")),
        steps: [pasteText(text)],
      },
      {
        name: `paste text ${label} into list item`,
        doc: [ul(item("one"), item("two é"))],
        sel: cur(after("two")),
        steps: [pasteText(text)],
      },
      {
        name: `shift paste text ${label} into paragraph`,
        doc: target,
        sel: cur(after("Start ")),
        steps: [pasteText(text, true)],
      },
    );
  }
  return cases;
}

const html: Record<string, string> = {
  "google docs bold span":
    '<meta charset="utf-8"><b style="font-weight:normal;" id="docs-internal-guid-1"><p dir="ltr"><span style="font-weight:700;">Bold</span><span style="font-weight:400;"> and plain ü</span></p></b>',
  "google docs italic and line break":
    '<b style="font-weight:normal;"><span style="font-style:italic;">ital</span><br><span>next</span></b>',
  h2: "<h2>Section 中</h2><p>body</p>",
  "unordered list": "<ul><li>one</li><li>two<ul><li>nested</li></ul></li></ul>",
  "ordered list start": '<ol start="4"><li>four</li><li>five</li></ol>',
  "pre code": '<pre><code class="language-js">const x = 1;\nconst y = "中";</code></pre>',
  link: '<p>see <a href="https://example.com/ü" target="_blank">the site</a> now</p>',
  "javascript link": '<a href="javascript:alert(1)">bad</a>',
  image: '<p>pic <img src="/images/cat.png" alt="A cat"> here</p>',
  "standalone image": '<img src="/images/dog.png" alt="Dog">',
  blockquote: "<blockquote><p>quoted é</p><p>more</p></blockquote>",
  "br inside paragraph": "<p>one<br>two<br><br>three</p>",
  table:
    "<table><thead><tr><th>A</th><th>B</th></tr></thead><tbody><tr><td>1 é</td><td>2</td></tr></tbody></table>",
  "strong em code strike":
    "<p><strong>s</strong> <em>e</em> <code>c</code> <s>x</s> <del>d</del></p>",
  "inline only": "<span>just inline 👍</span>",
  "headings mix": "<h1>One</h1><h4>Four</h4><h6>Six</h6>",
  hr: "<p>a</p><hr><p>b</p>",
  "div soup": "<div><div>first</div><div>second</div></div>",
  "word-ish": '<p class="MsoNormal"><b><span lang="EN-US">Word bold</span></b><o:p></o:p></p>',
  "kbd element": "<p>press <kbd>K</kbd></p>",
  "pm slice from editor": '<p data-pm-slice="1 1 []">from <strong>editor</strong></p>',
};

function htmlCases(): CaseDef[] {
  return Object.entries(html).map(([label, source]) => ({
    name: `paste html ${label}`,
    doc: target,
    sel: cur(after("Start ")),
    steps: [pasteHtml(source)],
  }));
}

export const pasteCases: CaseDef[] = [
  ...textCases(),
  ...htmlCases(),
  {
    name: "paste html over selection across blocks",
    doc: [p("one é"), p("two"), p("three")],
    sel: rng(after("on"), after("thr")),
    steps: [pasteHtml("<p>X</p><p>Y</p>")],
  },
  {
    name: "paste html list into list item",
    doc: [ul(item("a"), item("b"))],
    sel: cur(after("a")),
    steps: [pasteHtml("<ul><li>x</li><li>y</li></ul>")],
  },
  {
    name: "paste html list into empty paragraph",
    doc: [p("a"), p(), p("b")],
    sel: cur(inside("paragraph", 1)),
    steps: [pasteHtml("<ol><li>x</li><li>y</li></ol>")],
  },
  {
    name: "paste html heading into empty paragraph",
    doc: [p()],
    sel: cur(1),
    steps: [pasteHtml("<h3>Only heading</h3>")],
  },
  {
    name: "paste html paragraphs into heading",
    doc: [h(2, "Title")],
    sel: cur(after("Ti")),
    steps: [pasteHtml("<p>one</p><p>two</p>")],
  },
  {
    name: "paste html into code block",
    doc: [code("abc")],
    sel: cur(after("a")),
    steps: [pasteHtml("<p><b>bold</b> text</p><p>two</p>", "bold text\n\ntwo")],
  },
  {
    name: "paste html into slot",
    mdx: true,
    doc: [comp("Card", [slot(null, p("inside"))])],
    sel: cur(after("in")),
    steps: [pasteHtml("<h2>H</h2><ul><li>l</li></ul>")],
  },
  {
    name: "paste html into blockquote",
    doc: [bq(p("q"))],
    sel: cur(after("q")),
    steps: [pasteHtml("<p>a</p><blockquote><p>b</p></blockquote>")],
  },
  {
    name: "paste html image with node selection",
    doc: [p("a", img("/old.png", "old"), "b")],
    sel: nsel(before("image")),
    steps: [pasteHtml('<img src="/new.png" alt="new">')],
  },
  {
    name: "paste url over selection makes link",
    doc: [p("click here please")],
    sel: rng(at("here"), after("here")),
    steps: [pasteText("https://example.com/path")],
  },
  {
    name: "paste url over selection across marks",
    doc: [p(t("a "), t("bold", B), t(" text é"))],
    sel: rng(at("bold"), after("é")),
    steps: [pasteText("https://example.com")],
  },
  {
    name: "paste url over existing link replaces href",
    doc: [p(t("x "), t("linked", L("/old")))],
    sel: rng(at("linked"), after("linked")),
    steps: [pasteText("https://new.example")],
  },
  {
    name: "paste url with collapsed cursor",
    doc: [p("go ")],
    sel: cur(after("go ")),
    steps: [pasteText("https://example.com")],
  },
  {
    name: "paste url as html over selection",
    doc: [p("click here")],
    sel: rng(at("here"), after("here")),
    steps: [
      pasteHtml('<a href="https://example.com">https://example.com</a>', "https://example.com"),
    ],
  },
  {
    name: "paste non-url text over selection",
    doc: [p("click here")],
    sel: rng(at("here"), after("here")),
    steps: [pasteText("not a url")],
  },
  {
    name: "paste email over selection",
    doc: [p("mail me")],
    sel: rng(at("me"), after("me")),
    steps: [pasteText("foo@bar.com")],
  },
  {
    name: "paste text containing urls",
    doc: [p()],
    sel: cur(1),
    steps: [pasteText("see https://a.example and www.b.example, or mail c@d.example.")],
  },
  {
    name: "paste multi-paragraph text with urls",
    doc: [p("x")],
    sel: cur(after("x")),
    steps: [pasteText("one https://a.example\n\ntwo https://b.example/ü")],
  },
  {
    name: "paste html text with url gets paste rule",
    doc: [p()],
    sel: cur(1),
    steps: [pasteHtml("<p>visit https://example.com today</p>")],
  },
  {
    name: "paste url into code block",
    doc: [code("")],
    sel: cur(inside("codeBlock")),
    steps: [pasteText("https://example.com")],
  },
  {
    name: "paste over select all",
    doc: [h(1, "Head"), ol(null, item("x"))],
    sel: ALL,
    steps: [pasteText("replaced")],
  },
];
